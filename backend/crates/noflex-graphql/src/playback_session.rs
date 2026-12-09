// SPDX-License-Identifier: AGPL-3.0-only
//
// Playback-session control plane. The GraphQL mutations in
// `playback.rs` are a thin shell over [`PlaybackSessionService`], the
// seam the server's stream runtime plugs into: the service owns probe
// reads, the direct-vs-transcode decision, HLS job lifecycle and the
// active-stream registry; the schema only shapes what it hands back.

use async_graphql::{ID, SimpleObject};
use noflex_core::{
    AudioCodec, MediaFileId, PlayTarget, SessionId, ShareLinkId, SubtitleCodec, UserId, WorkId,
};
use noflex_storage::domain::{User, Work};
pub use noflex_transcoder::PlaybackRouteKind;
use noflex_transcoder::{
    AudioContainer, AudioPlaybackOptions, AudioRoute, ClientCapabilities, PlaybackDecisionInfo,
    PlaybackReason,
};
use time::OffsetDateTime;

pub use crate::playback::PlaybackState;

/// A text subtitle track the client renders itself, converted
/// server-side to a format it declared in `subtitleCodecs`.
#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct SubtitleDelivery {
    /// Index into the media file's `subtitleTracks`; the same index
    /// `burnSubtitle` takes.
    pub index: u32,
    pub language: Option<String>,
    pub title: Option<String>,
    pub forced: bool,
    pub default: bool,
    /// Format the `url` serves.
    pub codec: SubtitleCodec,
    /// Token-bearing, so `<track src>` works without headers. A player
    /// that can't shift cues itself adds `&offsetMs=` with `offsetMs`.
    pub url: String,
    /// How far the caller shifts this track, later when positive, as
    /// `setSubtitleOffset` keeps it.
    pub offset_ms: i64,
}

/// What `startPlaybackSession` hands the client.
#[derive(SimpleObject, Debug, Clone)]
pub struct PlaybackSession {
    /// Handle for `stopPlaybackSession`; equals `jobId` on the
    /// transcode route.
    pub session_id: ID,
    /// Expiring grant to report only this playback's progress without a login
    /// credential. Absent for sessionless callers.
    pub progress_token: Option<String>,
    pub route: PlaybackRouteKind,
    /// Where to point the player.
    pub url: String,
    /// The whole file behind `url`, on the optimized route only, for a player
    /// that seeks in a file itself rather than through HLS.
    pub file_url: Option<String>,
    /// The HLS job, on the transcode route only.
    pub job_id: Option<ID>,
    /// Source position of the stream's time zero: the transcode's start
    /// offset, `0` for direct play. Player time + this = media time.
    pub start_position_ms: i64,
    pub decision: PlaybackDecisionInfo,
    /// Empty when the client declared no subtitle format the server
    /// can convert to, or a subtitle is burned in.
    pub subtitles: Vec<SubtitleDelivery>,
    /// What this file can be transcoded to for this client, best first: the
    /// steps a quality menu offers. Pinning one is asking again with its
    /// `bitrateBps` as `capabilities.maxBitrateBps`. Empty for a file with no
    /// video.
    pub qualities: Vec<StreamQuality>,
    /// Whether `url` is a ladder of every quality up to the one chosen, which
    /// the player's own adaptive bitrate moves along.
    pub adaptive: bool,
    /// What `url` delivers, when the start asked for `audio` and the file
    /// has no video: one progressive file, never HLS.
    pub audio: Option<AudioDelivery>,
}

