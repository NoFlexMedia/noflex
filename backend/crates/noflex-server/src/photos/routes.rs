// SPDX-License-Identifier: AGPL-3.0-only

//! `PUT`/`HEAD /photos/uploads/{id}`, and `GET /photos/assets/{id}/{file}` for a
//! photo's `original`, `thumb`, `preview`, a video's playable `video` and a
//! capture's `motion` clip, and `/photos/assets/{id}/files/{file}` for any
//! one of its files.
//!
//! A thumbnail or preview is AVIF when the request's `Accept` names
//! `image/avif`, JPEG otherwise, and says it `Vary`s on `Accept`. A preview
//! a library doesn't make ahead is made the first time it's asked for.
//!
//! An upload's bytes go up in one `PUT` of the whole file, which a phone's
//! background transfer can carry, and are sealed as they arrive. A `PUT`
//! that stops short leaves what was sealed: `HEAD` says how far that is, as
//! `Upload-Offset`, and a `PUT` with `Content-Range: bytes {offset}-*/{size}`
//! carries on from there. Bytes before the offset that are sent again are
//! skipped, so a client can always resend from where it thinks it stopped.

use std::{
    collections::HashSet,
    io::SeekFrom,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
    routing::{get, put},
};
use futures::StreamExt as _;
use noflex_auth::{JwtConfig, Principal, auth_middleware};
use noflex_core::{MediaFileId, WorkId};
use noflex_plugin_host::{BackgroundStep, BackgroundTaskHandle};
use noflex_storage::{
    PhotoDerivativeKind, PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoImageFormat, PhotoMedia,
    PhotoUpload, Storage, photo_versions::photo_url_version,
};
use serde::Deserialize;
use time::OffsetDateTime;

use super::{
    derive::Pictures,
    files::{FileKey, Reader, Sink, arrived_so_far},
    ingest::{Ingest, IngestError},
    privacy::{Opened, StripQuery, level_for, serve_cleaned},
};
use crate::{
    file_serve::{RangeParse, parse_range},
    stream::{TokenQuery, byte_route_principal, photo_token_target, photo_upload_token_target},
};

/// Arrived bytes are sealed in batches this big, off the async threads.
pub(super) const BATCH: usize = 4 << 20;

#[derive(Clone)]
pub struct PhotoRouteState {
    pub storage: Arc<dyn Storage>,
    pub jwt: Arc<JwtConfig>,
    pub ingest: Arc<Ingest>,
    /// Makes a preview when it's first asked for.
    pub pictures: Arc<Pictures>,
    /// Uploads a `PUT` is writing now: a second one at once is refused.
    pub writing: Arc<Mutex<HashSet<MediaFileId>>>,
    /// What files had left out of them lately.
    pub plans: Arc<super::privacy::Plans>,
}

impl PhotoRouteState {
    pub fn new(storage: Arc<dyn Storage>, jwt: Arc<JwtConfig>, ingest: Arc<Ingest>) -> Self {
        Self {
            storage,
            jwt,
            pictures: Arc::new(Pictures::new(ingest.clone(), ingest.ffmpeg().to_path_buf())),
            ingest,
            writing: Arc::default(),
            plans: Arc::default(),
        }
    }
}

pub fn routes(state: PhotoRouteState) -> Router {
    let jwt = state.jwt.clone();
    let storage = state.storage.clone();
    Router::new()
        .route(
            "/photos/uploads/{upload_id}",
            put(put_upload).head(head_upload),
        )
        .route("/photos/assets/{work_id}/{file}", get(asset_file))
        .route("/photos/assets/{work_id}/files/{file_id}", get(listed_file))
        .route(
            "/photos/assets/{work_id}/edited/{rendition}/{picture}",
            get(edited_file),
        )
        .route(
            "/photos/assets/{work_id}/trimmed/{revision}",
            get(super::trim::trimmed),
        )
        .with_state(state)
        .layer(middleware::from_fn(auth_middleware))
        .layer(axum::Extension(jwt.as_ref().clone()))
        .layer(axum::Extension(storage))
}

/// Abandon uploads untouched for `after`, hourly and at once, freeing what
/// they reserved.
pub fn spawn_upload_sweeper(ingest: Arc<Ingest>, after: Duration, task: BackgroundTaskHandle) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_secs(60 * 60));
        loop {
            tick.tick().await;
            sweep_abandoned_uploads(&ingest, OffsetDateTime::now_utc() - after, &task).await;
        }
    });
}

