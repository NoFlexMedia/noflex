// SPDX-License-Identifier: AGPL-3.0-only
//
// Streaming covers direct play, HLS job serving, and the playback-session
// control plane. The session plane lives behind
// [`ServerPlaybackSessions`], wired into the GraphQL
// `startPlaybackSession`/`stopPlaybackSession` mutations; the byte-serving
// functions are wrapped by thin axum handlers in `main.rs` that only do
// auth and path parsing. The integration tests in `tests/it/stream.rs` call
// them directly, mirroring how `download_serve` is structured.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use async_graphql::ID;
use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};
use noflex_auth::{JwtConfig, Principal, issue_media_token, verify_media_token};
use noflex_core::{
    AudioCodec, ChannelId, DomainEvent, DomainEventBus, EditionId, MediaFileId, PlayTarget,
    SessionId, SubtitleCodec, UserId, VideoCodec, WorkId,
};
use noflex_graphql::{
    ActiveStreamRecord, PhotoPlaybackStart, PhotoViewer, PlaybackError, PlaybackProgress,
    PlaybackRouteKind, PlaybackSession, PlaybackSessionService, PlaybackStart, PlaybackState,
    SmartDownloadFile, StreamQuality, SubtitleDelivery, TranscodeProgress,
};
use noflex_plugin_host::SubtitleService;
use noflex_storage::{
    Storage,
    domain::{MediaFile, OptimizedVersion, OptimizedVersionStatus, SubtitleTrack},
};
use noflex_transcoder::{
    AudioPlan, ClientCapabilities, DecideOptions, EncodedVideo, Encoder, FetchError, Fetched,
    FfmpegJobManager, HlsSegmentContainer, HwBackend, JobHandle, JobStatus, LadderEntry,
    PlaybackDecision, PlaybackDecisionInfo, PlaybackRoute, PlaylistType, SegmentConfig,
    TranscodeInput, TranscodeJobRegistry, TranscodePlan, TranscodeReasons, TranscodeRequest,
    Transcoder, VaapiTonemap, VideoPlan, decide, fit_pixels, hls::HlsVariant, hwdecode::HwDecoder,
    optimize::version_plays, probe::ProbeReport, scaled_bitrate_kbps, subtitles,
};
use serde::Deserialize;
use time::OffsetDateTime;
use tokio::io::AsyncReadExt;

use crate::{
    config::TranscoderConfig,
    file_serve::{OpenedFile, RootCapability, ServeOpts, open_from_roots, serve_file},
    photos::PhotoStreams,
};

mod photo;
mod start;

// Header-less players fetch the minted URLs directly, so the TTL spans a
// long viewing session.
const MEDIA_TOKEN_TTL: Duration = Duration::from_secs(6 * 60 * 60);
/// Downloads run in the background of a device that may wait days for Wi-Fi,
/// and their retries reuse the URL they were given. The token still dies with
/// the login it's bound to.
const DOWNLOAD_TOKEN_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// `?token=` on byte routes: a scoped media token standing in for a
/// session credential on players that can't set headers.
#[derive(Debug, Clone, Deserialize)]
pub struct TokenQuery {
    pub token: Option<String>,
}

/// Resolve the caller of a byte route. A header-authenticated principal
/// wins; otherwise `?token=` must verify, name `target`, its `sub` must
/// still be a user, and its session (if bound to one) must still be live
/// and theirs; that user becomes the principal with their current admin
/// flag. The token replaces the header credential, not
/// authorization: callers must still run the returned principal's
/// access checks.
///
/// Also returns the verified token (only when it belongs to the
/// returned principal) so playlist handlers can propagate it to segment
/// URIs. Fails with `401` when neither credential is usable.
pub async fn byte_route_principal(
    storage: &dyn Storage,
    principal: &Principal,
    jwt: &JwtConfig,
    token: Option<&str>,
    target: &str,
) -> Result<(Principal, Option<String>), StatusCode> {
    let verified = token.and_then(|raw| {
        verify_media_token(jwt, raw)
            .filter(|claims| claims.target == target)
            .map(|claims| (raw.to_string(), claims))
    });
    if principal.is_authenticated() {
        let token = verified
            .filter(|(_, claims)| claims.user == principal.user_id)
            .map(|(raw, _)| raw);
        return Ok((*principal, token));
    }
    let (raw, claims) = verified.ok_or(StatusCode::UNAUTHORIZED)?;
    if let Some(session) = claims.session {
        let live = storage
            .get_session(session)
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .is_some_and(|row| {
                row.user_id == claims.user
                    && row.expires_at > OffsetDateTime::now_utc()
                    && row.locked_at.is_none()
            });
        if !live {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }
    let user = storage
        .get_user(claims.user)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    Ok((
        Principal {
            user_id: claims.user,
            is_admin: user.is_admin,
            session_id: claims.session,
        },
        Some(raw),
    ))
}

fn request_user(principal: &Principal) -> Result<noflex_storage::RequestUser, StatusCode> {
    if !principal.is_authenticated() {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(noflex_storage::RequestUser {
        user_id: principal.user_id,
        is_admin: principal.is_admin,
    })
}

fn visible(result: noflex_storage::StorageResult<bool>) -> Result<(), StatusCode> {
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(StatusCode::NOT_FOUND),
        Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR),
    }
}

/// `401` for an anonymous principal, `404` when the media file is
/// missing or outside the principal's access (admins see everything).
pub async fn media_access(
    storage: &dyn Storage,
    principal: &Principal,
    media: MediaFileId,
) -> Result<(), StatusCode> {
    let user = request_user(principal)?;
    visible(noflex_storage::access::user_can_access_media_file(storage, user, media).await)
}

/// As [`media_access`], for a work.
pub async fn work_access(
    storage: &dyn Storage,
    principal: &Principal,
    work: WorkId,
) -> Result<(), StatusCode> {
    let user = request_user(principal)?;
    visible(noflex_storage::access::user_can_access_work(storage, user, work).await)
}

/// As [`media_access`], for an edition.
pub async fn edition_access(
    storage: &dyn Storage,
    principal: &Principal,
    edition: EditionId,
) -> Result<(), StatusCode> {
    let user = request_user(principal)?;
    visible(noflex_storage::access::user_can_access_edition(storage, user, edition).await)
}

/// Production [`MediaUrlSigner`](noflex_storage::MediaUrlSigner):
/// trickplay tokens live [`MEDIA_TOKEN_TTL`]; image tokens are
/// hour-bucketed so image URLs stay cacheable.
pub struct JwtMediaUrlSigner {
    jwt: Arc<JwtConfig>,
}

impl JwtMediaUrlSigner {
    pub fn new(jwt: Arc<JwtConfig>) -> Self {
        Self { jwt }
    }
}

impl noflex_storage::MediaUrlSigner for JwtMediaUrlSigner {
    fn sign_trickplay_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        edition_id: EditionId,
    ) -> Result<String, String> {
        issue_media_token(
            &self.jwt,
            user,
            session,
            &format!("trickplay:{edition_id}"),
            MEDIA_TOKEN_TTL,
        )
        .map_err(|error| error.to_string())
    }

    fn sign_image_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        target: noflex_storage::ImageTarget,
    ) -> Result<String, String> {
        noflex_auth::issue_bucketed_media_token(
            &self.jwt,
            user,
            session,
            &image_token_target(target),
            time::OffsetDateTime::now_utc(),
        )
        .map_err(|error| error.to_string())
    }

    fn sign_channel_logo_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        channel: ChannelId,
    ) -> Result<String, String> {
        noflex_auth::issue_bucketed_media_token(
            &self.jwt,
            user,
            session,
            &channel_logo_token_target(&channel.to_string()),
            time::OffsetDateTime::now_utc(),
        )
        .map_err(|error| error.to_string())
    }

    fn sign_avatar_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        avatar_of: UserId,
    ) -> Result<String, String> {
        noflex_auth::issue_bucketed_media_token(
            &self.jwt,
            user,
            session,
            &avatar_token_target(&avatar_of.to_string()),
            time::OffsetDateTime::now_utc(),
        )
        .map_err(|error| error.to_string())
    }

    fn sign_artwork_candidate_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        candidate: &str,
    ) -> Result<String, String> {
        noflex_auth::issue_bucketed_media_token(
            &self.jwt,
            user,
            session,
            &artwork_candidate_token_target(candidate),
            time::OffsetDateTime::now_utc(),
        )
        .map_err(|error| error.to_string())
    }

    fn sign_photo_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        work: noflex_core::WorkId,
    ) -> Result<String, String> {
        noflex_auth::issue_bucketed_media_token(
            &self.jwt,
            user,
            session,
            &photo_token_target(&work.to_string()),
            time::OffsetDateTime::now_utc(),
        )
        .map_err(|error| error.to_string())
    }

    fn sign_file_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        media: noflex_core::MediaFileId,
    ) -> Result<String, String> {
        issue_media_token(
            &self.jwt,
            user,
            session,
            &format!("file:{media}"),
            MEDIA_TOKEN_TTL,
        )
        .map_err(|error| error.to_string())
    }

    fn sign_photo_upload_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        upload: noflex_core::MediaFileId,
    ) -> Result<String, String> {
        issue_media_token(
            &self.jwt,
            user,
            session,
            &photo_upload_token_target(&upload.to_string()),
            PHOTO_UPLOAD_TOKEN_TTL,
        )
        .map_err(|error| error.to_string())
    }
}