/// The one file an audio session plays, and where its real audio is among
/// the samples it decodes to, so a player can trim each track and play them
/// back to back without a gap. Sample counts are at `sampleRate`.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct AudioDelivery {
    /// Where the file is: ranged once it's whole. While a remux or encode is
    /// still being written, a request for all of it from the start streams
    /// it as it grows, and any other range waits until it's whole.
    pub url: String,
    pub route: AudioRoute,
    /// Why the file isn't played as stored; empty for `DIRECT`.
    pub transcode_reasons: Vec<PlaybackReason>,
    pub container: AudioContainer,
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u8,
    /// Bits a sample; absent for lossy audio.
    pub bit_depth: Option<u8>,
    pub lossless: bool,
    /// An encode's target, or the file's own where it says; absent otherwise.
    pub bitrate_bps: Option<u64>,
    /// Samples decoded before the first real one: Opus pre-skip, AAC priming,
    /// an MP3's encoder delay and its decoder's 529, counted from the first
    /// packet. An MP4's edit list and an Opus header say the same, so a
    /// decoder honouring those has already dropped them.
    pub encoder_delay_samples: u32,
    /// Samples decoded after the last real one; absent where nothing says.
    pub padding_samples: Option<u32>,
    /// The real audio's length; absent where nothing says.
    pub duration_samples: Option<u64>,
    /// The stream as stored, for a player to show what became of it.
    pub source: AudioSource,
}

/// An audio stream as stored.
#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct AudioSource {
    /// ffprobe's codec name (`flac`, `alac`, `pcm_s24le`, `opus`, …).
    pub codec: String,
    pub sample_rate: Option<u32>,
    pub channels: u8,
    /// Bits a sample of lossless audio.
    pub bit_depth: Option<u8>,
    pub bitrate_bps: Option<u64>,
}

/// One step of the transcode ladder a session offers.
#[derive(SimpleObject, Debug, Clone, PartialEq, Eq)]
pub struct StreamQuality {
    /// `8K`, `4K`, `1440p`, `1080p`, `720p`, `576p`, `480p` or `360p`: the
    /// 16:9 frame it fits, so 3840×1600 scope is `4K`.
    pub label: String,
    pub width: u32,
    pub height: u32,
    /// Video and audio together.
    pub bitrate_bps: u64,
}

/// Live state of a transcode job.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct TranscodeProgress {
    pub job_id: ID,
    /// `running`, `completed`, `failed` or `cancelled`.
    pub status: String,
    /// ffmpeg video encoder, or `copy`.
    pub encoder: String,
    pub hardware: bool,
    pub fps: Option<f64>,
    /// Realtime multiple; below 1.0 the client will stall.
    pub speed: Option<f64>,
    /// Output timestamp reached, in milliseconds.
    pub out_time_ms: Option<i64>,
    pub error: Option<String>,
}

/// One active playback as the stream runtime tracks it. Identities are
/// resolved to `User` / `Work` at the GraphQL layer.
#[derive(Debug, Clone)]
pub struct ActiveStreamRecord {
    pub id: String,
    pub user_id: UserId,
    pub work_id: Option<WorkId>,
    pub media_file_id: MediaFileId,
    pub device: Option<String>,
    pub started_at: OffsetDateTime,
    pub last_active_at: OffsetDateTime,
    pub position_ms: Option<i64>,
    pub decision: PlaybackDecisionInfo,
    /// `None` for direct play.
    pub transcode: Option<TranscodeProgress>,
}

/// An active playback, for the admin dashboard.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct ActiveStream {
    /// Job id for transcodes; a generated id for direct sessions.
    pub id: ID,
    pub user: User,
    pub work: Option<Work>,
    pub media_file_id: ID,
    /// Client/device name from the caller's auth session, if known.
    pub device: Option<String>,
    pub started_at: OffsetDateTime,
    /// Bumped by progress reports and segment fetches.
    pub last_active_at: OffsetDateTime,
    pub position_ms: Option<i64>,
    pub decision: PlaybackDecisionInfo,
    /// `None` for direct play.
    pub transcode: Option<TranscodeProgress>,
}

/// Identity and reporting context resolved from a playback progress grant.
#[derive(Debug, Clone)]
pub struct PlaybackProgress {
    pub user: UserId,
    pub target: PlayTarget,
    pub device: Option<String>,
}

/// See [`PlaybackSessionService::smart_download`].
#[derive(Debug, Clone)]
pub struct SmartDownloadFile {
    pub url: String,
    pub size_bytes: u64,
    pub optimized: bool,
    pub subtitles: Vec<SubtitleDelivery>,
}

