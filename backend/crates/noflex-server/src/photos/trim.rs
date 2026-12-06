// SPDX-License-Identifier: AGPL-3.0-only

//! `GET /photos/assets/{work}/trimmed/{revision}`: a video's trimmed span as
//! one MP4, cut by ffmpeg without re-encoding, from the original while it's
//! kept and from its AV1 copy after.
//!
//! The video is sealed and too big to hand ffmpeg in memory, so it's lent
//! to ffmpeg on the loopback listener for as long as the cut takes.

use std::{process::Stdio, sync::Arc};

use axum::{
    body::{Body, Bytes},
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use noflex_auth::Principal;
use noflex_core::WorkId;
use noflex_storage::{
    PhotoAsset, PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoMedia, PhotoTrim,
};
use tokio::io::AsyncReadExt as _;

use super::{
    files::FileKey,
    ingest::{Ingest, IngestError},
    routes::PhotoRouteState,
};
use crate::stream::{TokenQuery, byte_route_principal, photo_token_target};

pub(super) async fn trimmed(
    State(state): State<PhotoRouteState>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path((work_id, revision)): Path<(String, i64)>,
    Query(query): Query<TokenQuery>,
    Query(strip): Query<super::privacy::StripQuery>,
) -> Response {
    let (principal, _) = match byte_route_principal(
        state.storage.as_ref(),
        &principal,
        &state.jwt,
        query.token.as_deref(),
        &photo_token_target(&work_id),
    )
    .await
    {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    let Ok(work) = uuid::Uuid::parse_str(&work_id).map(WorkId::from_uuid) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (key, source, trim, name, asset) = match trim_of(&state, principal, work, revision).await {
        Ok(found) => found,
        Err(status) => return status.into_response(),
    };
    // A cut is remuxed anyway, so anything left out leaves everything out.
    let metadata = match super::privacy::level_for(
        state.storage.as_ref(),
        principal.user_id,
        &asset,
        strip.level(),
    )
    .await
    {
        Ok(None) => Metadata::Keep,
        Ok(Some(_)) => Metadata::Strip,
        Err(error) => {
            tracing::error!(%work, %error, "photos: reading what's shared failed");
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };
    match cut(state.ingest.clone(), &key, &source, Some(trim), metadata).await {
        Ok(body) => {
            let mut headers = HeaderMap::new();
            headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("video/mp4"));
            headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            let stem = name
                .rsplit_once('.')
                .map_or(name.as_str(), |(stem, _)| stem);
            let safe: String = stem
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || "-_ ".contains(c) {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            if let Ok(value) =
                HeaderValue::from_str(&format!("attachment; filename=\"{safe}-trimmed.mp4\""))
            {
                headers.insert(header::CONTENT_DISPOSITION, value);
            }
            (StatusCode::OK, headers, body).into_response()
        }
        Err(error) => {
            tracing::error!(%work, %error, "photos: trimming a video failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The key the video is sealed under, the file to cut, the trim, the name
/// it was uploaded as and the video, when `revision` is its edit now. A
/// locked video is its owner's alone, from a session holding its folder
/// open.
async fn trim_of(
    state: &PhotoRouteState,
    principal: Principal,
    work: WorkId,
    revision: i64,
) -> Result<(FileKey, PhotoFile, PhotoTrim, String, PhotoAsset), StatusCode> {
    let internal = |error: noflex_storage::StorageError| {
        tracing::error!(%error, "photos: reading a trim failed");
        StatusCode::INTERNAL_SERVER_ERROR
    };
    let asset = state
        .storage
        .get_photo_asset(work)
        .await
        .map_err(internal)?
        .filter(|asset| asset.media == PhotoMedia::Video)
        .ok_or(StatusCode::NOT_FOUND)?;
    if asset.locked {
        if asset.owner_id != principal.user_id {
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
        Err(error) => {
            tracing::error!(%work, %error, "photos: no key for a trim");
            return Err(StatusCode::INTERNAL_SERVER_ERROR);
        }
    };
    let trim = asset
        .edit
        .as_ref()
        .filter(|edit| edit.revision == revision)
        .and_then(|edit| edit.recipe.trim)
        .ok_or(StatusCode::NOT_FOUND)?;
    let files = state.storage.photo_files(work).await.map_err(internal)?;
    let primary = |origin| {
        files
            .iter()
            .find(|f| f.role == PhotoFileRole::Primary && f.origin == origin)
            .cloned()
    };
    let source = primary(PhotoFileOrigin::Upload)
        .or_else(|| primary(PhotoFileOrigin::Optimized))
        .ok_or(StatusCode::NOT_FOUND)?;
    let name = state
        .storage
        .get_work(work)
        .await
        .map_err(internal)?
        .map(|work| work.title)
        .unwrap_or_default();
    Ok((key, source, trim, name, asset))
}

/// What a cut keeps of the video's own metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Metadata {
    /// Its owner's copy: when and where it was taken go with it.
    Keep,
    /// For anyone holding a public link, or shared it without location, or
    /// asking for less: none of it, so not where it was taken. Data tracks
    /// (a phone's timed location) are dropped either way.
    Strip,
}

/// Start ffmpeg remuxing `source`, cut to `trim` when there is one, returning
/// its output as it comes. ffmpeg stops, and the lease ends, when the body
/// is dropped.
pub(super) async fn cut(
    ingest: Arc<Ingest>,
    key: &FileKey,
    source: &PhotoFile,
    trim: Option<PhotoTrim>,
    metadata: Metadata,
) -> Result<Body, IngestError> {
    let lease = ingest.lend(key, source).await?;
    let seconds = |ms: u64| format!("{}.{:03}", ms / 1000, ms % 1000);
    let mut command = crate::subprocess::background_command(ingest.ffmpeg());
    lease.hand_to(&mut command);
    command.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
    if let Some(trim) = trim {
        command.args(["-ss", &seconds(trim.start_ms)]);
    }
    command
        .args(super::encode::video_input(&lease))
        .args(["-map", "0:v", "-map", "0:a?", "-c", "copy", "-dn", "-sn"]);
    if metadata == Metadata::Strip {
        command.args([
            "-map_metadata",
            "-1",
            "-map_metadata:s:v",
            "-1",
            "-map_metadata:s:a",
            "-1",
            "-map_chapters",
            "-1",
            "-fflags",
            "+bitexact",
        ]);
    }
    if let Some(end) = trim.and_then(|trim| trim.end_ms.map(|end| (trim.start_ms, end))) {
        command.args(["-t", &seconds(end.1.saturating_sub(end.0))]);
    }
    command
        .args([
            "-f",
            "mp4",
            "-movflags",
            "frag_keyframe+empty_moov+default_base_moof",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn()?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| std::io::Error::other("ffmpeg has no output"))?;
    let (tx, rx) = tokio::sync::mpsc::channel::<std::io::Result<Bytes>>(8);
    tokio::spawn(async move {
        // Lent until ffmpeg is done with it.
        let _lease = lease;
        let mut buffer = vec![0u8; 256 << 10];
        loop {
            match stdout.read(&mut buffer).await {
                Ok(0) => break,
                Ok(n) => {
                    if tx
                        .send(Ok(Bytes::copy_from_slice(&buffer[..n])))
                        .await
                        .is_err()
                    {
                        break; // The client went away; dropping the child kills ffmpeg.
                    }
                }
                Err(error) => {
                    let _ = tx.send(Err(error)).await;
                    break;
                }
            }
        }
        drop(stdout);
        if let Ok(output) = child.wait_with_output().await
            && !output.status.success()
        {
            tracing::warn!(stderr = %String::from_utf8_lossy(&output.stderr), "photos: ffmpeg stopped trimming");
        }
    });
    Ok(Body::from_stream(futures::stream::unfold(
        rx,
        |mut rx| async move { rx.recv().await.map(|item| (item, rx)) },
    )))
}