/// Token target for every file of a photo or video.
pub fn photo_token_target(work: &str) -> String {
    format!("photo:{work}")
}

/// Token target for sending one upload.
pub fn photo_upload_token_target(upload: &str) -> String {
    format!("photo-upload:{upload}")
}

/// How long an upload's URL works: a phone sending a long video in the
/// background, on and off Wi-Fi, can take days.
const PHOTO_UPLOAD_TOKEN_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Token target for an offered artwork candidate's preview.
pub fn artwork_candidate_token_target(candidate: &str) -> String {
    format!("img:candidate:{candidate}")
}

/// Token target for a user's picture.
pub fn avatar_token_target(user: &str) -> String {
    format!("img:avatar:{user}")
}

/// Token target for a Live TV channel's proxied logo.
pub fn channel_logo_token_target(channel: &str) -> String {
    format!("img:channel:{channel}")
}

/// Token target naming every image of `target`.
pub fn image_token_target(target: noflex_storage::ImageTarget) -> String {
    format!("img:{}:{}", target.kind_str(), target.id())
}

/// Append `?token=` to every URI of an m3u8 body: URI lines and the
/// `URI="…"` attribute of tags (the fMP4 init segment's `EXT-X-MAP`).
/// hls.js resolves relative URIs against the playlist URL and drops the
/// query string, so the token on `master.m3u8` never reaches segment
/// requests without this rewrite.
pub fn propagate_token_to_playlist(body: &str, token: &str) -> String {
    let with_token = |uri: &str| {
        let sep = if uri.contains('?') { '&' } else { '?' };
        format!("{uri}{sep}token={token}")
    };
    body.lines()
        .map(|line| {
            let bare = line.strip_suffix('\r').unwrap_or(line);
            if bare.is_empty() {
                line.to_string()
            } else if bare.starts_with('#') {
                match bare.find("URI=\"") {
                    Some(at) => {
                        let start = at + "URI=\"".len();
                        match bare[start..].find('"') {
                            Some(len) => format!(
                                "{}{}{}",
                                &bare[..start],
                                with_token(&bare[start..start + len]),
                                &bare[start + len..]
                            ),
                            None => line.to_string(),
                        }
                    }
                    None => line.to_string(),
                }
            } else {
                with_token(bare)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn open_library_file(
    storage: &Arc<dyn Storage>,
    media: MediaFileId,
    path: &str,
) -> Result<OpenedFile, StatusCode> {
    let work = storage
        .work_for_media_file(media)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let library = storage
        .get_library(work.library_id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    open_from_roots(&library.paths, path)
        .await
        .map_err(|error| {
            tracing::warn!(%error, %media, path, "rejected library file");
            StatusCode::NOT_FOUND
        })
}

/// Direct play: stream the media file itself, with byte-range
/// support so players can seek without a transcode.
pub async fn serve_media_file(
    storage: &Arc<dyn Storage>,
    id: MediaFileId,
    range_header: Option<&str>,
) -> Response {
    let media = match storage.media_file_by_id(id).await {
        Ok(Some(m)) => m,
        Ok(None) => return (StatusCode::NOT_FOUND, "media file not found").into_response(),
        Err(e) => {
            tracing::error!(error = %e, "storage error reading media file");
            return (StatusCode::INTERNAL_SERVER_ERROR, "storage error").into_response();
        }
    };

    let opened = match open_library_file(storage, media.id, &media.path).await {
        Ok(opened) => opened,
        Err(status) => return status.into_response(),
    };

    serve_file(opened, range_header, ServeOpts::default()).await
}

/// Serve subtitle track `index` of a media file as WebVTT. Sidecars are
/// converted in-process; muxed-in text tracks are extracted with ffmpeg
/// once and cached under `cache_dir`, keyed by the file's size and mtime
/// so a replaced file never serves stale cues. Downloaded tracks are read
/// from `downloads`' cache, which counts as a use; without it they're `404`.
/// Bitmap tracks are `404` (they can only be burned in).
pub async fn serve_subtitle(
    storage: &Arc<dyn Storage>,
    ffmpeg: &Path,
    cache_dir: &Path,
    downloads: Option<&SubtitleService>,
    id: MediaFileId,
    index: usize,
) -> Response {
    let media = match storage.media_file_by_id(id).await {
        Ok(Some(m)) => m,
        Ok(None) => return (StatusCode::NOT_FOUND, "media file not found").into_response(),
        Err(e) => {
            tracing::error!(error = %e, "storage error reading media file");
            return (StatusCode::INTERNAL_SERVER_ERROR, "storage error").into_response();
        }
    };
    let tracks = match subtitle_tracks(storage.as_ref(), &media).await {
        Ok(tracks) => tracks,
        Err(e) => {
            tracing::error!(error = %e, "storage error reading downloaded subtitles");
            return (StatusCode::INTERNAL_SERVER_ERROR, "storage error").into_response();
        }
    };

    let Some(track) = tracks.get(index) else {
        return (StatusCode::NOT_FOUND, "subtitle track not found").into_response();
    };
    let vtt = match (track.path.as_deref(), track.stream_index) {
        (None, None) if track.downloaded.is_some() => {
            let (Some(downloaded), Some(downloads)) = (&track.downloaded, downloads) else {
                return (StatusCode::NOT_FOUND, "subtitle track not found").into_response();
            };
            let text = match tokio::fs::read(downloads.path(downloaded)).await {
                Ok(bytes) => subtitles::decode_text(&bytes),
                Err(error) => {
                    tracing::warn!(%error, subtitle = %downloaded.id, "downloaded subtitle unreadable");
                    return (StatusCode::NOT_FOUND, "subtitle track not found").into_response();
                }
            };
            downloads.record_use(downloaded).await;
            match subtitles::to_webvtt(downloaded.format, &text) {
                Some(vtt) => vtt,
                None => {
                    return (StatusCode::NOT_FOUND, "subtitle track not convertible")
                        .into_response();
                }
            }
        }
        (Some(path), _) => {
            let Some(codec) =
                sidecar_codec(&track.codec).filter(|c| subtitles::converts_to_webvtt(*c))
            else {
                return (StatusCode::NOT_FOUND, "subtitle track not convertible").into_response();
            };
            let opened = match open_library_file(storage, media.id, path).await {
                Ok(opened) => opened,
                Err(status) => return status.into_response(),
            };
            let mut bytes = Vec::new();
            if let Err(error) = opened.into_file().read_to_end(&mut bytes).await {
                tracing::error!(%error, path, "read subtitle failed");
                return (StatusCode::INTERNAL_SERVER_ERROR, "read failed").into_response();
            }
            match subtitles::to_webvtt(codec, &subtitles::decode_text(&bytes)) {
                Some(vtt) => vtt,
                None => {
                    return (StatusCode::NOT_FOUND, "subtitle track not convertible")
                        .into_response();
                }
            }
        }
        (None, Some(stream)) => {
            if !sidecar_codec(&track.codec).is_some_and(subtitles::extracts_to_webvtt) {
                return (StatusCode::NOT_FOUND, "subtitle track not convertible").into_response();
            }
            // Validates the media path against the library roots before
            // ffmpeg is pointed at it.
            if let Err(status) = open_library_file(storage, media.id, &media.path).await {
                return status.into_response();
            }
            match extract_embedded_vtt(ffmpeg, cache_dir, &media, stream).await {
                Ok(vtt) => vtt,
                Err(error) => {
                    tracing::warn!(%error, media = %media.id, stream, "subtitle extraction failed");
                    return (
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "subtitle extraction failed",
                    )
                        .into_response();
                }
            }
        }
        (None, None) => {
            return (StatusCode::NOT_FOUND, "subtitle track not found").into_response();
        }
    };
    (
        StatusCode::OK,
        [(axum::http::header::CONTENT_TYPE, "text/vtt; charset=utf-8")],
        vtt,
    )
        .into_response()
}

/// Extraction reads the whole container, so a large remux can take a
/// while; past this the request fails rather than pinning a process.
const SUBTITLE_EXTRACT_TIMEOUT: Duration = Duration::from_secs(180);

async fn extract_embedded_vtt(
    ffmpeg: &Path,
    cache_dir: &Path,
    media: &MediaFile,
    stream: u32,
) -> anyhow::Result<String> {
    let dir = cache_dir.join("subtitles");
    let cached = dir.join(format!(
        "{}-{stream}-{}-{}.vtt",
        media.id,
        media.size_bytes,
        media.mtime.unix_timestamp()
    ));
    if let Ok(vtt) = tokio::fs::read_to_string(&cached).await {
        return Ok(vtt);
    }
    let input = TranscodeInput::File(PathBuf::from(&media.path));
    let output = tokio::time::timeout(
        SUBTITLE_EXTRACT_TIMEOUT,
        tokio::process::Command::new(ffmpeg)
            .args(subtitles::extract_webvtt_argv(&input, stream))
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| anyhow::anyhow!("timed out after {SUBTITLE_EXTRACT_TIMEOUT:?}"))??;
    if !output.status.success() {
        anyhow::bail!(
            "ffmpeg exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let vtt = String::from_utf8_lossy(&output.stdout).into_owned();
    // Write-then-rename so a concurrent reader never sees a partial file;
    // a failed cache write only costs a re-extraction next time.
    if tokio::fs::create_dir_all(&dir).await.is_ok() {
        let partial = cached.with_extension(format!("{}.part", uuid::Uuid::now_v7()));
        if tokio::fs::write(&partial, &vtt).await.is_ok()
            && tokio::fs::rename(&partial, &cached).await.is_err()
        {
            let _ = tokio::fs::remove_file(&partial).await;
        }
    }
    Ok(vtt)
}

/// The scanner records sidecar codecs as `SubtitleCodec::as_str`; `srt`
/// and `vtt` are accepted as the extension spellings.
/// Every subtitle track of `media` as `subtitleTracks` lists them, so the
/// indexes clients send mean the same here.
async fn subtitle_tracks(
    storage: &dyn Storage,
    media: &MediaFile,
) -> noflex_storage::StorageResult<Vec<SubtitleTrack>> {
    let downloaded = storage.downloaded_subtitles_for_media(media.id).await?;
    Ok(media.subtitle_tracks_with(&downloaded))
}

fn sidecar_codec(raw: &str) -> Option<SubtitleCodec> {
    match raw {
        "srt" => Some(SubtitleCodec::SubRip),
        "vtt" | "webvtt" => Some(SubtitleCodec::WebVtt),
        other => other.parse().ok(),
    }
}

/// Direct sessions have no server process to watch: one that hasn't
/// reported progress in this long is treated as gone. The player
/// heartbeats every 15s.
const DIRECT_SESSION_IDLE: time::Duration = time::Duration::minutes(3);

/// A finished VOD transcode keeps its session while the client is
/// still fetching segments from it.
const FINISHED_TRANSCODE_IDLE: time::Duration = time::Duration::minutes(5);

/// An on-demand session runs until stopped; one nobody has fetched from in
/// this long was left paused or abandoned, and goes with its segments.
const ON_DEMAND_IDLE: time::Duration = time::Duration::minutes(30);

/// One registered playback, keyed by session id.
#[derive(Debug, Clone)]
struct ActiveSession {
    user: UserId,
    login: Option<SessionId>,
    work: Option<WorkId>,
    edition: Option<EditionId>,
    media_file: MediaFileId,
    channel: Option<ChannelId>,
    device: Option<String>,
    started_at: OffsetDateTime,
    last_active_at: OffsetDateTime,
    position_ms: Option<i64>,
    /// What the last progress report said, so a pause is told once.
    paused: bool,
    stopped: bool,
    decision: PlaybackDecisionInfo,
    /// Equal to the session id when set.
    job: Option<String>,
    /// For a photo's video, who plays it and which: never listed, never
    /// announced, and asked about again as its job serves.
    photo: Option<(PhotoViewer, WorkId)>,
    /// What the session keeps alive until it ends: a photo's file lent to
    /// its transcode.
    hold: Option<Held>,
}

/// Something a session keeps alive for as long as it lasts.
#[derive(Clone)]
struct Held {
    _kept: Arc<dyn std::any::Any + Send + Sync>,
}

impl Held {
    fn new(kept: impl std::any::Any + Send + Sync) -> Self {
        Self {
            _kept: Arc::new(kept),
        }
    }
}

impl std::fmt::Debug for Held {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Held(..)")
    }
}

/// Playback-session control plane behind the GraphQL session mutations
/// and the admin `activeStreams` query. Owns the direct-vs-HLS
/// decision, the HLS job lifecycle and the registry of active sessions;
/// returned URLs carry a scoped media token so the byte routes stay
/// authenticated for players that can't set headers.
pub struct ServerPlaybackSessions {
    storage: Arc<dyn Storage>,
    transcoder: Arc<FfmpegJobManager>,
    cfg: Arc<TranscoderConfig>,
    /// Codecs to encode to live, preferred first.
    encode_video: Vec<VideoCodec>,
    /// Tone-map HDR on the GPU; see [`noflex_transcoder::hwdetect::gpu_tonemap_works`].
    gpu_tonemap: bool,
    /// What tone-maps HDR10 on VAAPI surfaces; see
    /// [`noflex_transcoder::hwdetect::vaapi_tonemap`].
    vaapi_tonemap: Option<VaapiTonemap>,
    /// Decodes on the GPU what it proved it can.
    decoder: HwDecoder,
    /// Startup-resolved hardware family.
    backend: HwBackend,
    /// Detected VAAPI render node, threaded into the filter graph.
    vaapi_device: Option<PathBuf>,
    jwt: Arc<JwtConfig>,
    events: Option<DomainEventBus>,
    /// Downloaded subtitles, to burn in; none without it.
    subtitles: Option<Arc<SubtitleService>>,
    /// Photos' videos; none play without it.
    photos: Option<Arc<PhotoStreams>>,
    /// Synchronous so a [`TranscodeReservation`] can release in `Drop`; never
    /// held across an `.await`.
    transcode_accounting: Mutex<TranscodeAccounting>,
    /// Never held across an `.await`, so a started job is registered without
    /// a point where a cancelled start could stop in between.
    active: Mutex<HashMap<String, ActiveSession>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackJobTarget {
    Work(WorkId),
    LiveChannel(ChannelId),
    /// A photo's video, as `viewer` may play it.
    Photo {
        work: WorkId,
        viewer: PhotoViewer,
    },
}

#[derive(Debug, Clone, Copy)]
struct PlaybackJobAccess {
    owner: UserId,
    target: PlaybackJobTarget,
}

#[derive(Default)]
struct TranscodeAccounting {
    jobs: HashMap<String, PlaybackJobAccess>,
    /// Starts under way, per user, that may yet become jobs.
    reserved: HashMap<UserId, u32>,
}

impl TranscodeAccounting {
    fn release(&mut self, user: UserId) {
        if let Some(count) = self.reserved.get_mut(&user) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.reserved.remove(&user);
            }
        }
    }
}

/// A slot under a user's concurrent-transcode limit, held while a start
/// is under way. Dropping it gives the slot back, so a start that fails,
/// returns early, panics or is cancelled mid-await never strands one;
/// [`Self::into_job`] hands the slot to the job that started.
#[must_use = "dropping a reservation releases it"]
struct TranscodeReservation<'a> {
    accounting: &'a Mutex<TranscodeAccounting>,
    user: UserId,
}

impl TranscodeReservation<'_> {
    /// Count `job` against the user in place of this reservation, in one
    /// step so no concurrent start sees both or neither.
    fn into_job(self, job: String, target: PlaybackJobTarget) {
        let mut accounting = lock(self.accounting);
        accounting.release(self.user);
        accounting.jobs.insert(
            job,
            PlaybackJobAccess {
                owner: self.user,
                target,
            },
        );
        drop(accounting);
        // Released above; `Drop` would release it twice.
        std::mem::forget(self);
    }
}

impl Drop for TranscodeReservation<'_> {
    fn drop(&mut self) {
        lock(self.accounting).release(self.user);
    }
}

/// A transcoder start running on a task of its own, so a request dropped
/// while it's under way can't leave a job half made. Dropped before
/// [`Self::finish`] returns, it hands the job the start makes, if any, to
/// `abandon`: nothing else knows the job's id to stop it.
#[must_use = "dropping a start abandons the job it makes"]
pub(crate) struct DetachedStart {
    task: Option<tokio::task::JoinHandle<anyhow::Result<JobHandle>>>,
    abandon: Option<Box<dyn FnOnce(JobHandle) + Send>>,
}

impl DetachedStart {
    pub(crate) fn spawn(
        start: impl Future<Output = anyhow::Result<JobHandle>> + Send + 'static,
        abandon: impl FnOnce(JobHandle) + Send + 'static,
    ) -> Self {
        Self {
            task: Some(tokio::spawn(start)),
            abandon: Some(Box::new(abandon)),
        }
    }

    /// Stop the job `transcoder` makes if the start is abandoned.
    pub(crate) fn on(
        transcoder: &Arc<FfmpegJobManager>,
        start: impl FnOnce(
            Arc<FfmpegJobManager>,
        ) -> futures::future::BoxFuture<'static, anyhow::Result<JobHandle>>,
    ) -> Self {
        let stopper = transcoder.clone();
        Self::spawn(start(transcoder.clone()), move |job| {
            tokio::spawn(async move {
                if let Err(error) = stopper.stop_job(&job).await {
                    tracing::warn!(job = %job.id, %error, "stopping an abandoned transcode failed");
                }
            });
        })
    }

    pub(crate) async fn finish(mut self) -> anyhow::Result<JobHandle> {
        let Some(task) = self.task.as_mut() else {
            unreachable!("a start finishes once");
        };
        let joined = task.await;
        self.task = None;
        joined.map_err(|error| anyhow::anyhow!("transcode start stopped: {error}"))?
    }
}

impl Drop for DetachedStart {
    fn drop(&mut self) {
        let (Some(task), Some(abandon)) = (self.task.take(), self.abandon.take()) else {
            return;
        };
        tokio::spawn(async move {
            if let Ok(Ok(job)) = task.await {
                abandon(job);
            }
        });
    }
}

/// Lock a registry `Mutex`. Every critical section is a few map updates, so
/// one that panicked leaves nothing half-done worth refusing to read.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[async_trait::async_trait]
pub trait PlaybackJobAuthorizer: Send + Sync {
    async fn authorize_job(&self, principal: &Principal, job_id: &str) -> Result<(), StatusCode>;
}

impl ServerPlaybackSessions {
    /// A ready version of `media` that `capabilities` can play without any
    /// re-encoding. A version of an older copy of the file doesn't count.
    async fn playable_version(
        &self,
        media: &MediaFile,
        capabilities: &ClientCapabilities,
    ) -> anyhow::Result<Option<OptimizedVersion>> {
        let mut playable = self
            .storage
            .optimized_versions_for_media(media.id)
            .await?
            .into_iter()
            .filter(|version| {
                version.status == OptimizedVersionStatus::Ready
                    && version.source_size == media.size_bytes
                    && version.source_mtime == media.mtime
                    && version
                        .probe
                        .as_ref()
                        .and_then(|probe| ProbeReport::deserialize(probe).ok())
                        .is_some_and(|probe| version_plays(&probe, capabilities))
            })
            .collect::<Vec<_>>();
        // The largest is the highest quality this client can play.
        playable.sort_by_key(|version| std::cmp::Reverse(version.size_bytes));
        Ok(playable.into_iter().next())
    }

    pub fn new(
        storage: Arc<dyn Storage>,
        transcoder: Arc<FfmpegJobManager>,
        cfg: Arc<TranscoderConfig>,
        backend: HwBackend,
        vaapi_device: Option<PathBuf>,
        jwt: Arc<JwtConfig>,
    ) -> Self {
        // Until told what actually works here: H.264 first, the only encoder
        // sure to keep up, then whatever else the ladder offers.
        let mut encode_video = vec![VideoCodec::H264];
        for rung in &cfg.ladder {
            if !encode_video.contains(&rung.video_codec) {
                encode_video.push(rung.video_codec);
            }
        }
        Self {
            storage,
            transcoder,
            cfg,
            backend,
            vaapi_device,
            jwt,
            encode_video,
            gpu_tonemap: false,
            vaapi_tonemap: None,
            decoder: HwDecoder::default(),
            events: None,
            subtitles: None,
            photos: None,
            transcode_accounting: Mutex::new(TranscodeAccounting::default()),
            active: Mutex::new(HashMap::new()),
        }
    }

    /// Codecs to encode to live, preferred first; see
    /// [`crate::hwaccel::live_codec_order`].
    pub fn with_encode_video(mut self, encode_video: Vec<VideoCodec>) -> Self {
        self.encode_video = encode_video;
        self
    }

    /// Tone-map HDR on the GPU where the encoder allows it.
    pub fn with_gpu_tonemap(mut self, gpu_tonemap: bool) -> Self {
        self.gpu_tonemap = gpu_tonemap;
        self
    }

    /// Tone-map HDR10 on VAAPI surfaces with `vaapi_tonemap`, where a VAAPI
    /// encode allows it.
    pub fn with_vaapi_tonemap(mut self, vaapi_tonemap: Option<VaapiTonemap>) -> Self {
        self.vaapi_tonemap = vaapi_tonemap;
        self
    }

    /// Decode sources on the GPU where `decoder` proved it can.
    pub fn with_decoder(mut self, decoder: HwDecoder) -> Self {
        self.decoder = decoder;
        self
    }

    /// Domain-event sink for session start, pause, resume and stop. Optional
    /// so tests and lean embeddings stay silent.
    pub fn with_events(mut self, events: DomainEventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// Where downloaded subtitles are, so they're delivered and burned in as
    /// sidecars are. Without it they're listed but can't be played.
    pub fn with_subtitles(mut self, subtitles: Arc<SubtitleService>) -> Self {
        self.subtitles = Some(subtitles);
        self
    }

    /// What plays photos' videos.
    pub fn with_photos(mut self, photos: Arc<PhotoStreams>) -> Self {
        self.photos = Some(photos);
        self
    }

    fn media_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        target: &str,
    ) -> anyhow::Result<String> {
        issue_media_token(&self.jwt, user, session, target, MEDIA_TOKEN_TTL)
            .map_err(|e| anyhow::anyhow!("mint media token: {e}"))
    }

    fn download_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        target: &str,
    ) -> anyhow::Result<String> {
        issue_media_token(&self.jwt, user, session, target, DOWNLOAD_TOKEN_TTL)
            .map_err(|e| anyhow::anyhow!("mint download token: {e}"))
    }

    /// Resolve edition → work for event payloads. Best-effort: the
    /// session itself already succeeded, so a dangling row downgrades
    /// to a warn and a skipped event.
    async fn resolve_event_work(&self, edition: EditionId) -> Option<(WorkId, String)> {
        let edition = match self.storage.get_edition(edition).await {
            Ok(Some(e)) => e,
            Ok(None) => {
                tracing::warn!("event: edition not found; skipping");
                return None;
            }
            Err(e) => {
                tracing::warn!(error = %e, "event: edition lookup failed; skipping");
                return None;
            }
        };
        match self.storage.get_work(edition.work_id).await {
            Ok(Some(work)) if work.kind == noflex_core::WorkKind::Photo => None,
            Ok(Some(work)) => Some((work.id, work.title)),
            Ok(None) => {
                tracing::warn!("event: work not found; skipping");
                None
            }
            Err(e) => {
                tracing::warn!(error = %e, "event: work lookup failed; skipping");
                None
            }
        }
    }

    async fn emit_started(&self, user: UserId, media: &MediaFile) {
        if let Some(bus) = &self.events
            && let Some((work, title)) = self.resolve_event_work(media.edition_id).await
        {
            bus.emit(DomainEvent::PlaybackStarted {
                user,
                work,
                title,
                media_file: media.id,
            });
        }
    }

    async fn emit_stopped(&self, user: UserId, edition: EditionId, media_file: MediaFileId) {
        if let Some(bus) = &self.events
            && let Some((work, title)) = self.resolve_event_work(edition).await
        {
            bus.emit(DomainEvent::PlaybackStopped {
                user,
                work,
                title,
                media_file,
            });
        }
    }

    /// Hold a slot under `user`'s concurrent-transcode `limit` for a start
    /// about to launch a job. Fails when their running jobs and starts under
    /// way already fill it.
    async fn reserve_transcode(
        &self,
        user: UserId,
        limit: Option<u32>,
    ) -> Result<TranscodeReservation<'_>, PlaybackError> {
        if let Some(limit) = limit {
            // The registry awaits, so its statuses are read outside the lock.
            let owned: Vec<String> = lock(&self.transcode_accounting)
                .jobs
                .iter()
                .filter(|(_, access)| access.owner == user)
                .map(|(id, _)| id.clone())
                .collect();
            let mut running = 0_usize;
            for id in &owned {
                if self
                    .transcoder
                    .registry()
                    .get(id)
                    .await
                    .is_some_and(|job| job.status == JobStatus::Running)
                {
                    running += 1;
                }
            }
            let mut accounting = lock(&self.transcode_accounting);
            // A job counted since was a reservation a moment ago, and runs.
            running += accounting
                .jobs
                .iter()
                .filter(|(id, access)| access.owner == user && !owned.contains(id))
                .count();
            let reserved = accounting.reserved.get(&user).copied().unwrap_or(0);
            if running.saturating_add(reserved as usize) >= limit as usize {
                return Err(PlaybackError::TranscodeLimit);
            }
            *accounting.reserved.entry(user).or_default() += 1;
        } else {
            *lock(&self.transcode_accounting)
                .reserved
                .entry(user)
                .or_default() += 1;
        }
        Ok(TranscodeReservation {
            accounting: &self.transcode_accounting,
            user,
        })
    }

    #[doc(hidden)]
    pub async fn playback_job_target(&self, job_id: &str) -> Option<PlaybackJobTarget> {
        lock(&self.transcode_accounting)
            .jobs
            .get(job_id)
            .map(|access| access.target)
    }

    /// Streams playing now: not stopped, not paused, and heard from within
    /// [`DIRECT_SESSION_IDLE`]. Never waits and never prunes, so it can run on
    /// every host sample; `None` when the sessions are locked this instant.
    pub fn playing_count(&self) -> Option<u32> {
        let active = self.active.try_lock().ok()?;
        let now = OffsetDateTime::now_utc();
        let playing = active
            .values()
            .filter(|s| !s.stopped && !s.paused && now - s.last_active_at < DIRECT_SESSION_IDLE)
            .count();
        Some(u32::try_from(playing).unwrap_or(u32::MAX))
    }

    /// Drop direct sessions that stopped heartbeating and transcodes
    /// whose job died, was stopped, or finished and went quiet.
    async fn prune(&self) {
        let now = OffsetDateTime::now_utc();
        let snapshot: Vec<(String, Option<String>, OffsetDateTime)> = lock(&self.active)
            .iter()
            .map(|(id, s)| (id.clone(), s.job.clone(), s.last_active_at))
            .collect();
        let mut dead = Vec::new();
        for (id, job, last) in snapshot {
            let idle = now - last;
            let alive = match job {
                None => idle < DIRECT_SESSION_IDLE,
                Some(job) => match self
                    .transcoder
                    .registry()
                    .get(&job)
                    .await
                    .map(|j| (j.status, j.on_demand))
                {
                    Some((JobStatus::Running, true)) => {
                        let alive = idle < ON_DEMAND_IDLE;
                        if !alive
                            && let Err(error) = self
                                .transcoder
                                .stop_job(&JobHandle {
                                    id: job,
                                    output_dir: PathBuf::new(),
                                })
                                .await
                        {
                            tracing::warn!(%error, "stopping an idle on-demand session failed");
                        }
                        alive
                    }
                    Some((JobStatus::Running, false)) => true,
                    Some((JobStatus::Completed, _)) => idle < FINISHED_TRANSCODE_IDLE,
                    _ => false,
                },
            };
            if !alive {
                dead.push(id);
            }
        }
        if !dead.is_empty() {
            let mut active = lock(&self.active);
            for id in dead {
                active.remove(&id);
            }
        }
    }

    /// Add a session, then prune. The insert comes first and doesn't wait,
    /// so a start cancelled here still leaves its job reachable for pruning.
    async fn register(&self, id: String, session: ActiveSession) {
        lock(&self.active).insert(id, session);
        self.prune().await;
    }

    /// Scope receiver heartbeats to one session; authenticated senders keep
    /// their target-based reporting. Return whether a live session admitted
    /// the report under the registry lock.
    async fn heartbeat_matching(
        &self,
        user: UserId,
        target: PlayTarget,
        session_id: Option<&str>,
        position_ms: i64,
        state: PlaybackState,
    ) -> bool {
        let now = OffsetDateTime::now_utc();
        let mut matched = false;
        let mut ended = Vec::new();
        let mut turned = Vec::new();
        {
            let mut active = lock(&self.active);
            for (id, session) in active.iter_mut() {
                let matches = session.user == user
                    && session_id.is_none_or(|session_id| session_id == id)
                    && match target {
                        PlayTarget::Work(work) => session.work == Some(work),
                        PlayTarget::Edition(edition) => session.edition == Some(edition),
                    };
                if !matches || session.stopped {
                    continue;
                }
                matched = true;
                session.last_active_at = now;
                session.position_ms = Some(position_ms);
                let paused = match state {
                    PlaybackState::Playing => false,
                    PlaybackState::Paused => true,
                    PlaybackState::Stopped => session.paused,
                };
                if paused != session.paused {
                    session.paused = paused;
                    if let Some(edition) = session.edition {
                        turned.push((edition, session.media_file, paused));
                    }
                }
                if state == PlaybackState::Stopped {
                    session.stopped = true;
                    // A receiver explicitly stops its one session below, also
                    // cancelling a transcode; sender heartbeats retain theirs.
                    if session_id.is_none() && session.job.is_none() {
                        ended.push(id.clone());
                    }
                }
            }
            for id in &ended {
                active.remove(id);
            }
        }
        let Some(bus) = &self.events else {
            return matched;
        };
        let position_ms = u64::try_from(position_ms).unwrap_or(0);
        for (edition, media_file, paused) in turned {
            let Some((work, title)) = self.resolve_event_work(edition).await else {
                continue;
            };
            bus.emit(if paused {
                DomainEvent::PlaybackPaused {
                    user,
                    work,
                    title,
                    media_file,
                    position_ms,
                }
            } else {
                DomainEvent::PlaybackResumed {
                    user,
                    work,
                    title,
                    media_file,
                    position_ms,
                }
            });
        }
        matched
    }

    /// Server-side encode preferences: `encode_video`, then the configured
    /// ladder's audio codecs, with AAC as the universal fallback.
    fn decide_options(&self, burn_subtitle: bool) -> DecideOptions {
        let encode_video = self.encode_video.clone();
        let mut encode_audio: Vec<AudioCodec> = Vec::new();
        for entry in &self.cfg.ladder {
            if !encode_audio.contains(&entry.audio_codec) {
                encode_audio.push(entry.audio_codec);
            }
        }
        if !encode_audio.contains(&AudioCodec::Aac) {
            encode_audio.push(AudioCodec::Aac);
        }
        DecideOptions {
            burn_subtitle,
            encode_video,
            encode_audio,
            audio_stream: None,
        }
    }

    /// Every step `probe` could be transcoded to for this client, best first:
    /// toward what `decision` encodes to, or else what a forced encode would.
    /// Above the file's own bitrate a step isn't one down from the original.
    fn ladder_for(
        &self,
        probe: &ProbeReport,
        decision: &PlaybackDecision,
        capabilities: &ClientCapabilities,
        options: &DecideOptions,
        max_bitrate_bps: Option<u64>,
    ) -> Vec<LadderStep> {
        let encode = |decision: &PlaybackDecision| match &decision.route {
            PlaybackRoute::Transcoding { plan, .. } => match plan.video {
                VideoPlan::Encode {
                    codec,
                    width,
                    height,
                    ..
                } => Some((codec, width, height)),
                _ => None,
            },
            _ => None,
        };
        let (target, original) = match encode(decision) {
            Some(target) => (Some(target), false),
            None => {
                let forced = DecideOptions {
                    burn_subtitle: true,
                    ..options.clone()
                };
                (encode(&decide(probe, capabilities, &forced)), true)
            }
        };
        let Some((codec, width, height)) = target else {
            return Vec::new();
        };
        let mut steps = ladder_steps(&self.cfg.ladder, codec, width, height, max_bitrate_bps);
        if original && let Some(source) = probe.format_bit_rate {
            steps.retain(|step| step.bitrate_bps < source);
        }
        steps
    }

    /// Text tracks among `tracks` (`media`'s, as [`subtitle_tracks`] lists
    /// them) the client can render once converted to a format it declared.
    /// The URL reuses the direct-file token scope, which the subtitle route
    /// checks.
    fn subtitle_deliveries(
        &self,
        user: UserId,
        login: Option<SessionId>,
        media: &MediaFile,
        tracks: &[SubtitleTrack],
        caps: &ClientCapabilities,
    ) -> anyhow::Result<Vec<SubtitleDelivery>> {
        if !caps.subtitle_codecs.contains(&SubtitleCodec::WebVtt) {
            return Ok(Vec::new());
        }
        let deliverable: Vec<(usize, &SubtitleTrack)> = tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| match (&t.path, t.stream_index, &t.downloaded) {
                (Some(_), _, _) => {
                    sidecar_codec(&t.codec).is_some_and(subtitles::converts_to_webvtt)
                }
                (None, Some(_), _) => {
                    sidecar_codec(&t.codec).is_some_and(subtitles::extracts_to_webvtt)
                }
                (None, None, Some(downloaded)) => {
                    self.subtitles.is_some() && subtitles::converts_to_webvtt(downloaded.format)
                }
                (None, None, None) => false,
            })
            .collect();
        if deliverable.is_empty() {
            return Ok(Vec::new());
        }
        let token = self.media_token(user, login, &format!("file:{}", media.id))?;
        Ok(deliverable
            .into_iter()
            .filter_map(|(i, t)| {
                Some(SubtitleDelivery {
                    index: u32::try_from(i).ok()?,
                    language: t.language.clone(),
                    title: t.title.clone(),
                    forced: t.forced,
                    default: t.default,
                    codec: SubtitleCodec::WebVtt,
                    url: format!("/stream/{}/subtitles/{i}?token={token}", media.id),
                })
            })
            .collect())
    }

    /// Start a live-channel transcode. `input` is the channel's stream
    /// URL; anything but http(s) is refused before ffmpeg sees it.
    pub async fn start_live(
        &self,
        user: UserId,
        channel: ChannelId,
        input: &str,
    ) -> Result<PlaybackSession, PlaybackError> {
        let input = TranscodeInput::url(input).map_err(|e| PlaybackError::Internal(e.into()))?;
        let policy = self.policy_for(user).await?;
        let reservation = self
            .reserve_transcode(user, policy.max_concurrent_transcodes)
            .await?;
        // Tuner feeds are re-encoded to the ladder; their probe isn't known up
        // front, and broadcast tops out at 1080p.
        let ladder = pick_ladder(
            &self.cfg.ladder,
            VideoCodec::H264,
            1920 * 1080,
            policy.max_stream_bitrate_bps,
        );
        let (width, height) = fit_pixels(1920, 1080, ladder.max_pixels);
        let plan = TranscodePlan {
            segment_container: HlsSegmentContainer::Ts,
            video: VideoPlan::Encode {
                codec: VideoCodec::H264,
                width,
                height,
                tonemap: false,
                profile: noflex_core::VideoProfile::H264High,
            },
            audio: AudioPlan::Encode {
                codec: AudioCodec::Aac,
                channels: 2,
            },
        };
        let encoder = pick_encoder(self.backend, VideoCodec::H264);
        let encoded = EncodedVideo {
            width: even(width),
            height,
            bitrate_bps: u64::from(scaled_bitrate_kbps(
                &ladder,
                u64::from(width) * u64::from(height),
            )) * 1000,
        };
        let mut request = TranscodeRequest::new(input, "index.m3u8", plan, encoder, ladder);
        request.reasons = TranscodeReasons::LiveSource;
        request.segment = SegmentConfig {
            playlist_type: PlaylistType::Live,
            ..SegmentConfig::default()
        };
        request.vaapi_device = self.vaapi_device.clone();
        request.variant = HlsVariant::for_plan(
            &ProbeReport::default(),
            &plan,
            None,
            Some(encoded),
            "index.m3u8",
        );
        let media_file = MediaFileId::new();
        let handle = self.transcoder.start_job(media_file, request).await?;
        reservation.into_job(handle.id.clone(), PlaybackJobTarget::LiveChannel(channel));
        let token = self.media_token(user, None, &format!("job:{}", handle.id))?;
        let decision = PlaybackDecisionInfo::live(&plan, encoder, Some(encoded));
        let now = OffsetDateTime::now_utc();
        self.register(
            handle.id.clone(),
            ActiveSession {
                user,
                login: None,
                work: None,
                edition: None,
                media_file,
                channel: Some(channel),
                device: None,
                started_at: now,
                last_active_at: now,
                position_ms: None,
                paused: false,
                stopped: false,
                decision: decision.clone(),
                job: Some(handle.id.clone()),
                photo: None,
                hold: None,
            },
        )
        .await;
        Ok(PlaybackSession {
            session_id: ID::from(handle.id.clone()),
            progress_token: None,
            route: PlaybackRouteKind::Transcode,
            url: format!("/stream/job/{}/master.m3u8?token={token}", handle.id),
            file_url: None,
            job_id: Some(ID::from(handle.id)),
            start_position_ms: 0,
            decision,
            subtitles: Vec::new(),
            qualities: Vec::new(),
            adaptive: false,
        })
    }
}

