// SPDX-License-Identifier: AGPL-3.0-only
//
// Plugins' API mounts: an API that apps outside NoFlex speak (a music app's
// Subsonic, say), served at the server's `/{prefix}/` once an administrator
// grants it. This edge reads the request, checks the API key it carries
// under the login throttle, and asks the mount to answer for the key's user,
// or for no one with why. A mount's answer is a body, or a track or artwork
// that's sent from here with ranges, as the server's own routes send them.

use std::{path::PathBuf, sync::Arc, time::Duration};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};
use futures::StreamExt as _;
use noflex_auth::{ClientAddr, LoginThrottle, Principal, hash_api_key, user_for_music_key};
use noflex_core::{AudioCodec, ImageKind, WorkId, WorkKind};
use noflex_plugin_host::{
    PluginRegistry,
    api_mount::{
        ApiAnswer, ApiCaller, ApiMount, ApiMountError, ApiMountSpec, ApiRequest, AudioFormat,
        AuthFailure, BodyFormat, KeyScope,
    },
    http_routes::decode_component,
};
use noflex_storage::{Storage, domain::ImageTarget};
use noflex_transcoder::{
    AudioContainer, AudioFormatSupport, AudioPlaybackOptions, AudioQuality, AudioRoute,
    decide_audio, probe::ProbeReport,
};
use serde::Deserialize as _;
use tokio::time::Instant;

use crate::{images, stream, traffic::PeerAddr};

/// How long a request's form and the mount's answer may take, as GraphQL's
/// requests are cut. Sending a track or artwork the mount named isn't the
/// mount's work and isn't held to it: a long track's encode can take longer.
const TIMEOUT: Duration = Duration::from_secs(10);
/// A query long enough for a protocol that sends a playlist's or a queue's
/// ids in its URL.
const MAX_QUERY_BYTES: usize = 64 * 1024;
const MAX_PAIRS: usize = 4096;
/// A form body, as a protocol posts the same fields it would put in a URL.
const MAX_FORM_BYTES: usize = 1024 * 1024;

/// What the mount edge serves from.
/// How a mount asked for a track to be sent.
#[derive(Debug, Clone, Copy)]
struct Asked {
    format: AudioFormat,
    max_bitrate_kbps: Option<u32>,
    /// Where an encode starts, in ms into the track.
    start_ms: u64,
    download: bool,
}

pub struct ApiMounts {
    pub registry: Arc<PluginRegistry>,
    pub storage: Arc<dyn Storage>,
    /// Shared with sign-in, so a client guessing keys is held back as one
    /// guessing passwords is.
    pub throttle: Arc<LoginThrottle>,
    /// Encodes and remuxes; without it every track is sent as stored.
    pub audio: Option<Arc<stream::AudioCache>>,
    pub image_cache_dir: PathBuf,
}

/// Middleware in front of every other route: a request whose first segment
/// is a granted mount's prefix is the mount's; anything else passes on.
pub async fn route(State(mounts): State<Arc<ApiMounts>>, request: Request, next: Next) -> Response {
    let path = request.uri().path().trim_start_matches('/');
    let (prefix, rest) = path.split_once('/').unwrap_or((path, ""));
    let Some(mount) = mounts.registry.api_mount(prefix) else {
        return next.run(request).await;
    };
    let rest = rest.to_owned();
    mounts.serve(&mount, rest, request).await
}

