// SPDX-License-Identifier: AGPL-3.0-only

//! The map behind Photos' Places, served from this server's origin: the
//! `map-tiles` plugin fetches each style, tile, font and sprite from the
//! public map once, and the server keeps it in its cache for as long as the
//! plugin says, so viewers' addresses and where they look never reach the
//! map's host, and a tile many people look at is fetched once.

use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    Router,
    extract::{Path, State},
    http::{HeaderValue, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
    routing::get,
};
use noflex_auth::{JwtConfig, Principal, auth_middleware};
use noflex_plugin_host::PluginRegistry;
use noflex_storage::Storage;
use serde::{Deserialize, Serialize};
use sha2::Digest as _;
use time::OffsetDateTime;

/// Longest path asked for; the map's longest is a font range.
const MAX_PATH: usize = 300;
/// Cached resources past this total are evicted oldest first.
const MAX_CACHE_BYTES: u64 = 2 << 30;
/// How often the cache is trimmed.
const TRIM_EVERY: Duration = Duration::from_secs(60 * 60);

#[derive(Clone)]
struct MapState {
    registry: Arc<PluginRegistry>,
    dir: PathBuf,
}

/// A cached resource's headers, beside its body.
#[derive(Serialize, Deserialize)]
struct Meta {
    content_type: String,
    #[serde(with = "time::serde::rfc3339")]
    expires: OffsetDateTime,
}

/// `GET /photos/map/{*path}` for any signed-in user, cached under `dir`.
pub fn map_routes(
    registry: Arc<PluginRegistry>,
    dir: PathBuf,
    jwt: Arc<JwtConfig>,
    storage: Arc<dyn Storage>,
) -> Router {
    tokio::spawn(trim(dir.clone()));
    Router::new()
        .route("/photos/map/{*path}", get(resource))
        .with_state(MapState { registry, dir })
        .layer(middleware::from_fn(auth_middleware))
        .layer(axum::Extension(jwt.as_ref().clone()))
        .layer(axum::Extension(storage))
}

fn cached(dir: &std::path::Path, path: &str) -> (PathBuf, PathBuf) {
    let key: String = sha2::Sha256::digest(path.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    (dir.join(&key), dir.join(format!("{key}.json")))
}

fn respond(content_type: &str, max_age: i64, body: Vec<u8>) -> Response {
    let mut response = body.into_response();
    let headers = response.headers_mut();
    if let Ok(value) = HeaderValue::from_str(content_type) {
        headers.insert(header::CONTENT_TYPE, value);
    }
    if let Ok(value) = HeaderValue::from_str(&format!("private, max-age={}", max_age.max(0))) {
        headers.insert(header::CACHE_CONTROL, value);
    }
    response
}

async fn resource(
    State(state): State<MapState>,
    axum::Extension(principal): axum::Extension<Principal>,
    Path(path): Path<String>,
) -> Result<Response, StatusCode> {
    if principal.user_id.into_uuid().is_nil() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    if path.len() > MAX_PATH {
        return Err(StatusCode::NOT_FOUND);
    }
    let (body_path, meta_path) = cached(&state.dir, &path);
    let now = OffsetDateTime::now_utc();
    if let (Ok(meta), Ok(body)) = (
        tokio::fs::read(&meta_path).await,
        tokio::fs::read(&body_path).await,
    ) && let Ok(meta) = serde_json::from_slice::<Meta>(&meta)
        && meta.expires > now
    {
        let left = (meta.expires - now).whole_seconds();
        return Ok(respond(&meta.content_type, left, body));
    }
    let plugin = state
        .registry
        .map_tiles_plugin()
        .ok_or(StatusCode::NOT_FOUND)?;
    let fetched = plugin.call_map_fetch(path.clone()).await.map_err(|error| {
        tracing::warn!(%error, "photos map: dispatch failed");
        StatusCode::BAD_GATEWAY
    })?;
    let found = fetched.map_err(|error| {
        use noflex_plugin_host::map_tiles::noflex::plugin::types::PluginError as E;
        match error {
            E::BadInput(_) | E::NotFound => StatusCode::NOT_FOUND,
            E::Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            E::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
            other => {
                tracing::warn!(error = ?other, "photos map: fetch failed");
                StatusCode::BAD_GATEWAY
            }
        }
    })?;
    let meta = Meta {
        content_type: found.content_type.clone(),
        expires: now + Duration::from_secs(u64::from(found.max_age_secs)),
    };
    // A cache that can't be written still answers; the next ask fetches again.
    if tokio::fs::create_dir_all(&state.dir).await.is_ok()
        && tokio::fs::write(&body_path, &found.body).await.is_ok()
        && let Ok(meta) = serde_json::to_vec(&meta)
    {
        let _ = tokio::fs::write(&meta_path, meta).await;
    }
    Ok(respond(
        &found.content_type,
        i64::from(found.max_age_secs),
        found.body,
    ))
}

/// Keeps the cache under [`MAX_CACHE_BYTES`], least recently written first.
async fn trim(dir: PathBuf) {
    let mut tick = tokio::time::interval(TRIM_EVERY);
    loop {
        tick.tick().await;
        let dir = dir.clone();
        let _ = tokio::task::spawn_blocking(move || {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                return;
            };
            let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = entries
                .flatten()
                .filter_map(|entry| {
                    let meta = entry.metadata().ok()?;
                    Some((meta.modified().ok()?, meta.len(), entry.path()))
                })
                .collect();
            let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
            files.sort();
            for (_, size, path) in files {
                if total <= MAX_CACHE_BYTES {
                    break;
                }
                if std::fs::remove_file(&path).is_ok() {
                    total -= size;
                }
            }
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_cached_under_its_hash() {
        let (body, meta) = cached(std::path::Path::new("/c"), "planet/v/1/2/3.pbf");
        assert_eq!(body.parent(), Some(std::path::Path::new("/c")));
        assert_eq!(meta.extension().and_then(|e| e.to_str()), Some("json"));
        assert_ne!(cached(std::path::Path::new("/c"), "planet").0, body);
    }
}
