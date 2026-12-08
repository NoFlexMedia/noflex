// SPDX-License-Identifier: AGPL-3.0-only
//
// Posters, backdrops and photos of titles outside the library. The bytes
// come from the discovery provider's image hook: the host never fetches a
// provider URL, and a URL names an image only by a token the server signed
// over (provider, handle) when it offered it, so a client can't have a
// plugin fetch anything it wasn't offered. The token is the credential, as
// for an `<img>` with no header; what it opens is public artwork. Posters
// kept for requests and watchlists are served from the image cache the same
// way, by a token signed over their file name.

use std::sync::Arc;

use axum::{
    Router,
    extract::{Path, Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use noflex_auth::JwtConfig;
use noflex_plugin_host::{
    catalog::{Catalog, CatalogError, ImageRef},
    requests::RequestService,
};

/// Must match `noflex_graphql`'s signing purpose for these URLs.
const PURPOSE: &str = "discover-image";
/// Must match `noflex_graphql::requests::TITLE_ART_PURPOSE`.
const TITLE_ART_PURPOSE: &str = "title-art";

#[derive(Clone)]
pub struct DiscoverImageState {
    pub catalog: Arc<Catalog>,
    pub jwt: Arc<JwtConfig>,
    pub requests: Arc<RequestService>,
}

#[derive(serde::Deserialize)]
pub struct ImageQuery {
    /// `full` for the original; a card-sized rendition otherwise.
    size: Option<String>,
}

/// `GET /discover/images/{token}` and `GET /title-art/{token}`.
pub fn routes(state: DiscoverImageState) -> Router {
    Router::new()
        .route("/discover/images/{token}", get(image))
        .route("/title-art/{token}", get(kept_poster))
        .with_state(state)
}

/// A poster kept for a request or a watchlist item. Its file never changes:
/// a new poster is a new file.
async fn kept_poster(
    State(state): State<DiscoverImageState>,
    Path(token): Path<String>,
) -> Response {
    let Some(name) = noflex_auth::verify_payload(&state.jwt, TITLE_ART_PURPOSE, &token)
        .and_then(|name| String::from_utf8(name).ok())
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some(path) = state.requests.poster_path(&name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mime = match name.rsplit('.').next() {
        Some("jpg") => "image/jpeg",
        Some("png") => "image/png",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, mime.to_string()),
                (
                    header::CACHE_CONTROL,
                    "public, max-age=604800, immutable".into(),
                ),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
            ],
            bytes,
        )
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn image(
    State(state): State<DiscoverImageState>,
    Path(token): Path<String>,
    Query(query): Query<ImageQuery>,
) -> Response {
    let Some(payload) = noflex_auth::verify_payload(&state.jwt, PURPOSE, &token) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let Some((provider, handle)) = std::str::from_utf8(&payload)
        .ok()
        .and_then(|p| p.split_once('\n'))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let image = ImageRef {
        provider: provider.to_string(),
        handle: handle.to_string(),
    };
    let preview = query.size.as_deref() != Some("full");
    match state.catalog.image(&image, preview).await {
        Ok((mime, bytes)) if mime.starts_with("image/") => (
            [
                (header::CONTENT_TYPE, mime),
                // The same token always names the same image.
                (
                    header::CACHE_CONTROL,
                    "public, max-age=604800, immutable".into(),
                ),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".into()),
            ],
            bytes,
        )
            .into_response(),
        Ok(_) => StatusCode::BAD_GATEWAY.into_response(),
        Err(CatalogError::NotFound) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::debug!(%provider, %error, "discovery image failed");
            StatusCode::BAD_GATEWAY.into_response()
        }
    }
}