impl ApiMounts {
    async fn serve(&self, mount: &ApiMount, path: String, request: Request) -> Response {
        let deadline = Instant::now() + TIMEOUT;
        let (parts, body) = request.into_parts();
        let method = parts.method.clone();
        if !matches!(method, Method::GET | Method::HEAD | Method::POST) {
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        let Some(path) = decode_component(&path, false) else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let mut params = match pairs(parts.uri.query().unwrap_or_default()) {
            Ok(params) => params,
            Err(status) => return status.into_response(),
        };
        if method == Method::POST && form_encoded(&parts.headers) {
            match tokio::time::timeout_at(deadline, read_form(body)).await {
                Ok(Ok(form)) => params.extend(form),
                Ok(Err(status)) => return status.into_response(),
                Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
            }
        }
        let client = parts
            .extensions
            .get::<ConnectInfo<PeerAddr>>()
            .map(|ConnectInfo(PeerAddr(peer))| ClientAddr(peer.ip().to_canonical()));
        let (auth, params) = self.authenticate(mount.spec(), params, client).await;
        let principal = auth.as_ref().ok().map(|caller| Principal {
            user_id: caller.user,
            is_admin: caller.admin,
            session_id: None,
        });
        let request = ApiRequest {
            method: method.as_str().to_owned(),
            path,
            params,
            auth,
        };
        let answer = match mount.call(request, deadline.into_std()).await {
            Ok(answer) => answer,
            Err(error) => return mount_status(error).into_response(),
        };
        let range = parts
            .headers
            .get(header::RANGE)
            .and_then(|value| value.to_str().ok());
        let response = match (answer, principal) {
            (
                ApiAnswer::Body {
                    status,
                    format,
                    content,
                },
                _,
            ) => body_response(status, format, content),
            (
                ApiAnswer::Media {
                    track,
                    format,
                    max_bitrate_kbps,
                    start_ms,
                    download,
                },
                Some(principal),
            ) => {
                let asked = Asked {
                    format,
                    max_bitrate_kbps,
                    start_ms,
                    download,
                };
                self.media(&principal, track, asked, range).await
            }
            (ApiAnswer::Artwork { work, size }, Some(principal)) => {
                self.artwork(&principal, work, size).await
            }
            // The host answers no one with anything but a body.
            _ => StatusCode::BAD_GATEWAY.into_response(),
        };
        if method == Method::HEAD {
            let (parts, _) = response.into_parts();
            return Response::from_parts(parts, Body::empty());
        }
        response
    }

    /// Who the request acts for, and its params without the credential or
    /// the fields the mount refuses, which never reach the plugin.
    async fn authenticate(
        &self,
        spec: &ApiMountSpec,
        params: Vec<(String, String)>,
        client: Option<ClientAddr>,
    ) -> (Result<ApiCaller, AuthFailure>, Vec<(String, String)>) {
        let mut keys = Vec::new();
        let mut refused = false;
        let mut kept = Vec::with_capacity(params.len());
        for (name, value) in params {
            if name == spec.credential {
                keys.push(value);
            } else if spec.refused.contains(&name) {
                refused = true;
            } else {
                kept.push((name, value));
            }
        }
        let auth = match (keys.as_slice(), refused) {
            ([], false) => Err(AuthFailure::Missing),
            ([], true) => Err(AuthFailure::Unsupported),
            ([key], false) => self.check_key(spec.key_scope, key, client).await,
            _ => Err(AuthFailure::Conflicting),
        };
        (auth, kept)
    }

    /// The user `key` opens the mount for. Only a key is a guess, so only
    /// a key counts against the throttle: a password a legacy app keeps
    /// sending is refused without locking out its client.
    async fn check_key(
        &self,
        scope: KeyScope,
        key: &str,
        client: Option<ClientAddr>,
    ) -> Result<ApiCaller, AuthFailure> {
        // Every key is its own account, so a spray of guesses is held back
        // by its client and a lockout never reaches another app's key.
        let account = format!("api-key:{}", &hash_api_key(key)[..16]);
        let Ok(attempt) = self.throttle.begin(&account, client) else {
            return Err(AuthFailure::Invalid);
        };
        let opened = match scope {
            KeyScope::Music => user_for_music_key(self.storage.as_ref(), key).await,
        };
        match opened {
            Ok(user) => {
                attempt.succeeded();
                Ok(ApiCaller {
                    user: user.id,
                    username: user.username,
                    admin: user.is_admin,
                })
            }
            Err(_) => {
                attempt.failed();
                Err(AuthFailure::Invalid)
            }
        }
    }

    /// Send `track` as asked, to a caller who can see it: as stored, or
    /// remuxed or encoded once into the audio cache, with ranges either way.
    /// An encode asked for from a time starts there; the file as stored is
    /// sent whole.
    async fn media(
        &self,
        principal: &Principal,
        track: WorkId,
        asked: Asked,
        range: Option<&str>,
    ) -> Response {
        let Asked {
            format,
            max_bitrate_kbps,
            start_ms,
            download,
        } = asked;
        let storage = self.storage.as_ref();
        if let Err(status) = stream::work_access(storage, principal, track).await {
            return status.into_response();
        }
        let file = match self.track_file(track).await {
            Ok(Some(file)) => file,
            Ok(None) => return StatusCode::NOT_FOUND.into_response(),
            Err(status) => return status.into_response(),
        };
        if let Err(status) = stream::media_access(storage, principal, file.id).await {
            return status.into_response();
        }
        let restrictions = if principal.is_admin {
            None
        } else {
            match storage.get_user_restrictions(principal.user_id).await {
                Ok(restrictions) => restrictions,
                Err(error) => {
                    tracing::error!(%error, "api mount: restrictions unread");
                    return StatusCode::INTERNAL_SERVER_ERROR.into_response();
                }
            }
        };
        let ceiling = [
            max_bitrate_kbps.map(|kbps| u64::from(kbps) * 1000),
            restrictions.as_ref().and_then(|r| r.max_stream_bitrate_bps),
        ]
        .into_iter()
        .flatten()
        .min();
        let transcodes = restrictions
            .as_ref()
            .is_none_or(|r| r.max_concurrent_transcodes != Some(0));
        let probe = ProbeReport::deserialize(&file.probe.0).ok();
        let format = match format {
            // An administrator's bitrate cap holds for the file as stored too.
            AudioFormat::Original
                if restrictions
                    .as_ref()
                    .and_then(|r| r.max_stream_bitrate_bps)
                    .is_some() =>
            {
                AudioFormat::Aac
            }
            format => format,
        };
        let plan = match (format, &probe, &self.audio) {
            (AudioFormat::Original, ..) | (_, None, _) | (_, _, None) => None,
            (format, Some(probe), Some(_)) => {
                let support = match format {
                    AudioFormat::Opus => (AudioContainer::Ogg, AudioCodec::Opus),
                    AudioFormat::Flac => (AudioContainer::Flac, AudioCodec::Flac),
                    AudioFormat::Mp3 => (AudioContainer::Mp3, AudioCodec::Mp3),
                    _ => (AudioContainer::M4a, AudioCodec::Aac),
                };
                let options = AudioPlaybackOptions {
                    quality: tier(ceiling),
                    formats: vec![AudioFormatSupport {
                        container: support.0,
                        codecs: vec![support.1],
                    }],
                    max_sample_rate: None,
                    max_bit_depth: None,
                    max_channels: None,
                };
                decide_audio(probe, 0, &options, ceiling).ok()
            }
        };
        let response = match (plan, probe, &self.audio) {
            (Some(plan), Some(probe), Some(cache))
                if plan.route != AudioRoute::Direct
                    && (transcodes || plan.route == AudioRoute::Remux) =>
            {
                let name = cache.prepare_from(&file, &probe, &plan, start_ms);
                cache.serve(&name, range).await
            }
            _ => stream::serve_media_file(&self.storage, file.id, range).await,
        };
        if download && response.status().is_success() {
            let mut response = response;
            response.headers_mut().insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("attachment"),
            );
            return response;
        }
        response
    }