#[async_trait::async_trait]
impl PlaybackJobAuthorizer for ServerPlaybackSessions {
    async fn authorize_job(&self, principal: &Principal, job_id: &str) -> Result<(), StatusCode> {
        if !principal.is_authenticated() {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let access = lock(&self.transcode_accounting)
            .jobs
            .get(job_id)
            .copied()
            .ok_or(StatusCode::NOT_FOUND)?;
        // A photo's stream is its viewer's alone: an administrator has no
        // way into another's library.
        let admin = principal.is_admin && !matches!(access.target, PlaybackJobTarget::Photo { .. });
        if !admin && access.owner != principal.user_id {
            return Err(StatusCode::NOT_FOUND);
        }
        match access.target {
            PlaybackJobTarget::LiveChannel(_) => {}
            PlaybackJobTarget::Photo { work, viewer } => {
                let allowed = match &self.photos {
                    Some(photos) => photos.allowed(viewer, work).await,
                    None => false,
                };
                if !allowed {
                    self.end_photo_job(job_id).await;
                    return Err(StatusCode::NOT_FOUND);
                }
            }
            PlaybackJobTarget::Work(work) => {
                noflex_storage::access::user_can_access_work(
                    self.storage.as_ref(),
                    noflex_storage::RequestUser {
                        user_id: principal.user_id,
                        is_admin: principal.is_admin,
                    },
                    work,
                )
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .then_some(())
                .ok_or(StatusCode::NOT_FOUND)?;
            }
        }
        // Every playlist / segment fetch counts as activity.
        if access.owner == principal.user_id
            && let Some(session) = lock(&self.active).get_mut(job_id)
        {
            session.last_active_at = OffsetDateTime::now_utc();
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl PlaybackSessionService for ServerPlaybackSessions {
    async fn start(
        &self,
        user: UserId,
        login: Option<SessionId>,
        request: PlaybackStart,
    ) -> Result<PlaybackSession, PlaybackError> {
        self.start_session(user, login, request).await
    }

    /// End a session; for transcodes, stop the job. Stopping an
    /// already-terminal job is a no-op success — the registry keeps
    /// its terminal status.
    async fn stop(&self, user: UserId, session_id: &str) -> Result<(), PlaybackError> {
        let direct = {
            let mut active = lock(&self.active);
            match active.get(session_id) {
                Some(session) if session.user != user => {
                    return Err(PlaybackError::SessionNotFound);
                }
                Some(session) if session.job.is_none() => active.remove(session_id),
                _ => None,
            }
        };
        if let Some(session) = direct {
            if let Some(edition) = session.edition {
                self.emit_stopped(user, edition, session.media_file).await;
            }
            return Ok(());
        }
        let owner = lock(&self.transcode_accounting)
            .jobs
            .get(session_id)
            .map(|access| access.owner)
            .ok_or(PlaybackError::SessionNotFound)?;
        if owner != user {
            return Err(PlaybackError::SessionNotFound);
        }
        let Some(job) = self.transcoder.registry().get(session_id).await else {
            return Err(PlaybackError::SessionNotFound);
        };
        let handle = JobHandle {
            id: job.id,
            output_dir: job.output_dir,
        };
        self.transcoder
            .stop_job(&handle)
            .await
            .map_err(|e| e.context("stop transcode job"))?;
        lock(&self.transcode_accounting).jobs.remove(session_id);
        // Only the caller that removes the session emits its stop. A sender
        // and receiver can both be waiting for the same job to finish.
        let stopped = lock(&self.active).remove(session_id);
        if let Some(session) = stopped
            && let Some(edition) = session.edition
        {
            self.emit_stopped(user, edition, session.media_file).await;
        }
        Ok(())
    }

    async fn heartbeat(
        &self,
        user: UserId,
        target: PlayTarget,
        position_ms: i64,
        state: PlaybackState,
    ) {
        self.heartbeat_matching(user, target, None, position_ms, state)
            .await;
    }

    async fn report_granted_progress(
        &self,
        token: &str,
        position_ms: i64,
        state: PlaybackState,
    ) -> Result<PlaybackProgress, PlaybackError> {
        let claims = verify_media_token(&self.jwt, token)
            .ok_or(PlaybackError::GrantRefused("invalid progress token"))?;
        let session_id = claims
            .target
            .strip_prefix("progress:")
            .filter(|id| !id.is_empty())
            .ok_or(PlaybackError::GrantRefused("invalid progress scope"))?;
        let login = claims.session.ok_or(PlaybackError::GrantRefused(
            "progress grant requires a login",
        ))?;
        let (principal, _) = byte_route_principal(
            self.storage.as_ref(),
            &Principal::default(),
            &self.jwt,
            Some(token),
            &claims.target,
        )
        .await
        .map_err(|_| PlaybackError::GrantRefused("progress login unavailable"))?;
        let session = lock(&self.active)
            .get(session_id)
            .filter(|session| {
                session.user == principal.user_id
                    && session.login == Some(login)
                    && (!session.stopped || state == PlaybackState::Stopped)
            })
            .cloned()
            .ok_or(PlaybackError::GrantRefused("playback session not found"))?;
        media_access(self.storage.as_ref(), &principal, session.media_file)
            .await
            .map_err(|_| PlaybackError::GrantRefused("progress media unavailable"))?;
        let work = session.work.ok_or(PlaybackError::GrantRefused(
            "playback has no progress target",
        ))?;
        work_access(self.storage.as_ref(), &principal, work)
            .await
            .map_err(|_| PlaybackError::GrantRefused("progress target unavailable"))?;
        let target = PlayTarget::Work(work);
        let admitted = self
            .heartbeat_matching(
                principal.user_id,
                target,
                Some(session_id),
                position_ms,
                state,
            )
            .await;
        if !admitted {
            return Err(PlaybackError::GrantRefused("playback session not found"));
        }
        if state == PlaybackState::Stopped
            && let Err(error) = self.stop(principal.user_id, session_id).await
        {
            tracing::warn!(%error, "receiver playback cleanup failed");
        }
        Ok(PlaybackProgress {
            user: principal.user_id,
            target,
            device: session.device,
        })
    }

    async fn smart_download(
        &self,
        user: UserId,
        login: Option<SessionId>,
        media: &MediaFile,
        capabilities: &ClientCapabilities,
    ) -> Result<Option<SmartDownloadFile>, PlaybackError> {
        // A book's file is kept as stored: the reader and the audiobook
        // player open it as it is, whatever the device decodes.
        if let Some(work) = self.storage.work_for_media_file(media.id).await?
            && matches!(
                work.kind,
                noflex_core::WorkKind::Book | noflex_core::WorkKind::AudioBook
            )
        {
            let token = self.download_token(user, login, &format!("file:{}", media.id))?;
            return Ok(Some(SmartDownloadFile {
                url: format!("/stream/{}/file?token={token}", media.id),
                size_bytes: media.size_bytes,
                optimized: false,
                subtitles: Vec::new(),
            }));
        }
        let Ok(probe) = ProbeReport::deserialize(&media.probe.0) else {
            return Ok(None);
        };
        let decision = decide(&probe, capabilities, &self.decide_options(false));
        let (url, size_bytes, optimized) = if matches!(decision.route, PlaybackRoute::Direct) {
            let token = self.download_token(user, login, &format!("file:{}", media.id))?;
            (
                format!("/stream/{}/file?token={token}", media.id),
                media.size_bytes,
                false,
            )
        } else {
            let Some(version) = self.playable_version(media, capabilities).await? else {
                return Ok(None);
            };
            let token = self.download_token(user, login, &format!("optimized:{}", version.id))?;
            (
                format!("/optimized/{}/file?token={token}", version.id),
                version.size_bytes.unwrap_or(0),
                true,
            )
        };
        let tracks = subtitle_tracks(self.storage.as_ref(), media).await?;
        Ok(Some(SmartDownloadFile {
            url,
            size_bytes,
            optimized,
            subtitles: self.subtitle_deliveries(user, login, media, &tracks, capabilities)?,
        }))
    }

    async fn start_photo(
        &self,
        viewer: PhotoViewer,
        request: PhotoPlaybackStart,
    ) -> Result<PlaybackSession, PlaybackError> {
        self.start_photo_session(viewer, request).await
    }

    async fn stop_shared_photo(
        &self,
        link: noflex_core::ShareLinkId,
        session_id: &str,
    ) -> Result<(), PlaybackError> {
        let user = lock(&self.active)
            .get(session_id)
            .filter(|s| matches!(s.photo, Some((PhotoViewer::Link(of), _)) if of == link))
            .map(|s| s.user)
            .ok_or(PlaybackError::SessionNotFound)?;
        self.stop(user, session_id).await
    }

    async fn active_streams(&self) -> Result<Vec<ActiveStreamRecord>, PlaybackError> {
        self.prune().await;
        // A photo's video is its viewer's own: administrators see that
        // something plays only in the host's load.
        let sessions: Vec<(String, ActiveSession)> = lock(&self.active)
            .iter()
            .filter(|(_, s)| s.photo.is_none())
            .map(|(id, s)| (id.clone(), s.clone()))
            .collect();
        let mut out = Vec::with_capacity(sessions.len());
        for (id, s) in sessions {
            let transcode = match &s.job {
                Some(job_id) => {
                    self.transcoder
                        .registry()
                        .get(job_id)
                        .await
                        .map(|job| TranscodeProgress {
                            job_id: ID::from(job_id.clone()),
                            status: job.status.as_str().to_string(),
                            encoder: s.decision.encoder.clone().unwrap_or_else(|| "copy".into()),
                            hardware: s.decision.hardware,
                            fps: job.progress.and_then(|p| p.fps),
                            speed: job.progress.and_then(|p| p.speed),
                            out_time_ms: job.progress.map(|p| (p.position_secs * 1000.0) as i64),
                            error: job.error,
                        })
                }
                None => None,
            };
            out.push(ActiveStreamRecord {
                id,
                user_id: s.user,
                work_id: s.work,
                media_file_id: s.media_file,
                channel_id: s.channel,
                device: s.device,
                started_at: s.started_at,
                last_active_at: s.last_active_at,
                position_ms: s.position_ms,
                decision: s.decision,
                transcode,
            });
        }
        out.sort_by_key(|r| r.started_at);
        Ok(out)
    }
}

/// Round down to even: 4:2:0 encoders reject odd dimensions.
fn even(v: u32) -> u32 {
    (v & !1).max(2)
}

/// The rung for a `pixels`-sized encode in `codec`; see [`LadderEntry::pick`].
/// When a bitrate limit rules out every rung, or none are configured, one is
/// made up at the limit so a stream can still start.
fn pick_ladder(
    configured: &[LadderEntry],
    codec: VideoCodec,
    pixels: u64,
    max_bitrate_bps: Option<u64>,
) -> LadderEntry {
    LadderEntry::pick(configured, codec, pixels, max_bitrate_bps)
        .cloned()
        .unwrap_or_else(|| LadderEntry {
            // Between 480p and 4K.
            max_pixels: pixels.clamp(409_920, 8_294_400),
            video_codec: VideoCodec::H264,
            video_profile: noflex_core::VideoProfile::H264High,
            audio_codec: AudioCodec::Aac,
            container: "mpegts".to_string(),
            bitrate_kbps: max_bitrate_bps
                .map(|bps| u32::try_from(bps / 1000).unwrap_or(u32::MAX))
                .unwrap_or(8_000),
        })
}

/// One step of the transcode ladder a file is offered at.
#[derive(Debug, Clone)]
struct LadderStep {
    rung: LadderEntry,
    width: u32,
    height: u32,
    bitrate_bps: u64,
    label: &'static str,
}

/// The 16:9 frames steps are fitted to, largest first.
const FRAMES: [(&str, u32, u32); 6] = [
    ("4K", 3840, 2160),
    ("1440p", 2560, 1440),
    ("1080p", 1920, 1080),
    ("720p", 1280, 720),
    ("480p", 854, 480),
    ("360p", 640, 360),
];

impl LadderStep {
    fn encoded(&self) -> EncodedVideo {
        EncodedVideo {
            width: self.width,
            height: self.height,
            bitrate_bps: self.bitrate_bps,
        }
    }

    fn quality(&self) -> StreamQuality {
        StreamQuality {
            label: self.label.to_string(),
            width: self.width,
            height: self.height,
            bitrate_bps: self.bitrate_bps,
        }
    }
}

/// The 16:9 frames pictures are named after, smallest first: [`FRAMES`]
/// and the PAL and 8K sizes a source can come in.
const FRAME_NAMES: [(&str, u32, u32); 8] = [
    ("360p", 640, 360),
    ("480p", 854, 480),
    ("576p", 1024, 576),
    ("720p", 1280, 720),
    ("1080p", 1920, 1080),
    ("1440p", 2560, 1440),
    ("4K", 3840, 2160),
    ("8K", 7680, 4320),
];

/// The smallest frame `width`×`height` fits, as a picture cropped from it
/// is called: 3840×1600 scope is 4K and 1920×800 is 1080p, not 1440p and
/// 720p by height. A little over is allowed so a 1920×1088 encode is still
/// 1080p. A portrait picture (a phone's video) is named as if turned, so
/// 1080×1920 is 1080p. Mirrored by the clients' `frameLabel`.
fn frame_label(width: u32, height: u32) -> &'static str {
    let (width, height) = (width.max(height), width.min(height));
    FRAME_NAMES
        .iter()
        .find(|(_, w, h)| width * 20 <= w * 21 && height * 20 <= h * 21)
        .map_or("8K", |(label, ..)| label)
}

/// What `codec` at `width`×`height` steps down through on `ladder`: the
/// rung for that size, then each smaller frame on its own rung, rated by
/// area, skipping a step that saves less than a fifth. Rungs over
/// `max_bitrate_bps` are out, as for [`pick_ladder`].
fn ladder_steps(
    ladder: &[LadderEntry],
    codec: VideoCodec,
    width: u32,
    height: u32,
    max_bitrate_bps: Option<u64>,
) -> Vec<LadderStep> {
    let top = pick_ladder(
        ladder,
        codec,
        u64::from(width) * u64::from(height),
        max_bitrate_bps,
    );
    let (width, height) = fit_pixels(width, height, top.max_pixels);
    let mut sizes = vec![(even(width), even(height))];
    for (_, frame_width, frame_height) in FRAMES {
        // A portrait picture steps down through the frames turned.
        let (frame_width, frame_height) = if height > width {
            (frame_height, frame_width)
        } else {
            (frame_width, frame_height)
        };
        let scale = (f64::from(frame_width) / f64::from(width))
            .min(f64::from(frame_height) / f64::from(height));
        if scale >= 1.0 {
            continue;
        }
        let size = (
            even((f64::from(width) * scale).round() as u32),
            even((f64::from(height) * scale).round() as u32),
        );
        if sizes.last().is_some_and(|last| size.1 < last.1) {
            sizes.push(size);
        }
    }
    let mut steps: Vec<LadderStep> = Vec::new();
    for (width, height) in sizes {
        let pixels = u64::from(width) * u64::from(height);
        let rung = pick_ladder(ladder, codec, pixels, max_bitrate_bps);
        let bitrate_bps = u64::from(scaled_bitrate_kbps(&rung, pixels)) * 1000;
        if steps
            .last()
            .is_some_and(|last| bitrate_bps * 5 > last.bitrate_bps * 4)
        {
            continue;
        }
        steps.push(LadderStep {
            rung,
            width,
            height,
            bitrate_bps,
            label: frame_label(width, height),
        });
    }
    steps
}

/// The steps at or under `max_bitrate_bps`. Below the smallest, that step
/// at the limit, so a stream can still start.
fn within(steps: &[LadderStep], max_bitrate_bps: Option<u64>) -> Vec<LadderStep> {
    let Some(max) = max_bitrate_bps else {
        return steps.to_vec();
    };
    let under: Vec<LadderStep> = steps
        .iter()
        .filter(|step| step.bitrate_bps <= max)
        .cloned()
        .collect();
    if !under.is_empty() {
        return under;
    }
    steps
        .last()
        .map(|smallest| {
            let mut step = smallest.clone();
            step.rung.bitrate_kbps = u32::try_from(max / 1000).unwrap_or(u32::MAX).max(1);
            step.rung.max_pixels = u64::from(step.width) * u64::from(step.height);
            step.bitrate_bps = u64::from(step.rung.bitrate_kbps) * 1000;
            step
        })
        .into_iter()
        .collect()
}

/// Map the resolved backend + target codec onto an `Encoder`.
/// VideoToolbox and MediaFoundation have no AV1 encoder, so AV1
/// falls back to software there; codecs outside h264/hevc/av1 have
/// no hardware mapping at all and always encode as software h264.
pub(crate) fn pick_encoder(backend: HwBackend, codec: VideoCodec) -> Encoder {
    match backend {
        HwBackend::Software => software_for(codec),
        HwBackend::Vaapi => match codec {
            VideoCodec::H264 => Encoder::Vaapi264,
            VideoCodec::H265 => Encoder::Vaapi265,
            VideoCodec::Av1 => Encoder::VaapiAv1,
            other => software_for(other),
        },
        HwBackend::VideoToolbox => match codec {
            VideoCodec::H264 => Encoder::VideoToolbox264,
            VideoCodec::H265 => Encoder::VideoToolbox265,
            other => software_for(other),
        },
        HwBackend::Mf => match codec {
            VideoCodec::H264 => Encoder::Mf264,
            VideoCodec::H265 => Encoder::Mf265,
            other => software_for(other),
        },
        HwBackend::Nvenc => match codec {
            VideoCodec::H264 => Encoder::Nvenc264,
            VideoCodec::H265 => Encoder::Nvenc265,
            VideoCodec::Av1 => Encoder::NvencAv1,
            other => software_for(other),
        },
        HwBackend::Qsv => match codec {
            VideoCodec::H264 => Encoder::Qsv264,
            VideoCodec::H265 => Encoder::Qsv265,
            VideoCodec::Av1 => Encoder::QsvAv1,
            other => software_for(other),
        },
        HwBackend::Amf => match codec {
            VideoCodec::H264 => Encoder::Amf264,
            VideoCodec::H265 => Encoder::Amf265,
            VideoCodec::Av1 => Encoder::AmfAv1,
            other => software_for(other),
        },
    }
}

fn software_for(codec: VideoCodec) -> Encoder {
    match codec {
        VideoCodec::H265 => Encoder::Software265,
        VideoCodec::Av1 => Encoder::SoftwareAv1,
        _ => Encoder::Software264,
    }
}

/// Render the master playlist for a running (or finished) transcode
/// job from the variant recorded on its request. A verified media
/// `token` is propagated to the variant URI so the sub-playlist request
/// stays authenticated.
pub async fn master_playlist(
    registry: &TranscodeJobRegistry,
    job_id: &str,
    token: Option<&str>,
) -> Response {
    let Some(job) = registry.get(job_id).await else {
        return (StatusCode::NOT_FOUND, "job not found").into_response();
    };
    let body = noflex_transcoder::hls::render_master(&job.variants);
    let body = match token {
        Some(token) => propagate_token_to_playlist(&body, token),
        None => body,
    };
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "application/vnd.apple.mpegurl",
        )],
        body,
    )
        .into_response()
}