/// What a client asks [`PlaybackSessionService::start`] for.
#[derive(Debug, Clone)]
pub struct PlaybackStart {
    pub media_file_id: MediaFileId,
    pub capabilities: ClientCapabilities,
    /// Index into the media file's subtitle tracks to burn in; forces a
    /// video re-encode. It's shifted as the caller keeps that track.
    pub burn_subtitle: Option<u32>,
    /// Client/device label for the active-streams view.
    pub device: Option<String>,
    /// Start a transcode at this source position (direct play ignores
    /// it; the client seeks).
    pub start_position_ms: Option<i64>,
    /// Index into the media file's audio streams to play instead of its
    /// default.
    pub audio_stream: Option<u32>,
    /// Transcode to the whole ladder up to the chosen quality rather than to
    /// that quality alone. The original still plays when the client can play it.
    pub adaptive: bool,
    /// Filter the audio for dialogue boost, which transcodes it to stereo.
    pub dialogue_boost: bool,
    /// For a file with no video, deliver one progressive file by this
    /// policy rather than HLS; ignored for a file with video.
    pub audio: Option<AudioPlaybackOptions>,
}

impl PlaybackStart {
    /// A plain request: no burn-in, device label, or start offset.
    pub fn new(media_file_id: MediaFileId, capabilities: ClientCapabilities) -> Self {
        Self {
            media_file_id,
            capabilities,
            burn_subtitle: None,
            device: None,
            start_position_ms: None,
            audio_stream: None,
            adaptive: false,
            dialogue_boost: false,
            audio: None,
        }
    }
}