/// Abandon uploads untouched since `before`, as a run of `task`, returning
/// how many went.
pub async fn sweep_abandoned_uploads(
    ingest: &Ingest,
    before: OffsetDateTime,
    task: &BackgroundTaskHandle,
) -> usize {
    let run = task.start();
    let stale = match ingest.storage().stale_photo_uploads(before).await {
        Ok(stale) => stale,
        Err(error) => {
            tracing::warn!(%error, "photos: listing abandoned uploads failed");
            return 0;
        }
    };
    run.step(
        BackgroundStep::ClearingUploads,
        u32::try_from(stale.len()).ok(),
    );
    let mut abandoned = 0;
    for upload in stale {
        let gone = ingest.abandon(upload.id).await;
        if let Err(error) = &gone {
            tracing::warn!(upload = %upload.id, %error, "photos: abandoning an upload failed");
        }
        abandoned += usize::from(gone.is_ok());
        run.finished(gone.is_ok());
    }
    if let Err(error) = ingest.remove_orphaned_uploads().await {
        tracing::warn!(%error, "photos: clearing orphaned uploads failed");
    }
    abandoned
}

/// The caller, if they may send `upload_id`: its library must be theirs.
async fn owned_upload(
    state: &PhotoRouteState,
    principal: &Principal,
    upload_id: &str,
    token: Option<&str>,
) -> Result<(PhotoUpload, Principal), StatusCode> {
    let (principal, _) = byte_route_principal(
        state.storage.as_ref(),
        principal,
        &state.jwt,
        token,
        &photo_upload_token_target(upload_id),
    )
    .await?;
    let id = uuid::Uuid::parse_str(upload_id)
        .map(MediaFileId::from_uuid)
        .map_err(|_| StatusCode::NOT_FOUND)?;
    let internal = |_| StatusCode::INTERNAL_SERVER_ERROR;
    let upload = state
        .storage
        .get_photo_upload(id)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let library = state
        .storage
        .get_photo_library(upload.library_id)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if library.owner_id != principal.user_id {
        return Err(StatusCode::NOT_FOUND);
    }
    Ok((upload, principal))
}

/// How many bytes of `upload` are on disk to carry on after, by the
/// file's length: what a client is told to carry on from. Opening it
/// ([`Sink::open`]) can find fewer, should a sealed file's last segment not
/// authenticate.
async fn arrived(ingest: &Ingest, upload: &PhotoUpload) -> std::io::Result<u64> {
    arrived_so_far(&ingest.staged_path(upload)).await
}

pub(super) fn offset_headers(offset: u64, size: u64) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("upload-offset", HeaderValue::from(offset));
    headers.insert("upload-length", HeaderValue::from(size));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers
}