/// ffmpeg writes the media playlist a beat after the session starts.
const PLAYLIST_GRACE: std::time::Duration = std::time::Duration::from_secs(10);
const PLAYLIST_POLL: std::time::Duration = std::time::Duration::from_millis(150);

/// HLS artifacts a job dir may serve: playlists, TS / fMP4 media
/// segments and the fMP4 init segment.
fn is_hls_artifact(filename: &str) -> bool {
    [".m3u8", ".ts", ".m4s", ".mp4"]
        .iter()
        .any(|ext| filename.ends_with(ext))
}

/// Serve one artifact (playlist or segment) out of a job's output dir.
/// A linear job's segments may not exist yet mid-transcode — clients
/// poll, so a missing file is a plain 404, not an error. An on-demand
/// session's are encoded for the request, which waits for them.
pub async fn serve_job_file(
    transcoder: &FfmpegJobManager,
    cache_root: &Path,
    job_id: &str,
    filename: &str,
    token: Option<&str>,
) -> Response {
    // The filename becomes a path under the job dir; refuse
    // anything that could escape it or isn't an HLS artifact.
    if !is_hls_artifact(filename) || filename.contains('/') || filename.contains("..") {
        return (StatusCode::BAD_REQUEST, "invalid filename").into_response();
    }
    if let Some(fetched) = transcoder.fetch_segmented(job_id, filename).await {
        return match fetched {
            Ok(Fetched::Playlist(body)) => playlist_response(match token {
                Some(token) => propagate_token_to_playlist(&body, token),
                None => body,
            }),
            Ok(Fetched::File(path)) => match RootCapability::new(cache_root).await {
                Ok(root) => match root.open(&path).await {
                    Ok(opened) => serve_file(opened, None, ServeOpts::default()).await,
                    Err(error) => {
                        tracing::warn!(%error, path = %path.display(), "on-demand segment unreadable");
                        (StatusCode::NOT_FOUND, "file not found").into_response()
                    }
                },
                Err(error) => {
                    tracing::error!(%error, job_id, "transcode output directory unavailable");
                    (StatusCode::INTERNAL_SERVER_ERROR, "file unavailable").into_response()
                }
            },
            Err(FetchError::NotFound) => (StatusCode::NOT_FOUND, "file not found").into_response(),
            // Players retry a 503 as they would a slow segment.
            Err(FetchError::Unavailable) => {
                (StatusCode::SERVICE_UNAVAILABLE, "segment not ready").into_response()
            }
        };
    }
    let registry = transcoder.registry();
    let Some(job) = registry.get(job_id).await else {
        return (StatusCode::NOT_FOUND, "job not found").into_response();
    };
    let path = job.output_dir.join(filename);
    let root = match RootCapability::new(cache_root).await {
        Ok(root) => root,
        Err(error) => {
            tracing::error!(%error, job_id, "transcode output directory unavailable");
            return (StatusCode::INTERNAL_SERVER_ERROR, "file unavailable").into_response();
        }
    };
    // A playlist request against a live job waits briefly rather than
    // handing every client a 404 to retry.
    let deadline = tokio::time::Instant::now() + PLAYLIST_GRACE;
    let opened = loop {
        match root.open(&path).await {
            Ok(opened) => break opened,
            Err(error) => {
                let waiting = filename.ends_with(".m3u8")
                    && tokio::time::Instant::now() < deadline
                    && registry.get(job_id).await.is_some();
                if !waiting {
                    tracing::debug!(%error, path = %path.display(), "rejected transcode artifact");
                    return (StatusCode::NOT_FOUND, "file not found").into_response();
                }
                tokio::time::sleep(PLAYLIST_POLL).await;
            }
        }
    };
    // Playlists are tiny text: when a media token authenticated this
    // request, rewrite segment URIs to carry it (see
    // `propagate_token_to_playlist`) instead of streaming the file.
    if filename.ends_with(".m3u8")
        && let Some(token) = token
    {
        let mut body = String::new();
        let mut file = opened.into_file();
        if let Err(error) = file.read_to_string(&mut body).await {
            tracing::error!(%error, path = %path.display(), "read playlist failed");
            return (StatusCode::INTERNAL_SERVER_ERROR, "read failed").into_response();
        }
        return playlist_response(propagate_token_to_playlist(&body, token));
    }
    serve_file(opened, None, ServeOpts::default()).await
}

