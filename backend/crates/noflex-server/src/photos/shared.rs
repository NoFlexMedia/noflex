// SPDX-License-Identifier: AGPL-3.0-only

//! `GET /photos/shared/{link}/{work}/{thumb|preview|download}`: the pictures
//! of a public link, for whoever opened it, signed in or not.
//!
//! The only content the server hands out without an account, so it is
//! narrow. A URL works only with the token `publicPhotoShare` signed for
//! its link, which it signs only after the link's password when it has one.
//! Every request reads the link again, so deleting it or letting it expire
//! stops its URLs at once, and serves only a photo the link shows now. It
//! serves the pictures made from a photo, never its original: those are
//! re-encoded from pixels alone, so nothing of where it was taken survives.
//! They're AVIF when the request accepts it and JPEG otherwise, except a
//! download, which is always JPEG.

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
use noflex_storage::{PhotoDerivativeKind, PhotoImageFormat};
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
        // Kept only until shown again, when the link is read afresh.
        Ok((reader, format, path, download)) => {
            let mut response = serve_sealed(reader, format.mime(), Keep::file(&path), &headers);
            let out = response.headers_mut();
            out.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            out.insert("x-robots-tag", HeaderValue::from_static("noindex"));
            out.insert(header::VARY, HeaderValue::from_static("Accept"));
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

/// The picture asked for, its format and sealed file's path, and the name
/// to save it as when it's a download.
async fn open(
    state: &PhotoRouteState,
    link: &str,
    work: &str,
    file: &str,
    token: Option<&str>,
    avif: bool,
) -> Result<
    (
        noflex_crypto::DecryptingReader<std::fs::File>,
        PhotoImageFormat,
        String,
        Option<String>,
    ),
    (),
> {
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
        "preview" => (PhotoDerivativeKind::Preview, false),
        "download" if shared.allow_download => (PhotoDerivativeKind::Preview, true),
        _ => return Err(()),
    };
    let asset = state
        .storage
        .share_link_asset(link, work)
        .await
        .map_err(failed)?
        .ok_or(())?;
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
    let (reader, format, path) = open_picture(state, &asset, &key, kind, avif && !download)
        .await
        .map_err(drop)?;
    let name = download.then(|| {
        let taken = asset.taken_at;
        format!(
            "photo-{:04}{:02}{:02}-{}.jpg",
            taken.year(),
            u8::from(taken.month()),
            taken.day(),
            &work.to_string()[..8]
        )
    });
    Ok((reader, format, path, name))
}