    /// The first file of a track's first edition.
    async fn track_file(
        &self,
        track: WorkId,
    ) -> Result<Option<noflex_storage::domain::MediaFile>, StatusCode> {
        let fail = |error: noflex_storage::StorageError| {
            tracing::error!(%error, "api mount: track file unread");
            StatusCode::INTERNAL_SERVER_ERROR
        };
        let storage = self.storage.as_ref();
        match storage.get_work(track).await.map_err(fail)? {
            Some(work) if work.kind == WorkKind::Track => {}
            _ => return Ok(None),
        }
        let Some(edition) = storage
            .editions_for_work(track)
            .await
            .map_err(fail)?
            .into_iter()
            .next()
        else {
            return Ok(None);
        };
        Ok(storage
            .media_files_for_edition(edition.id)
            .await
            .map_err(fail)?
            .into_iter()
            .next())
    }

    /// `work`'s artwork, to a caller who can see it, at most `size` pixels
    /// on its longer edge; a track without its own shows its album's.
    async fn artwork(&self, principal: &Principal, work: WorkId, size: Option<u32>) -> Response {
        let storage = self.storage.as_ref();
        if let Err(status) = stream::work_access(storage, principal, work).await {
            return status.into_response();
        }
        let query = || images::ImageQuery {
            w: size,
            h: size,
            fill: None,
            anchor: None,
            source: None,
            token: None,
        };
        let own = images::serve_image(
            &self.storage,
            &self.image_cache_dir,
            ImageTarget::Work(work),
            ImageKind::Primary,
            query(),
        )
        .await;
        if own.status() != StatusCode::NOT_FOUND {
            return private(own);
        }
        let parent = match storage.get_work(work).await {
            Ok(Some(found)) if found.kind == WorkKind::Track => found.parent_id,
            _ => None,
        };
        let Some(album) = parent else {
            return own;
        };
        if stream::work_access(storage, principal, album)
            .await
            .is_err()
        {
            return own;
        }
        private(
            images::serve_image(
                &self.storage,
                &self.image_cache_dir,
                ImageTarget::Work(album),
                ImageKind::Primary,
                query(),
            )
            .await,
        )
    }
}