async fn head_upload(
    State(state): State<PhotoRouteState>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path(upload_id): Path<String>,
    Query(query): Query<TokenQuery>,
) -> Response {
    let upload = match owned_upload(&state, &principal, &upload_id, query.token.as_deref()).await {
        Ok((upload, _)) => upload,
        Err(status) => return status.into_response(),
    };
    match arrived(&state.ingest, &upload).await {
        Ok(offset) => (
            StatusCode::NO_CONTENT,
            offset_headers(offset, upload.size_bytes),
        )
            .into_response(),
        Err(error) => {
            tracing::error!(upload = %upload.id, %error, "photos: reading an upload failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// `bytes {start}-{end}/{size}` or `bytes {start}-*/{size}`: where this
/// request's body starts. No header is the whole file from the start.
pub(super) fn content_start(headers: &HeaderMap, size: u64) -> Result<u64, StatusCode> {
    let Some(range) = headers.get(header::CONTENT_RANGE) else {
        return Ok(0);
    };
    let range = range.to_str().map_err(|_| StatusCode::BAD_REQUEST)?;
    let (span, total) = range
        .strip_prefix("bytes ")
        .and_then(|r| r.split_once('/'))
        .ok_or(StatusCode::BAD_REQUEST)?;
    if total != "*" && total.parse::<u64>() != Ok(size) {
        return Err(StatusCode::BAD_REQUEST);
    }
    span.split_once('-')
        .and_then(|(start, _)| start.parse().ok())
        .ok_or(StatusCode::BAD_REQUEST)
}

/// Releases an upload's claim on being written when the `PUT` ends, however
/// it ends.
struct Writing(Arc<Mutex<HashSet<MediaFileId>>>, MediaFileId);

impl Drop for Writing {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.1);
    }
}

async fn put_upload(
    State(state): State<PhotoRouteState>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path(upload_id): Path<String>,
    Query(query): Query<TokenQuery>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let (upload, principal) =
        match owned_upload(&state, &principal, &upload_id, query.token.as_deref()).await {
            Ok(found) => found,
            Err(status) => return status.into_response(),
        };
    if !state
        .writing
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(upload.id)
    {
        return (StatusCode::CONFLICT, "this upload is already being sent").into_response();
    }
    let _writing = Writing(state.writing.clone(), upload.id);
    match receive(&state, &upload, &principal, &headers, body).await {
        Ok(response) => response,
        Err(Failure::Status(status, message)) => (status, message).into_response(),
        Err(Failure::Ingest(error)) => ingest_failure(&upload, error),
    }
}

enum Failure {
    Status(StatusCode, &'static str),
    Ingest(IngestError),
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Self::Ingest(error.into())
    }
}

fn ingest_failure(upload: &PhotoUpload, error: IngestError) -> Response {
    match error {
        IngestError::ChecksumMismatch => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "what arrived doesn't match the declared checksum; begin the upload again",
        )
            .into_response(),
        IngestError::Duplicate => {
            (StatusCode::CONFLICT, "the library already has this").into_response()
        }
        IngestError::NotFound => StatusCode::NOT_FOUND.into_response(),
        IngestError::UnknownFormat => StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response(),
        IngestError::Mislabeled => (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "the file's contents aren't the kind of photo or video its name says",
        )
            .into_response(),
        IngestError::Locked => (
            StatusCode::FORBIDDEN,
            "unlock the Locked Folder to send to it",
        )
            .into_response(),
        error => {
            tracing::error!(upload = %upload.id, %error, "photos: storing an upload failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

async fn receive(
    state: &PhotoRouteState,
    upload: &PhotoUpload,
    principal: &Principal,
    headers: &HeaderMap,
    body: Body,
) -> Result<Response, Failure> {
    let ingest = &state.ingest;
    let size = upload.size_bytes;
    let start = content_start(headers, size).map_err(|status| {
        Failure::Status(status, "Content-Range must be bytes {start}-*/{size}")
    })?;
    let offset = arrived(ingest, upload).await?;
    if start > offset {
        return Ok((StatusCode::CONFLICT, offset_headers(offset, size)).into_response());
    }
    // An upload bound for the Locked Folder is sealed under its key, which
    // only a session that has it unlocked holds.
    let key = ingest
        .upload_key(upload, principal.user_id, principal.session_id)
        .await
        .map_err(Failure::Ingest)?;
    let path = ingest.staged_path(upload);
    let (mut sink, offset) = {
        let (path, key, id) = (path.clone(), key.clone(), upload.id);
        tokio::task::spawn_blocking(move || Sink::open(&path, &key, id.into_uuid().as_bytes()))
            .await
            .map_err(std::io::Error::other)??
    };
    // A sealed file's last segment by length didn't authenticate, so it's
    // sent again.
    if start > offset {
        return Ok((StatusCode::CONFLICT, offset_headers(offset, size)).into_response());
    }

    // Bytes the client sends again, from before where the file stands.
    let mut skip = offset - start;
    let mut received = offset;
    let mut batch = Vec::with_capacity(BATCH);
    let mut stream = body.into_data_stream();
    let mut cut_short = false;
    while let Some(chunk) = stream.next().await {
        let Ok(chunk): Result<Bytes, _> = chunk else {
            cut_short = true;
            break;
        };
        let mut chunk = &chunk[..];
        if skip > 0 {
            let dropped = (skip as usize).min(chunk.len());
            chunk = &chunk[dropped..];
            skip -= dropped as u64;
        }
        received += chunk.len() as u64;
        if received > size {
            drop(sink);
            ingest.abandon(upload.id).await.map_err(Failure::Ingest)?;
            return Err(Failure::Status(
                StatusCode::PAYLOAD_TOO_LARGE,
                "more arrived than the upload declared; begin it again",
            ));
        }
        batch.extend_from_slice(chunk);
        if batch.len() >= BATCH {
            sink = sink.write(std::mem::take(&mut batch)).await?;
        }
    }
    if !batch.is_empty() {
        sink = sink.write(batch).await?;
    }
    if received < size || cut_short {
        let sealed = sink.pause().await?;
        return Ok((StatusCode::ACCEPTED, offset_headers(sealed, size)).into_response());
    }
    sink.finish().await?;
    let work = ingest.land(upload, &key).await.map_err(Failure::Ingest)?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "workId": work.to_string() })),
    )
        .into_response())
}