/// Why a [`PlaybackSessionService`] call failed. Each message is for the
/// client, but [`Self::Internal`]'s cause is only logged.
#[derive(Debug, thiserror::Error)]
pub enum PlaybackError {
    /// The media file doesn't exist, or the caller can't see its title.
    #[error("media file not found")]
    MediaNotFound,
    /// `burnSubtitle` names no track the file has.
    #[error("subtitle track not found")]
    SubtitleNotFound,
    /// `audioStream` names no audio stream the file has.
    #[error("audio track not found")]
    AudioNotFound,
    /// The user's running and starting transcodes already fill their
    /// `maxConcurrentTranscodes`.
    #[error("concurrent transcode limit reached")]
    TranscodeLimit,
    /// The client declared no audio format the file plays as or the server
    /// can write.
    #[error("no audio format the client plays can be delivered")]
    NoAudioFormat,
    /// Progressive audio delivery and HLS audio filtering are mutually exclusive.
    #[error("dialogue boost requires HLS playback; omit the audio delivery options")]
    ProgressiveDialogueBoost,
    /// The caller has no session with that id.
    #[error("session not found")]
    SessionNotFound,
    /// A photo's video is in the Locked Folder, which the caller's session
    /// doesn't hold open.
    #[error("the Locked Folder is locked")]
    Locked,
    /// A progress grant that doesn't verify or no longer matches a live
    /// playback, and why.
    #[error("invalid playback progress grant: {0}")]
    GrantRefused(&'static str),
    /// Storage, ffprobe, ffmpeg or anything else on the server's side.
    #[error("playback failed")]
    Internal(#[source] anyhow::Error),
}

impl From<anyhow::Error> for PlaybackError {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

impl From<noflex_storage::error::StorageError> for PlaybackError {
    fn from(error: noflex_storage::error::StorageError) -> Self {
        Self::Internal(error.into())
    }
}

impl crate::error::ClientError for PlaybackError {
    fn into_client_error(self) -> async_graphql::Error {
        match self {
            Self::Internal(error) => crate::error::internal(format_args!("playback: {error:#}")),
            Self::Locked => {
                use async_graphql::ErrorExtensions as _;
                async_graphql::Error::new(Self::Locked.to_string())
                    .extend_with(|_, ext| ext.set("code", "LOCKED_FOLDER_LOCKED"))
            }
            error => async_graphql::Error::new(error.to_string()),
        }
    }
}

/// Who plays a photo's video, which decides what they may play and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoViewer {
    /// A signed-in user, by the photo access rules: its owner, an album
    /// member or a partner. A locked video plays only from a `login` that
    /// holds its Locked Folder open.
    User {
        user: UserId,
        login: Option<SessionId>,
    },
    /// Whoever holds the public link, for what that link shows now.
    Link(ShareLinkId),
}

/// What [`PlaybackSessionService::start_photo`] is asked to play.
#[derive(Debug, Clone)]
pub struct PhotoPlaybackStart {
    pub work: WorkId,
    /// A motion photo's or Live Photo's clip rather than the video itself.
    pub motion: bool,
    pub capabilities: ClientCapabilities,
    /// As [`PlaybackStart::start_position_ms`].
    pub start_position_ms: Option<i64>,
    /// As [`PlaybackStart::adaptive`].
    pub adaptive: bool,
}

/// Server-side session lifecycle, implemented by the stream runtime in
/// `noflex-server` and wired into [`crate::SchemaContext`]. Behind a
/// trait so the schema crate never touches ffmpeg or the job registry
/// directly — and so tests can stub the whole plane.
#[async_trait::async_trait]
pub trait PlaybackSessionService: Send + Sync {
    /// Decide direct vs. transcode for `request` against the client's
    /// capabilities, start whatever the route needs (nothing for direct,
    /// an HLS job for transcode) and register the session for `user`.
    /// `login` is the caller's session, which the returned URLs' media
    /// tokens are bound to. Fails for unknown or inaccessible media, a
    /// bad subtitle index, or an exhausted transcode quota.
    async fn start(
        &self,
        user: UserId,
        login: Option<SessionId>,
        request: PlaybackStart,
    ) -> Result<PlaybackSession, PlaybackError>;

    /// End a session by the `session_id` `start` returned, stopping its
    /// job if any. Fails when the session isn't `user`'s; stopping an
    /// already-finished transcode succeeds.
    async fn stop(&self, user: UserId, session_id: &str) -> Result<(), PlaybackError>;

    /// A progress report from `user` for `target`: keeps their matching
    /// sessions alive, tells scrobblers when one turns between playing and
    /// paused, and `Stopped` ends their direct sessions. Never fails the
    /// report.
    async fn heartbeat(
        &self,
        user: UserId,
        target: PlayTarget,
        position_ms: i64,
        state: PlaybackState,
    ) {
        let _ = (user, target, position_ms, state);
    }

    /// Validate a narrow progress grant against its live login, playback and
    /// current media access, then heartbeat only that playback. `Stopped`
    /// cleans up that session's job, if any. Never accepts a general credential.
    async fn report_granted_progress(
        &self,
        token: &str,
        position_ms: i64,
        state: PlaybackState,
    ) -> Result<PlaybackProgress, PlaybackError> {
        let _ = (token, position_ms, state);
        Err(PlaybackError::GrantRefused("grants unavailable"))
    }

    /// Every session still active, idle ones pruned first.
    async fn active_streams(&self) -> Result<Vec<ActiveStreamRecord>, PlaybackError>;

    /// What a device with `capabilities` should download for `media`: the file
    /// itself when it plays directly or belongs to a book, otherwise a ready
    /// optimized version it can play. `None` when neither exists yet. The URL's media token is bound to
    /// `login`, as for playback.
    async fn smart_download(
        &self,
        user: UserId,
        login: Option<SessionId>,
        media: &noflex_storage::domain::MediaFile,
        capabilities: &ClientCapabilities,
    ) -> Result<Option<SmartDownloadFile>, PlaybackError> {
        let _ = (user, login, media, capabilities);
        Ok(None)
    }

    /// Start a session for a photo's video, or its clip, as `viewer` may
    /// see it, deciding direct play, remux or transcode as for a title.
    /// Fails as [`start`](Self::start) does, with
    /// [`PlaybackError::Locked`] for a locked video without an unlock.
    async fn start_photo(
        &self,
        viewer: PhotoViewer,
        request: PhotoPlaybackStart,
    ) -> Result<PlaybackSession, PlaybackError> {
        let _ = (viewer, request);
        Err(PlaybackError::MediaNotFound)
    }

    /// End a session [`start_photo`](Self::start_photo) started for
    /// `link`'s viewers.
    async fn stop_shared_photo(
        &self,
        link: ShareLinkId,
        session_id: &str,
    ) -> Result<(), PlaybackError> {
        let _ = (link, session_id);
        Err(PlaybackError::SessionNotFound)
    }
}
