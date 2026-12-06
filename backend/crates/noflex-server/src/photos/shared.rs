// SPDX-License-Identifier: AGPL-3.0-only

//! `GET /photos/shared/{link}/{work}/{thumb|preview|video|download}`: the
//! pictures and videos of a public link, for whoever opened it, signed in
//! or not.
//!
//! The only content the server hands out without an account, so it is
//! narrow. A URL works only with the token `publicPhotoShare` signed for
//! its link, which it signs only after the link's password when it has one.
//! Every request reads the link again, so deleting it or letting it expire
//! stops its URLs at once, and serves only a photo the link shows now. It
//! serves the pictures made from a photo, never its original: those are
//! re-encoded from pixels alone, so nothing of where it was taken survives.
//! They're AVIF when the request accepts it and JPEG otherwise, except a
//! download, which is always JPEG. A video plays (and downloads) as its
//! playable copy remuxed without its metadata or data tracks, so not where
//! it was taken either, and trimmed as its owner trimmed it.

use axum::{
    Router,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use noflex_auth::verify_media_token;
use noflex_core::{ShareLinkId, WorkId};
use noflex_graphql::shared_photo_token_target;
use noflex_storage::{
    PhotoDerivativeKind, PhotoFileOrigin, PhotoFileRole, PhotoImageFormat, PhotoMedia,
};
use time::OffsetDateTime;

use super::routes::{Keep, PhotoRouteState, accepts_avif, open_picture, serve_sealed};
use crate::stream::TokenQuery;

pub fn shared_routes(state: PhotoRouteState) -> Router {
    Router::new()
        .route("/photos/shared/{link}/{work}/{file}", get(shared_file))
        .with_state(state)
}

async fn shared_file(
    State(state): State<PhotoRouteState>,
    Path((link, work, file)): Path<(String, String, String)>,
    Query(query): Query<TokenQuery>,
    headers: axum::http::HeaderMap,
) -> Response {
    let avif = accepts_avif(&headers);
    match open(&state, &link, &work, &file, query.token.as_deref(), avif).await {
        Ok((shared, download)) => {
            let mut response = match shared {
                // Kept only until shown again, when the link is read afresh.
                Shared::Picture(reader, format, path) => {
                    let mut response =
                        serve_sealed(*reader, format.mime(), Keep::file(&path), &headers);
                    response
                        .headers_mut()
                        .insert(header::VARY, HeaderValue::from_static("Accept"));
                    response
                }
                // Remuxed as it's sent, so it has no length to range over.
                Shared::Video(body) => (
                    [
                        (header::CONTENT_TYPE, HeaderValue::from_static("video/mp4")),
                        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
                    ],
                    body,
                )
                    .into_response(),
            };
            let out = response.headers_mut();
            out.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            out.insert("x-robots-tag", HeaderValue::from_static("noindex"));
            if let Some(name) = download
                && let Ok(value) =
                    HeaderValue::from_str(&format!("attachment; filename=\"{name}\""))
            {
                out.insert(header::CONTENT_DISPOSITION, value);
            }
            response
        }
        // One answer for every refusal, so a URL says nothing about why.
        Err(()) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// What a link serves of one of its photos or videos.
enum Shared {
    /// A picture, its format and its sealed file's path.
    Picture(
        Box<noflex_crypto::DecryptingReader<std::fs::File>>,
        PhotoImageFormat,
        String,
    ),
    Video(axum::body::Body),
}

/// What was asked for, and the name to save it as when it's a download.
async fn open(
    state: &PhotoRouteState,
    link: &str,
    work: &str,
    file: &str,
    token: Option<&str>,
    avif: bool,
) -> Result<(Shared, Option<String>), ()> {
    let link = uuid::Uuid::parse_str(link)
        .map(ShareLinkId::from_uuid)
        .map_err(drop)?;
    let work = uuid::Uuid::parse_str(work)
        .map(WorkId::from_uuid)
        .map_err(drop)?;
    let claims = verify_media_token(&state.jwt, token.ok_or(())?).ok_or(())?;
    if claims.target != shared_photo_token_target(link) {
        return Err(());
    }
    let failed = |error: noflex_storage::StorageError| {
        tracing::error!(%error, "photos: reading a shared link failed");
    };
    let shared = state
        .storage
        .get_share_link(link)
        .await
        .map_err(failed)?
        .filter(|shared| shared.live_at(OffsetDateTime::now_utc()))
        .ok_or(())?;
    let (kind, download) = match file {
        "thumb" => (PhotoDerivativeKind::Thumb, false),
        "preview" | "video" => (PhotoDerivativeKind::Preview, false),
        "download" if shared.allow_download => (PhotoDerivativeKind::Preview, true),
        _ => return Err(()),
    };
    let asset = state
        .storage
        .share_link_asset(link, work)
        .await
        .map_err(failed)?
        .ok_or(())?;
    let video = asset.media == PhotoMedia::Video;
    if file == "video" && !video {
        return Err(());
    }
    // An edited photo is shown, and downloaded, as edited.
    let kind = if asset.edit.as_ref().is_some_and(|e| e.rendition.is_some()) {
        kind.edited()
    } else {
        kind
    };

    // A link never shows a locked photo, so this is always the library's key.
    let key = state
        .ingest
        .asset_key(
            &asset,
            noflex_core::UserId::from_uuid(uuid::Uuid::nil()),
            None,
        )
        .await
        .map_err(
            |error| tracing::warn!(%work, %error, "photos: a shared picture's key is out of reach"),
        )?;
    let name = download.then(|| {
        let taken = asset.taken_at;
        format!(
            "{}-{:04}{:02}{:02}-{}.{}",
            if video { "video" } else { "photo" },
            taken.year(),
            u8::from(taken.month()),
            taken.day(),
            &work.to_string()[..8],
            if video { "mp4" } else { "jpg" },
        )
    });
    if video && (file == "video" || download) {
        // What a browser plays: its AV1 copy once made, else what was sent.
        let files = state.storage.photo_files(work).await.map_err(failed)?;
        let source = [PhotoFileOrigin::Optimized, PhotoFileOrigin::Upload]
            .into_iter()
            .find_map(|origin| {
                files
                    .iter()
                    .find(|f| f.role == PhotoFileRole::Primary && f.origin == origin)
            })
            .ok_or(())?;
        let trim = asset.edit.as_ref().and_then(|edit| edit.recipe.trim);
        let body = super::trim::cut(
            state.ingest.clone(),
            &key,
            source,
            trim,
            super::trim::Metadata::Strip,
        )
        .await
        .map_err(|error| tracing::error!(%work, %error, "photos: playing a shared video failed"))?;
        return Ok((Shared::Video(body), name));
    }
    let (reader, format, path) = open_picture(state, &asset, &key, kind, avif && !download)
        .await
        .map_err(drop)?;
    Ok((Shared::Picture(Box::new(reader), format, path), name))
}