/// The files of a photo a client asks for by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetFile {
    Original,
    /// What a browser plays for a video.
    Video,
    Motion,
    Made(PhotoDerivativeKind),
    Listed(MediaFileId),
    /// The picture an edit made, while it's the one shown: `None` is the
    /// full-size picture, else a thumbnail or preview of it.
    Edited(MediaFileId, Option<PhotoDerivativeKind>),
}

impl AssetFile {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "original" => Some(Self::Original),
            "video" => Some(Self::Video),
            "motion" => Some(Self::Motion),
            "thumb" => Some(Self::Made(PhotoDerivativeKind::Thumb)),
            "preview" => Some(Self::Made(PhotoDerivativeKind::Preview)),
            _ => None,
        }
    }

    /// Whether it's a file as a camera or an edit wrote it, metadata and
    /// all, rather than a picture made from pixels alone.
    fn carries_metadata(self) -> bool {
        !matches!(self, Self::Made(_) | Self::Edited(_, Some(_)))
    }
}

/// Whether the request takes AVIF, as browsers that decode it say.
pub(super) fn accepts_avif(headers: &HeaderMap) -> bool {
    headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|item| {
            let mut parts = item.split(';');
            let refused = parts.clone().skip(1).any(|p| {
                p.trim()
                    .strip_prefix("q=")
                    .is_some_and(|q| q.trim().parse::<f32>() == Ok(0.0))
            });
            parts.next().map(str::trim) == Some("image/avif") && !refused
        })
}

async fn asset_file(
    State(state): State<PhotoRouteState>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path((work_id, file)): Path<(String, String)>,
    Query(query): Query<TokenQuery>,
    Query(strip): Query<StripQuery>,
    Query(version): Query<VersionQuery>,
    headers: HeaderMap,
) -> Response {
    serve_asset_file(
        state,
        principal,
        &work_id,
        AssetFile::parse(&file),
        (query, strip, version),
        headers,
    )
    .await
}

async fn listed_file(
    State(state): State<PhotoRouteState>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path((work_id, file_id)): Path<(String, String)>,
    Query(query): Query<TokenQuery>,
    Query(strip): Query<StripQuery>,
    Query(version): Query<VersionQuery>,
    headers: HeaderMap,
) -> Response {
    let file = uuid::Uuid::parse_str(&file_id)
        .ok()
        .map(|id| AssetFile::Listed(MediaFileId::from_uuid(id)));
    let queries = (query, strip, version);
    serve_asset_file(state, principal, &work_id, file, queries, headers).await
}

async fn edited_file(
    State(state): State<PhotoRouteState>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path((work_id, rendition, picture)): Path<(String, String, String)>,
    Query(query): Query<TokenQuery>,
    Query(strip): Query<StripQuery>,
    Query(version): Query<VersionQuery>,
    headers: HeaderMap,
) -> Response {
    let kind = match picture.as_str() {
        "full" => Some(None),
        "thumb" => Some(Some(PhotoDerivativeKind::EditedThumb)),
        "preview" => Some(Some(PhotoDerivativeKind::EditedPreview)),
        _ => None,
    };
    let file = uuid::Uuid::parse_str(&rendition)
        .ok()
        .zip(kind)
        .map(|(id, kind)| AssetFile::Edited(MediaFileId::from_uuid(id), kind));
    let queries = (query, strip, version);
    serve_asset_file(state, principal, &work_id, file, queries, headers).await
}