fn playlist_response(body: String) -> Response {
    (
        StatusCode::OK,
        [(
            axum::http::header::CONTENT_TYPE,
            "application/vnd.apple.mpegurl",
        )],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_start_its_request_dropped_finishes_and_hands_over_its_job() {
        let (ready, wait) = tokio::sync::oneshot::channel::<()>();
        let (abandoned, gone) = tokio::sync::oneshot::channel::<String>();
        let start = DetachedStart::spawn(
            async move {
                wait.await.ok();
                Ok(JobHandle {
                    id: "job".to_string(),
                    output_dir: PathBuf::new(),
                })
            },
            move |job| {
                abandoned.send(job.id).ok();
            },
        );
        // The request is dropped while the start waits.
        let finishing = start.finish();
        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(20), finishing)
                .await
                .is_err()
        );
        ready.send(()).unwrap();
        assert_eq!(gone.await.unwrap(), "job");
    }

    #[tokio::test]
    async fn a_start_that_finishes_abandons_nothing() {
        let (abandoned, mut gone) = tokio::sync::oneshot::channel::<String>();
        let start = DetachedStart::spawn(
            async {
                Ok(JobHandle {
                    id: "job".to_string(),
                    output_dir: PathBuf::new(),
                })
            },
            move |job| {
                abandoned.send(job.id).ok();
            },
        );
        assert_eq!(start.finish().await.unwrap().id, "job");
        tokio::task::yield_now().await;
        assert!(gone.try_recv().is_err());
    }

    #[test]
    fn pictures_are_named_after_the_frame_they_were_cropped_from() {
        for (width, height, label) in [
            (3840, 1600, "4K"),
            (3840, 2076, "4K"),
            (1920, 800, "1080p"),
            (1920, 1088, "1080p"),
            (1440, 1080, "1080p"),
            (1280, 536, "720p"),
            (720, 576, "576p"),
            (720, 480, "480p"),
            (7680, 3200, "8K"),
            (1080, 1920, "1080p"),
            (720, 1280, "720p"),
        ] {
            assert_eq!(frame_label(width, height), label, "{width}x{height}");
        }
    }

    /// A phone's portrait video steps down through the frames turned, and
    /// is named by its short side.
    #[test]
    fn a_portrait_picture_steps_down_turned() {
        let ladder = crate::config::default_ladder();
        let steps = ladder_steps(&ladder, VideoCodec::H264, 1080, 1920, None);
        let sizes: Vec<(u32, u32, &str)> = steps
            .iter()
            .map(|step| (step.width, step.height, step.label))
            .collect();
        assert_eq!(sizes.first(), Some(&(1080, 1920, "1080p")), "{sizes:?}");
        assert!(
            sizes.iter().skip(1).all(|(w, h, _)| h > w && *w < 1080),
            "{sizes:?}"
        );
        assert!(sizes.contains(&(720, 1280, "720p")), "{sizes:?}");
    }

    #[test]
    fn token_reaches_init_segment_and_segments() {
        let body = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4.0,\nsegment_00000.m4s\n";
        let out = propagate_token_to_playlist(body, "t");
        assert_eq!(
            out,
            "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4?token=t\"\n#EXTINF:4.0,\nsegment_00000.m4s?token=t"
        );
    }

    #[test]
    fn hls_artifacts_cover_fmp4() {
        for ok in [
            "index.m3u8",
            "segment_00001.ts",
            "segment_00001.m4s",
            "init.mp4",
        ] {
            assert!(is_hls_artifact(ok), "{ok}");
        }
        assert!(!is_hls_artifact("movie.mkv"));
    }

    #[test]
    fn sidecar_codec_accepts_scanner_and_extension_spellings() {
        assert_eq!(sidecar_codec("sub_rip"), Some(SubtitleCodec::SubRip));
        assert_eq!(sidecar_codec("srt"), Some(SubtitleCodec::SubRip));
        assert_eq!(sidecar_codec("web_vtt"), Some(SubtitleCodec::WebVtt));
        assert_eq!(sidecar_codec("ass"), Some(SubtitleCodec::Ass));
        assert_eq!(sidecar_codec("pgs"), None);
    }

    #[test]
    fn even_dimensions() {
        assert_eq!(even(1281), 1280);
        assert_eq!(even(0), 2);
    }
}