/// Artwork sent through a key is the key's user's: no shared cache keeps it.
fn private(mut response: Response) -> Response {
    if response.status().is_success() {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("private, max-age=86400"),
        );
    }
    response
}

/// The lossy tier a bitrate ceiling fits in; the original's otherwise.
fn tier(ceiling: Option<u64>) -> AudioQuality {
    match ceiling {
        None => AudioQuality::Original,
        Some(bps) if bps >= 256_000 => AudioQuality::High,
        Some(bps) if bps >= 160_000 => AudioQuality::Medium,
        Some(bps) if bps >= 96_000 => AudioQuality::Low,
        Some(_) => AudioQuality::Minimum,
    }
}

fn mount_status(error: ApiMountError) -> StatusCode {
    match error {
        ApiMountError::NotFound => StatusCode::NOT_FOUND,
        ApiMountError::Busy => StatusCode::SERVICE_UNAVAILABLE,
        ApiMountError::TimedOut => StatusCode::GATEWAY_TIMEOUT,
        ApiMountError::BadGuest => StatusCode::BAD_GATEWAY,
    }
}

fn body_response(status: u16, format: BodyFormat, content: Vec<u8>) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY);
    let content_type = match format {
        BodyFormat::Xml => "text/xml; charset=utf-8",
        BodyFormat::Json => "application/json",
        BodyFormat::Javascript => "application/javascript; charset=utf-8",
        BodyFormat::Text => "text/plain; charset=utf-8",
    };
    (
        status,
        [
            (header::CONTENT_TYPE, content_type),
            (header::CACHE_CONTROL, "no-store"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        content,
    )
        .into_response()
}

fn form_encoded(headers: &axum::http::HeaderMap) -> bool {
    headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|mime| {
            mime.trim()
                .eq_ignore_ascii_case("application/x-www-form-urlencoded")
        })
}

async fn read_form(body: Body) -> Result<Vec<(String, String)>, StatusCode> {
    let mut data = body.into_data_stream();
    let mut bytes = Vec::new();
    while let Some(chunk) = data.next().await {
        let chunk = chunk.map_err(|_| StatusCode::BAD_REQUEST)?;
        if chunk.len() > MAX_FORM_BYTES - bytes.len() {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        bytes.extend_from_slice(&chunk);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| StatusCode::BAD_REQUEST)?;
    pairs_within(text, MAX_FORM_BYTES).map_err(|status| {
        if status == StatusCode::URI_TOO_LONG {
            StatusCode::PAYLOAD_TOO_LARGE
        } else {
            status
        }
    })
}

fn pairs(query: &str) -> Result<Vec<(String, String)>, StatusCode> {
    pairs_within(query, MAX_QUERY_BYTES)
}

/// `raw`'s `name=value` pairs, decoded as a form is, in order.
fn pairs_within(raw: &str, most: usize) -> Result<Vec<(String, String)>, StatusCode> {
    if raw.len() > most {
        return Err(StatusCode::URI_TOO_LONG);
    }
    let mut out = Vec::new();
    for pair in raw.split('&').filter(|pair| !pair.is_empty()) {
        if out.len() == MAX_PAIRS {
            return Err(StatusCode::URI_TOO_LONG);
        }
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let name = decode_component(name, true).ok_or(StatusCode::BAD_REQUEST)?;
        let value = decode_component(value, true).ok_or(StatusCode::BAD_REQUEST)?;
        out.push((name, value));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_and_query_decode_alike() {
        assert_eq!(
            pairs("id=a&id=b%2Bc&q=one+two&flag").unwrap(),
            [
                ("id".into(), "a".into()),
                ("id".into(), "b+c".into()),
                ("q".into(), "one two".into()),
                ("flag".into(), String::new()),
            ]
        );
        assert_eq!(pairs("bad=%zz"), Err(StatusCode::BAD_REQUEST));
        assert_eq!(
            pairs(&"x=1&".repeat(MAX_PAIRS + 1)),
            Err(StatusCode::URI_TOO_LONG)
        );
    }

    #[test]
    fn a_ceiling_picks_the_tier_it_fits() {
        assert_eq!(tier(None), AudioQuality::Original);
        assert_eq!(tier(Some(320_000)), AudioQuality::High);
        assert_eq!(tier(Some(192_000)), AudioQuality::Medium);
        assert_eq!(tier(Some(128_000)), AudioQuality::Low);
        assert_eq!(tier(Some(32_000)), AudioQuality::Minimum);
    }
}