/// Serve `file` of `work_id`, leaving out of its bytes what `strip` asks and
/// what the caller's share holds back, kept for good when its owner asks
/// with the version it's at.
async fn serve_asset_file(
    state: PhotoRouteState,
    principal: Principal,
    work_id: &str,
    file: Option<AssetFile>,
    (query, strip, version): (TokenQuery, StripQuery, VersionQuery),
    headers: HeaderMap,
) -> Response {
    let (principal, _) = match byte_route_principal(
        state.storage.as_ref(),
        &principal,
        &state.jwt,
        query.token.as_deref(),
        &photo_token_target(work_id),
    )
    .await
    {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    let (Ok(work), Some(file)) = (uuid::Uuid::parse_str(work_id).map(WorkId::from_uuid), file)
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let avif = accepts_avif(&headers);
    match open_asset_file(&state, principal, work, file, avif).await {
        Ok((mut opened, asset, key)) => {
            opened.keep = owners_keep(&state, principal, &asset, opened.keep, version.v).await;
            let level = if file.carries_metadata() {
                match level_for(
                    state.storage.as_ref(),
                    principal.user_id,
                    &asset,
                    strip.level(),
                )
                .await
                {
                    Ok(level) => level,
                    Err(error) => {
                        tracing::error!(%error, "photos: reading what's shared failed");
                        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                    }
                }
            } else {
                None
            };
            if let Some(level) = level {
                return serve_cleaned(&state, &asset, &key, opened, level, &headers).await;
            }
            let mut response = serve_sealed(opened.reader, &opened.mime, opened.keep, &headers);
            if !file.carries_metadata() {
                response
                    .headers_mut()
                    .insert(header::VARY, HeaderValue::from_static("Accept"));
            }
            response
        }
        Err(status) => status.into_response(),
    }
}

/// An asset's file opened for reading, with its type, how a client may keep
/// it (a locked photo's not at all, anything else only while asking again
/// finds the viewer may still see it), the asset and its key.
async fn open_asset_file(
    state: &PhotoRouteState,
    principal: Principal,
    work: WorkId,
    file: AssetFile,
    avif: bool,
) -> Result<(Opened, noflex_storage::PhotoAsset, FileKey), StatusCode> {
    let internal = |error: noflex_storage::StorageError| {
        tracing::error!(%error, "photos: reading an asset failed");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let opening = |error: IngestError| {
        tracing::error!(%work, %error, "photos: opening an asset's file failed");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let asset = state
        .storage
        .get_photo_asset(work)
        .await
        .map_err(internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    // A locked photo is no one's to the access predicate; its owner reaches
    // it only from a session holding its Locked Folder open.
    if asset.locked {
        let owner = state
            .storage
            .get_photo_library(asset.library_id)
            .await
            .map_err(internal)?
            .map(|library| library.owner_id);
        if owner != Some(principal.user_id) {
            return Err(StatusCode::NOT_FOUND);
        }
    } else if !state
        .storage
        .user_can_access_work(principal.user_id, work)
        .await
        .map_err(internal)?
    {
        return Err(StatusCode::NOT_FOUND);
    }
    let key = match state
        .ingest
        .asset_key(&asset, principal.user_id, principal.session_id)
        .await
    {
        Ok(key) => key,
        Err(IngestError::Locked) => return Err(StatusCode::FORBIDDEN),
        Err(error) => return Err(opening(error)),
    };
    let locked = asset.locked;
    let keep = |path: &str| {
        if locked {
            Keep::Never
        } else {
            Keep::file(path)
        }
    };
    let opened = |reader, mime: &str, path: String, file| Opened {
        reader,
        mime: mime.to_string(),
        keep: keep(&path),
        path,
        file,
    };
    if let AssetFile::Made(kind) = file {
        let (reader, format, path) = open_picture(state, &asset, &key, kind, avif).await?;
        return Ok((opened(reader, format.mime(), path, None), asset, key));
    }
    if let AssetFile::Edited(rendition, kind) = file {
        let (reader, mime, path) =
            super::edit::open_edited(state, &asset, &key, rendition, kind, avif).await?;
        return Ok((opened(reader, mime, path, None), asset, key));
    }
    let files = state.storage.photo_files(work).await.map_err(internal)?;
    let pick = |role: PhotoFileRole, origins: &[PhotoFileOrigin]| -> Option<&PhotoFile> {
        origins
            .iter()
            .find_map(|origin| files.iter().find(|f| f.role == role && f.origin == *origin))
    };
    let chosen = match file {
        AssetFile::Original => pick(PhotoFileRole::Primary, &[PhotoFileOrigin::Upload]),
        AssetFile::Video if asset.media == PhotoMedia::Video => pick(
            PhotoFileRole::Primary,
            &[PhotoFileOrigin::Optimized, PhotoFileOrigin::Upload],
        ),
        AssetFile::Motion => pick(
            PhotoFileRole::Motion,
            &[
                PhotoFileOrigin::Optimized,
                PhotoFileOrigin::Upload,
                PhotoFileOrigin::Extracted,
            ],
        ),
        AssetFile::Listed(id) => files.iter().find(|f| f.media_file_id == id),
        AssetFile::Video | AssetFile::Made(_) | AssetFile::Edited(..) => None,
    }
    .ok_or(StatusCode::NOT_FOUND)?;
    let reader = state
        .ingest
        .open_file(&key, chosen)
        .await
        .map_err(opening)?;
    let (mime, path) = (chosen.mime.clone(), chosen.path.clone());
    let chosen = chosen.clone();
    Ok((opened(reader, &mime, path, Some(chosen)), asset, key))
}

/// `asset`'s thumbnail or preview, opened with `key`, in the format asked
/// for, the format it's in, and its file's path. A preview not made ahead
/// is made now. Pictures carry none of the photo's metadata, so a public
/// link serves them too.
pub(super) async fn open_picture(
    state: &PhotoRouteState,
    asset: &noflex_storage::PhotoAsset,
    key: &FileKey,
    kind: PhotoDerivativeKind,
    avif: bool,
) -> Result<(Reader, PhotoImageFormat, String), StatusCode> {
    let internal = |error: noflex_storage::StorageError| {
        tracing::error!(%error, "photos: reading an asset failed");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    // Nothing is shown until its pictures have been made once.
    if asset.thumbhash.is_none() {
        return Err(StatusCode::NOT_FOUND);
    }
    let formats: &[PhotoImageFormat] = if avif {
        &[PhotoImageFormat::Avif, PhotoImageFormat::Jpeg]
    } else {
        &[PhotoImageFormat::Jpeg]
    };
    let mut found = None;
    for format in formats {
        if let Some(made) = state
            .storage
            .photo_derivative(asset.work_id, kind, *format)
            .await
            .map_err(internal)?
        {
            found = Some(made);
            break;
        }
    }
    let made = match found {
        Some(made) => made,
        None if kind == PhotoDerivativeKind::Preview => {
            let mut made = None;
            for format in formats {
                match state.pictures.on_demand(asset, key, kind, *format).await {
                    Ok(picture) => {
                        made = Some(picture);
                        break;
                    }
                    Err(error) => {
                        tracing::debug!(work = %asset.work_id, %error, "photos: making a preview on request failed");
                    }
                }
            }
            made.ok_or(StatusCode::NOT_FOUND)?
        }
        None => return Err(StatusCode::NOT_FOUND),
    };
    let reader = state
        .ingest
        .open_at(
            key,
            made.path.clone().into(),
            super::ingest::derivative_file_id(asset.work_id, kind, made.format),
        )
        .await
        .map_err(|error| {
            tracing::error!(work = %asset.work_id, %error, "photos: opening a picture failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok((reader, made.format, made.path))
}

/// The version an owner's URL names (`?v=`).
#[derive(Debug, Default, Deserialize)]
pub(super) struct VersionQuery {
    v: Option<String>,
}

/// [`Keep::Versioned`] when `principal` owns `asset` and `asked` for the
/// version its files are at now; `keep` otherwise. Anyone else keeps a copy
/// only while asking again finds they may still see it.
async fn owners_keep(
    state: &PhotoRouteState,
    principal: Principal,
    asset: &noflex_storage::PhotoAsset,
    keep: Keep,
    asked: Option<String>,
) -> Keep {
    let (Some(asked), Keep::Revalidated { etag }) = (asked, &keep) else {
        return keep;
    };
    if asset.locked || asset.owner_id != principal.user_id {
        return keep;
    }
    match state.storage.photo_stored_paths(&[asset.work_id]).await {
        Ok(paths) => {
            let now = photo_url_version(paths.iter().map(|(_, path)| path.as_str()));
            if now.as_deref() == Some(asked.as_str()) {
                Keep::Versioned { etag: etag.clone() }
            } else {
                keep
            }
        }
        Err(error) => {
            tracing::warn!(work = %asset.work_id, %error, "photos: reading an asset's version failed");
            keep
        }
    }
}

/// How a client may keep a photo's file it's served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Keep {
    /// Not at all: a Locked Folder's bytes, and what ffmpeg reads.
    Never,
    /// Only until it next shows it, when it asks again with `etag`: the
    /// request is authorized afresh before `304` says it may, so a share
    /// taken back or a link deleted stops a kept copy being shown.
    Revalidated { etag: String },
    /// For good: its owner's URL names the version it's at, so it serves
    /// these bytes for as long as it's current.
    Versioned { etag: String },
}

impl Keep {
    /// [`Keep::Revalidated`], named by the file at `path`. A file is never
    /// written again in place, so its path names its bytes.
    pub(super) fn file(path: &str) -> Self {
        use sha2::Digest as _;
        let digest = sha2::Sha256::digest(path.as_bytes());
        Self::Revalidated {
            etag: format!("\"{}\"", hex::encode(&digest[..16])),
        }
    }
}

/// Whether `request`'s `If-None-Match` names `etag`.
fn not_modified(request: &HeaderMap, etag: &str) -> bool {
    request
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .map(|tag| tag.trim().trim_start_matches("W/"))
        .any(|tag| tag == etag || tag == "*")
}

/// Serve a photo's file as its plaintext, sealed or not, honouring a single
/// byte range and, for a file kept by revalidation, `If-None-Match`.
pub(super) fn serve_sealed(
    reader: Reader,
    mime: &str,
    keep: Keep,
    request: &HeaderMap,
) -> Response {
    let size = reader.len();
    serve_plaintext(reader, size, mime, keep, request)
}

/// Serve the `size` bytes `reader` reads, as [`serve_sealed`] does.
pub(super) fn serve_plaintext(
    mut reader: impl std::io::Read + std::io::Seek + Send + 'static,
    size: u64,
    mime: &str,
    keep: Keep,
    request: &HeaderMap,
) -> Response {
    let mut headers = HeaderMap::new();
    let versioned = matches!(keep, Keep::Versioned { .. });
    match keep {
        Keep::Never => {
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
        }
        Keep::Revalidated { etag } | Keep::Versioned { etag } => {
            headers.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(if versioned {
                    "private, max-age=31536000, immutable"
                } else {
                    "private, no-cache"
                }),
            );
            if let Ok(value) = HeaderValue::from_str(&etag) {
                headers.insert(header::ETAG, value);
            }
            if not_modified(request, &etag) {
                return (StatusCode::NOT_MODIFIED, headers).into_response();
            }
        }
    }
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(mime).unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    headers.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    let range = request.get(header::RANGE);
    let (status, start, length) = match parse_range(range.and_then(|r| r.to_str().ok()), size) {
        RangeParse::Full => (StatusCode::OK, 0, size),
        RangeParse::Unsatisfiable => {
            if let Ok(value) = HeaderValue::from_str(&format!("bytes */{size}")) {
                headers.insert(header::CONTENT_RANGE, value);
            }
            return (StatusCode::RANGE_NOT_SATISFIABLE, headers).into_response();
        }
        RangeParse::Satisfiable { start, end } => {
            if let Ok(value) = HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")) {
                headers.insert(header::CONTENT_RANGE, value);
            }
            (StatusCode::PARTIAL_CONTENT, start, end - start + 1)
        }
    };
    headers.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(4);
    tokio::task::spawn_blocking(move || {
        if let Err(error) = reader.seek(SeekFrom::Start(start)) {
            let _ = tx.blocking_send(Err(error));
            return;
        }
        let mut left = length;
        let mut buffer = vec![0u8; 256 << 10];
        while left > 0 {
            let want = buffer
                .len()
                .min(usize::try_from(left).unwrap_or(usize::MAX));
            match reader.read(&mut buffer[..want]) {
                Ok(0) => break,
                Ok(n) => {
                    left -= n as u64;
                    if tx
                        .blocking_send(Ok(Bytes::copy_from_slice(&buffer[..n])))
                        .is_err()
                    {
                        return; // The client went away.
                    }
                }
                Err(error) => {
                    tracing::error!(%error, "photos: reading a photo's file failed");
                    let _ = tx.blocking_send(Err(error));
                    return;
                }
            }
        }
    });
    let body = Body::from_stream(futures::stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    (status, headers, body).into_response()
}
