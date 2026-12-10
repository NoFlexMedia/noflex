// SPDX-License-Identifier: AGPL-3.0-only
//
// Storage-shape domain types. Flat, owned, serde-friendly. Backends translate
// between these and their on-disk representation; the service layer translates
// between these and the GraphQL / Jellyfin-shim wire types.

use async_graphql::{Enum, SimpleObject, connection::Connection};
pub use noflex_core::events::PluginEventId;
use noflex_core::{
    ApiKeyId, CollectionId, DeviceCodeId, DeviceId, DownloadedSubtitleId, EditionId, ExportJobId,
    ExternalId, ExternalIdView, IdScope, IdSubject, ImageKind, InviteId, LibraryId, LinkedServerId,
    MediaFileId, MetadataStatus, OptimizedVersionId, PlaySessionId, PlayTargetKind, PlaylistId,
    SessionId, SubtitleCodec, TagId, TagTarget, UserId, VideoCodec, WatchRoomId, WorkField, WorkId,
    WorkKind,
    events::{DomainEvent, EventChange},
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::work_cards::{
    WorkAncestorKey, WorkCardLoader, WorkImageAccessKey, WorkImagesKey, WorkRuntimeKey,
    WorkUserDataKey,
};

/// A logical work — the abstract thing a user thinks of as "the movie" or
/// "the episode," regardless of how many files it's stored as.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct Work {
    pub id: WorkId,
    pub kind: WorkKind,
    pub parent_id: Option<WorkId>,
    pub library_id: LibraryId,
    pub title: String,
    pub sort_title: String,
    pub year: Option<i32>,
    pub release_date: Option<String>,
    pub overview: Option<String>,
    #[serde(default)]
    pub tagline: Option<String>,
    #[serde(default)]
    pub original_title: Option<String>,
    /// Out of 10: the work's rating from the first of the server's rating
    /// sources it has one from, or an administrator's own while
    /// `COMMUNITY_RATING` is locked. Each source's is in `ratings`.
    #[serde(default)]
    pub community_rating: Option<f32>,
    /// What providers and the work's own files identify it by, in any
    /// namespace. Clients read them through the `externalIds` resolver.
    #[graphql(skip)]
    pub external_ids: Vec<ExternalId>,
    pub index_number: Option<i32>,
    /// Inclusive last index in a range. `None` for a normal single-indexed
    /// Work (e.g. one Episode = one number). `Some(end)` when this Work
    /// represents a range — multi-episode files like `s01e01-e02` land here
    /// with `index_number = 1, index_end = Some(2)`.
    pub index_end: Option<i32>,
    pub parent_index: Option<i32>,
    /// Confidence on the canonical fields (`title`, `year`, `overview`).
    /// Scanner-created rows are always [`MetadataStatus::Unconfirmed`];
    /// providers and user edits escalate.
    pub metadata_status: MetadataStatus,
    /// Fields the user has locked; provider refreshes must not
    /// overwrite them. Invariant: sorted + deduped (enforced by
    /// writers, not the type).
    #[serde(default)]
    pub locked_fields: Vec<WorkField>,
    /// The plugin whose fetch last supplied this work's fields. `None`
    /// until a provider matches it. Clients read [`Work::attributions`].
    #[serde(default)]
    #[graphql(skip)]
    pub metadata_provider: Option<String>,
    /// The scanner's own key for what it found this work as (a folder, a
    /// file's tags), which a rescan finds it by. Never a provider's id, and
    /// never shown.
    #[serde(default)]
    #[graphql(skip)]
    pub scan_key: Option<String>,
    pub added_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// An edition is a specific cut of a work. Most works have one ("Default");
/// collector-grade libraries have multiple ("Theatrical", "Director's Cut",
/// "Extended"). Encodes of one cut, like 4K HDR and 1080p SDR, are that edition's
/// [`MediaFile`]s, and what's true of a picture or a track is recorded on them.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct Edition {
    pub id: EditionId,
    pub work_id: WorkId,
    pub name: String,
    pub runtime_ms: Option<i64>,
    pub chapters: Vec<Chapter>,
    /// Where `chapters` came from, which decides what may replace them.
    #[serde(default)]
    pub chapters_source: ChaptersSource,
}

/// Where an edition's chapters came from. A provider's replace only the
/// files' and an earlier provider's; an administrator's are replaced only
/// by an administrator.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ChaptersSource {
    /// Read from the media files by the scanner, or none at all.
    #[default]
    File,
    /// A metadata provider's, timed against this edition's runtime.
    Provider,
    /// Set by an administrator.
    Manual,
}

/// What a book's or an audiobook recording's edition says of itself: the
/// printing or recording that the files hold. Absent for every other
/// edition.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct EditionBook {
    pub subtitle: Option<String>,
    /// The edition's own name, like "Anniversary Edition".
    pub edition_title: Option<String>,
    pub publisher: Option<String>,
    pub imprint: Option<String>,
    /// ISO 639-1.
    pub language: Option<String>,
    /// When this edition or recording came out: `YYYY`, `YYYY-MM` or
    /// `YYYY-MM-DD`. The book's first publication is the work's
    /// `releaseDate`.
    pub release_date: Option<String>,
    pub page_count: Option<u32>,
    /// Null when nobody says.
    pub abridged: Option<bool>,
    /// A full-cast production rather than a reading.
    pub dramatized: bool,
    /// ISBN-13, digits only.
    pub isbn: Option<String>,
    /// Upper-case.
    pub asin: Option<String>,
    /// The files' format, lower-case: an ebook's best (`epub`, `azw3`,
    /// `mobi`, `pdf`, `cbz`, `cbr`), or an audiobook's container (`m4b`,
    /// `mp3`, ...).
    pub format: Option<String>,
}

impl EditionBook {
    /// `self` with each field `over` has taken from it.
    #[must_use]
    pub fn overlaid(mut self, over: &EditionBook) -> Self {
        fn take<T: Clone>(into: &mut Option<T>, from: &Option<T>) {
            if from.is_some() {
                into.clone_from(from);
            }
        }
        take(&mut self.subtitle, &over.subtitle);
        take(&mut self.edition_title, &over.edition_title);
        take(&mut self.publisher, &over.publisher);
        take(&mut self.imprint, &over.imprint);
        take(&mut self.language, &over.language);
        take(&mut self.release_date, &over.release_date);
        take(&mut self.page_count, &over.page_count);
        take(&mut self.abridged, &over.abridged);
        take(&mut self.isbn, &over.isbn);
        take(&mut self.asin, &over.asin);
        take(&mut self.format, &over.format);
        self.dramatized |= over.dramatized;
        self
    }
}

impl Edition {
    /// The segments this edition shows: for each kind, the one from the
    /// most trusted source among what's stored for it and what its chapter
    /// titles name.
    ///
    /// # Errors
    /// Whatever reading the stored segments fails with.
    pub async fn segments_shown<S: crate::Storage + ?Sized>(
        &self,
        storage: &S,
    ) -> crate::error::StorageResult<Vec<noflex_core::Segment>> {
        let stored = storage.edition_segments(self.id).await?;
        let named = noflex_segments::chapters::from_chapters(
            self.chapters
                .iter()
                .map(|c| (c.position_ms, c.title.as_deref())),
            self.runtime_ms,
        );
        Ok(noflex_segments::shown(stored.into_iter().chain(named)))
    }
}

#[async_graphql::ComplexObject]
impl Edition {
    /// The printing or recording a book's or an audiobook's edition holds;
    /// null for any other edition, and for one nothing is known of.
    async fn book(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<EditionBook>> {
        let storage = ctx
            .data::<std::sync::Arc<dyn crate::Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        storage.edition_book(self.id).await.map_err(|e| {
            tracing::error!(edition = %self.id, error = %e, "edition book lookup failed");
            async_graphql::Error::new("storage error")
        })
    }

    /// The recap, intro, credits and preview, where found, in order. Clients
    /// offer to skip each.
    async fn segments(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<noflex_core::Segment>> {
        let storage = ctx
            .data::<std::sync::Arc<dyn crate::Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        self.segments_shown(storage.as_ref())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// When marker providers were last asked about this edition, whose
    /// answer its remote segments are, and when they're asked again. Null
    /// before they ever were.
    async fn segment_fetch(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<SegmentFetch>> {
        let storage = ctx
            .data::<std::sync::Arc<dyn crate::Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        storage
            .segment_fetch(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn trickplay(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<TrickplayAsset>> {
        let storage = ctx
            .data::<std::sync::Arc<dyn crate::Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let user = crate::access::request_user(ctx)?;
        if !crate::access::user_can_access_edition(storage.as_ref(), user, self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
        {
            return Ok(None);
        }
        storage
            .get_trickplay(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }
}

/// Mints user-bound media tokens for protected byte routes. A token
/// stands in for `user`'s header credential only; the routes still run
/// `user`'s access checks. A token minted with a `session` dies with it.
pub trait MediaUrlSigner: Send + Sync {
    /// Token scoped to one edition's trickplay routes.
    fn sign_trickplay_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        edition_id: EditionId,
    ) -> Result<String, String>;
    /// Token scoped to every image of `target`. Must be deterministic
    /// for a given `(user, session, target)` over a bounded window so
    /// image URLs stay HTTP-cacheable.
    fn sign_image_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        target: ImageTarget,
    ) -> Result<String, String>;
    /// Token for `playlist`'s cover, deterministic like
    /// [`MediaUrlSigner::sign_image_token`].
    fn sign_playlist_cover_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        playlist: noflex_core::PlaylistId,
    ) -> Result<String, String>;
    /// Token for a user's picture, deterministic like
    /// [`MediaUrlSigner::sign_image_token`].
    fn sign_avatar_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        avatar_of: UserId,
    ) -> Result<String, String>;
    /// Token for the preview of an artwork candidate offered under
    /// `candidate`, deterministic like [`MediaUrlSigner::sign_image_token`].
    fn sign_artwork_candidate_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        candidate: &str,
    ) -> Result<String, String>;
    /// Token for every file of the photo or video `work`, deterministic like
    /// [`MediaUrlSigner::sign_image_token`].
    fn sign_photo_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        work: WorkId,
    ) -> Result<String, String>;
    /// Token for one library file's bytes as stored, which lasts as long as
    /// a direct-play URL does.
    fn sign_file_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        media: MediaFileId,
    ) -> Result<String, String>;
    /// Token for sending upload `upload`, which lasts long enough for a
    /// phone to finish it in the background.
    fn sign_photo_upload_token(
        &self,
        user: UserId,
        session: Option<SessionId>,
        upload: MediaFileId,
    ) -> Result<String, String>;
}

/// `value` percent-encoded for a URL's query: everything but RFC 3986's
/// unreserved characters is escaped.
pub fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

fn trickplay_url(
    ctx: &async_graphql::Context<'_>,
    edition_id: EditionId,
    path: String,
) -> async_graphql::Result<String> {
    let user = crate::access::request_user(ctx)?;
    let signer = ctx
        .data_opt::<std::sync::Arc<dyn MediaUrlSigner>>()
        .ok_or_else(|| async_graphql::Error::new("media URL signer not configured"))?;
    let token = signer
        .sign_trickplay_token(user.user_id, crate::access::caller_session(ctx), edition_id)
        .map_err(async_graphql::Error::new)?;
    Ok(format!("{path}?token={}", percent_encode(&token)))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct TrickplaySheet {
    #[graphql(skip)]
    pub edition_id: EditionId,
    pub index: u32,
    #[graphql(skip)]
    pub path: String,
    pub tile_count: u32,
}

#[async_graphql::ComplexObject]
impl TrickplaySheet {
    async fn url(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<String> {
        trickplay_url(
            ctx,
            self.edition_id,
            format!("/trickplay/{}/sheets/{}", self.edition_id, self.index),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct TrickplayChapterCue {
    #[graphql(skip)]
    pub edition_id: EditionId,
    pub position_ms: i64,
    pub title: Option<String>,
    pub cue_start_ms: i64,
    pub cue_end_ms: i64,
    pub sheet_index: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[async_graphql::ComplexObject]
impl TrickplayChapterCue {
    async fn sheet_url(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<String> {
        trickplay_url(
            ctx,
            self.edition_id,
            format!("/trickplay/{}/sheets/{}", self.edition_id, self.sheet_index),
        )
    }
}

/// Chromaprints of the start and end of a media file's audio
/// (`noflex_segments::audio::AudioPrint` bytes). Both are empty for a file
/// with no audio, so it isn't printed again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioPrints {
    pub media_file_id: MediaFileId,
    /// The media version printed, from
    /// [`crate::canonical::media_source_fingerprint`]. A file whose path, size
    /// or mtime changes is printed again.
    pub source_fingerprint: String,
    /// From the file's start.
    pub head: Vec<u8>,
    /// Ending at the file's end.
    pub tail: Vec<u8>,
    /// Where `tail` starts.
    pub tail_start_ms: i64,
    pub runtime_ms: i64,
    pub printed_at: OffsetDateTime,
}

/// What came of asking an edition's marker providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, async_graphql::Enum)]
#[serde(rename_all = "snake_case")]
pub enum SegmentFetchOutcome {
    /// A provider answered with segments, which are the edition's remote ones.
    Found,
    /// Every provider answered and none knows the edition.
    Unknown,
    /// No provider could answer (down, rate-limited, unset); what was found
    /// before stays.
    Failed,
}

impl SegmentFetchOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Found => "found",
            Self::Unknown => "unknown",
            Self::Failed => "failed",
        }
    }
}

impl std::str::FromStr for SegmentFetchOutcome {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "found" => Ok(Self::Found),
            "unknown" => Ok(Self::Unknown),
            "failed" => Ok(Self::Failed),
            other => Err(format!("unknown segment fetch outcome `{other}`")),
        }
    }
}

/// When an edition's marker providers were last asked and what came of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct SegmentFetch {
    #[graphql(skip)]
    pub edition_id: EditionId,
    /// The plugin whose answer the remote segments are.
    pub provider: Option<String>,
    /// Its name and homepage when it answered, for crediting it wherever
    /// its markers are used.
    pub provider_name: Option<String>,
    pub provider_url: Option<String>,
    pub fetched_at: OffsetDateTime,
    pub next_fetch_at: OffsetDateTime,
    pub outcome: SegmentFetchOutcome,
    /// Failed fetches in a row, which back off the next.
    pub failures: u32,
    /// Why the last fetch failed, for administrators.
    pub message: Option<String>,
}

/// A media file version whose picture has been searched for credits. What the
/// search found is the edition's video segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoScan {
    pub media_file_id: MediaFileId,
    /// The media version searched, from
    /// [`crate::canonical::media_source_fingerprint`].
    pub source_fingerprint: String,
    pub scanned_at: OffsetDateTime,
}

/// An episode's current [`AudioPrints`], placed in its series.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EpisodeAudioPrints {
    pub edition_id: EditionId,
    /// Season number; `0` for specials.
    pub season: i32,
    pub episode: i32,
    pub prints: AudioPrints,
}

/// An episode edition placed in its series, and whether its first part has
/// a current [`AudioPrints`].
#[derive(Debug, Clone)]
pub struct SeriesEpisodeEdition {
    pub edition: Edition,
    /// Season number; `0` for specials.
    pub season: i32,
    pub episode: i32,
    pub printed: bool,
}

/// Durable sprite manifest for one edition. Paths are server-internal;
/// clients receive the authenticated serving URLs instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct TrickplayAsset {
    pub edition_id: EditionId,
    #[graphql(skip)]
    pub vtt_path: String,
    pub thumb_width: u32,
    pub thumb_height: u32,
    pub tile_columns: u32,
    pub tile_rows: u32,
    pub interval_ms: u64,
    pub source_media_mtime: OffsetDateTime,
    /// Identity of the source media file: `"{path}\n{size_bytes}\n{mtime}"`
    /// with `mtime` rendered as UTC RFC 3339 with exactly nine fractional
    /// digits and a `Z` suffix. Producers must build it with
    /// `noflex_storage::canonical::media_source_fingerprint`; backends
    /// may recompute it from stored media columns to detect staleness.
    pub source_fingerprint: String,
    pub generated_at: OffsetDateTime,
    pub sheets: Vec<TrickplaySheet>,
    pub chapter_cues: Vec<TrickplayChapterCue>,
}

#[async_graphql::ComplexObject]
impl TrickplayAsset {
    async fn vtt_url(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<String> {
        trickplay_url(
            ctx,
            self.edition_id,
            format!("/trickplay/{}/index.vtt", self.edition_id),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct SubtitleTrack {
    pub language: Option<String>,
    pub codec: String,
    pub default: bool,
    pub forced: bool,
    /// `true` for sidecar files, `false` for muxed-in.
    #[serde(default)]
    pub external: bool,
    /// Codec profile (e.g. `"ssa"`, `"ass"`, `"hdmv-pgs"`).
    #[serde(default)]
    pub codec_profile: Option<String>,
    /// Precomputed: `true` if the track can be remuxed to fmp4 WebVTT
    /// directly, `false` if it must be transcoded from a bitmap
    /// format.
    #[serde(default)]
    pub srt_compatible: bool,
    /// PGS image count (image-based subs only).
    #[serde(default)]
    pub image_count: Option<u32>,
    /// Human-readable label, e.g. `"SDH"` or `"Signs/Songs"`.
    #[serde(default)]
    pub title: Option<String>,
    /// Absolute path of the sidecar file for external tracks;
    /// `None` for muxed-in streams.
    #[serde(default)]
    pub path: Option<String>,
    /// Position among the container's subtitle streams (ffmpeg's
    /// `0:s:N`) for muxed-in tracks; `None` for sidecars.
    #[serde(default)]
    pub stream_index: Option<u32>,
    /// Set on a subtitle fetched from a provider, kept in the server's cache
    /// rather than beside the file, so it has no `path`. Added as tracks are
    /// read, and never stored with the media file.
    #[serde(skip)]
    pub downloaded: Option<DownloadedSubtitle>,
}

impl SubtitleTrack {
    /// What a viewer's shift of this track is kept under: unlike its index,
    /// it stays the same as sidecars and downloaded subtitles come and go. A
    /// downloaded subtitle by its id, a sidecar by its file name, a muxed
    /// track by its stream. `None` for a track that is none of these.
    pub fn timing_key(&self) -> Option<String> {
        if let Some(downloaded) = &self.downloaded {
            return Some(format!("downloaded:{}", downloaded.id));
        }
        if let Some(path) = &self.path {
            let name = std::path::Path::new(path).file_name()?;
            return Some(format!("sidecar:{}", name.to_string_lossy()));
        }
        self.stream_index.map(|stream| format!("stream:{stream}"))
    }
}

impl From<&DownloadedSubtitle> for SubtitleTrack {
    fn from(subtitle: &DownloadedSubtitle) -> Self {
        Self {
            language: Some(subtitle.language.clone()),
            codec: subtitle.format.as_str().to_string(),
            default: false,
            forced: subtitle.forced,
            external: true,
            codec_profile: None,
            srt_compatible: matches!(
                subtitle.format,
                SubtitleCodec::SubRip | SubtitleCodec::WebVtt
            ),
            image_count: None,
            title: Some(subtitle.title()),
            path: None,
            stream_index: None,
            downloaded: Some(subtitle.clone()),
        }
    }
}

/// A subtitle a viewer fetched from a provider for one media file. The text
/// lives in the server's own cache, never in the media folder, as UTF-8 in a
/// format the subtitle pipeline reads. Everyone who can see the title shares
/// it, and it goes with the media file, or once nobody has used it for a while.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct DownloadedSubtitle {
    pub id: DownloadedSubtitleId,
    pub media_file_id: MediaFileId,
    /// The plugin it came from.
    pub provider: String,
    /// What the provider called it; fetching the same one again finds this.
    #[graphql(skip)]
    pub handle: String,
    /// ISO 639-2/T.
    pub language: String,
    /// One of SubRip, WebVTT, ASS and SSA.
    pub format: SubtitleCodec,
    /// The release it was timed for, as the provider named it.
    pub release: Option<String>,
    pub hearing_impaired: bool,
    pub forced: bool,
    /// Matched by the file's hash, so timed for this exact file.
    pub hash_match: bool,
    /// The file's name in the server's subtitle cache.
    #[graphql(skip)]
    pub file_name: String,
    /// Who fetched it, while they still have an account.
    pub downloaded_by: Option<UserId>,
    pub created_at: OffsetDateTime,
    /// When it was last served or burned in; the sweep removes those unused
    /// for long enough.
    pub last_used_at: OffsetDateTime,
}

impl DownloadedSubtitle {
    /// The label a track list shows: the release, else the provider.
    pub fn title(&self) -> String {
        let mut title = self
            .release
            .clone()
            .unwrap_or_else(|| self.provider.clone());
        if self.hearing_impaired {
            title.push_str(" (SDH)");
        }
        title
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct Chapter {
    pub position_ms: i64,
    pub title: Option<String>,
}

/// A physical media file on disk. Multiple files per edition = multi-part
/// (CD1/CD2). Multiple editions per work = the multi-version case.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct MediaFile {
    pub id: MediaFileId,
    pub edition_id: EditionId,
    pub path: String,
    pub part_index: u32,
    pub size_bytes: u64,
    pub mtime: OffsetDateTime,
    pub container: Option<String>,
    /// ffprobe output (codec, tracks, HDR profile, etc.) as opaque JSON.
    /// `Json` is `#[serde(transparent)]`, so the stored column shape is
    /// unchanged.
    pub probe: async_graphql::Json<serde_json::Value>,
    /// The subtitle tracks the scanner found: muxed in, then sidecars beside
    /// the file. Downloaded ones aren't here; see
    /// [`Self::subtitle_tracks_with`].
    #[serde(default)]
    #[graphql(skip)]
    pub subtitle_tracks: Vec<SubtitleTrack>,
}

impl MediaFile {
    /// Every subtitle track a viewer picks from, in the order indexes count
    /// them: the scanner's, then `downloaded`, as given.
    pub fn subtitle_tracks_with(&self, downloaded: &[DownloadedSubtitle]) -> Vec<SubtitleTrack> {
        self.subtitle_tracks
            .iter()
            .cloned()
            .chain(downloaded.iter().map(SubtitleTrack::from))
            .collect()
    }
}

#[async_graphql::ComplexObject]
impl MediaFile {
    /// A book's file as stored, with byte ranges: what a reader opens an
    /// ebook's EPUB or PDF by, and what a player plays an audiobook's part
    /// by when it plays the file as it is. Relative to the server; it lasts
    /// six hours, so ask again for a fresh one. Null for anything but a
    /// book's file, as films and photos have their own ways out.
    async fn file_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        let user = crate::access::request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        let internal = |e: crate::StorageError| {
            tracing::error!(media = %self.id, error = %e, "file URL lookup failed");
            async_graphql::Error::new("storage error")
        };
        let Some(edition) = storage
            .get_edition(self.edition_id)
            .await
            .map_err(internal)?
        else {
            return Ok(None);
        };
        let Some(work) = storage.get_work(edition.work_id).await.map_err(internal)? else {
            return Ok(None);
        };
        if !matches!(work.kind, WorkKind::Book | WorkKind::AudioBook)
            || !crate::access::user_can_access_work(storage.as_ref(), user, work.id)
                .await
                .map_err(internal)?
        {
            return Ok(None);
        }
        let Some(signer) = ctx.data_opt::<std::sync::Arc<dyn MediaUrlSigner>>() else {
            return Ok(None);
        };
        let token = signer
            .sign_file_token(user.user_id, crate::access::caller_session(ctx), self.id)
            .map_err(async_graphql::Error::new)?;
        Ok(Some(format!(
            "/stream/{}/file?token={}",
            self.id,
            percent_encode(&token)
        )))
    }

    /// A music track's loudness, for leveling and crossfades: null until
    /// the loudness sweep has measured these bytes, and for anything but a
    /// track.
    async fn loudness(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::loudness::MusicLoudness>> {
        crate::loudness::MusicLoudness::for_file(ctx, self).await
    }

    /// A music track's amplitude along its length, for a waveform seek bar.
    /// Null for anything but a track, and until the server has read these
    /// bytes: asking starts the read in the background (a second or so),
    /// so ask again later, and ask only where one is drawn, never for a
    /// list. Null for good, until the file changes, when it has no audio
    /// to read.
    async fn waveform(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::waveform::MusicWaveform>> {
        crate::waveform::MusicWaveform::for_file(ctx, self).await
    }

    /// Every subtitle track there is to pick: muxed in, sidecars beside the
    /// file, then those downloaded from a provider, oldest first. A track's
    /// position here is the index `burnSubtitle` and `subtitles` use.
    #[graphql(name = "subtitleTracks")]
    async fn all_subtitle_tracks(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<SubtitleTrack>> {
        let storage = ctx
            .data::<std::sync::Arc<dyn crate::Storage>>()
            .map_err(|_| async_graphql::Error::new("storage not configured"))?;
        let downloaded = storage
            .downloaded_subtitles_for_media(self.id)
            .await
            .map_err(|e| {
                tracing::error!(media = %self.id, error = %e, "downloaded subtitles lookup failed");
                async_graphql::Error::new("storage error")
            })?;
        Ok(self.subtitle_tracks_with(&downloaded))
    }

    /// How far the caller shifts each subtitle track they've shifted, by
    /// its index in `subtitleTracks` as it is now. Set with
    /// `setSubtitleOffset`.
    async fn subtitle_offsets(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<SubtitleOffset>> {
        let user = crate::access::request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        let internal = |e: crate::StorageError| {
            tracing::error!(media = %self.id, error = %e, "subtitle offsets lookup failed");
            async_graphql::Error::new("storage error")
        };
        let offsets = storage
            .subtitle_offsets(user.user_id, self.id)
            .await
            .map_err(internal)?;
        if offsets.is_empty() {
            return Ok(Vec::new());
        }
        let downloaded = storage
            .downloaded_subtitles_for_media(self.id)
            .await
            .map_err(internal)?;
        Ok(self
            .subtitle_tracks_with(&downloaded)
            .iter()
            .enumerate()
            .filter_map(|(index, track)| {
                Some(SubtitleOffset {
                    index: u32::try_from(index).ok()?,
                    offset_ms: *offsets.get(&track.timing_key()?)?,
                })
            })
            .collect())
    }
}

/// How far a viewer shifts one subtitle track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, SimpleObject)]
pub struct SubtitleOffset {
    /// The track's index in `subtitleTracks`.
    pub index: u32,
    /// Later when positive.
    pub offset_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct User {
    pub id: UserId,
    /// What they sign in with. Unique, and changeable, so nothing else keys on it.
    pub username: String,
    /// The name they've chosen. Read through `name`, which covers not having one.
    #[graphql(skip)]
    pub display_name: Option<String>,
    /// Argon2id-hashed password. Empty string for OIDC/LDAP-only users.
    /// Never leaves the server — skipped on the GQL surface.
    #[graphql(skip)]
    pub password_hash: String,
    pub is_admin: bool,
    pub role: noflex_core::UserRole,
    pub created_at: OffsetDateTime,
    /// When their picture last changed; `None` without one. Written only through
    /// [`Storage::set_user_avatar`](crate::Storage::set_user_avatar).
    #[graphql(skip)]
    pub avatar_updated_at: Option<OffsetDateTime>,
    /// Whether a PIN opens their profile on a device they share. Setting or
    /// removing the PIN changes it; saving the user never does.
    pub has_pin: bool,
    /// Whether an administrator lets them see who else is on the server when
    /// sharing. Off by default; read through [`User::may_browse_people`],
    /// which administrators always pass. Written only through
    /// [`Storage::set_user_browses_people`](crate::Storage::set_user_browses_people);
    /// saving the user never changes it.
    #[graphql(skip)]
    pub browses_people: bool,
}

impl User {
    /// What to call them: their chosen name, or their username without one.
    pub fn shown_name(&self) -> &str {
        self.display_name.as_deref().unwrap_or(&self.username)
    }

    /// Whether they may see who else is on the server when sharing: an
    /// administrator, or someone an administrator allowed.
    pub fn may_browse_people(&self) -> bool {
        self.is_admin || self.browses_people
    }

    fn signed_avatar_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        self.avatar_url_for(
            ctx.data_opt::<std::sync::Arc<dyn MediaUrlSigner>>()
                .map(std::sync::Arc::as_ref),
            crate::access::request_user(ctx)?.user_id,
            crate::access::caller_session(ctx),
        )
        .map_err(async_graphql::Error::new)
    }

    /// Their picture's URL as `viewer` may fetch it, relative to this server;
    /// `None` without a picture. The token dies with `session` when one is
    /// given, and there's none at all without a `signer`.
    ///
    /// # Errors
    ///
    /// The signer's, when it can't mint a token.
    pub fn avatar_url_for(
        &self,
        signer: Option<&dyn MediaUrlSigner>,
        viewer: UserId,
        session: Option<SessionId>,
    ) -> Result<Option<String>, String> {
        let Some(at) = self.avatar_updated_at else {
            return Ok(None);
        };
        let path = format!("/avatars/{}?v={}", self.id, at.unix_timestamp());
        let Some(signer) = signer else {
            return Ok(Some(path));
        };
        let token = signer.sign_avatar_token(viewer, session, self.id)?;
        Ok(Some(format!("{path}&token={}", percent_encode(&token))))
    }

    pub fn role_as_text(&self) -> &'static str {
        match self.role {
            noflex_core::UserRole::Admin => "admin",
            noflex_core::UserRole::User => "user",
            noflex_core::UserRole::Guest => "guest",
        }
    }
}

/// What a deleted account left that doesn't cascade from its user row, for the
/// server to clear in the background. Written by
/// [`Storage::delete_account`](crate::Storage::delete_account) in the same
/// transaction that deletes the user, so one never exists without the other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountPurge {
    /// The user, who no longer exists.
    pub user_id: UserId,
    /// Their export copies and photos, as stored. An export copy another
    /// user's job shares is still theirs, and stays.
    pub files: Vec<String>,
    pub requested_at: OffsetDateTime,
}

/// The server erasing itself back to first-run setup, once its last
/// administrator deleted their account. Pending from
/// [`Storage::request_server_reset`](crate::Storage::request_server_reset) until
/// [`Storage::finish_server_reset`](crate::Storage::finish_server_reset).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerReset {
    /// Folders holding optimized versions that the configuration doesn't name:
    /// where an administrator pointed smart transcoding.
    pub folders: Vec<String>,
    pub requested_at: OffsetDateTime,
}

/// Per-user content and playback policy. A user with no stored policy is
/// unrestricted. Library grants apply independently, and administrators
/// bypass this policy entirely.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct UserRestrictions {
    pub user_id: UserId,
    /// Ids of `parental`-namespace tags the user may watch. A rated work is
    /// visible only if every parental tag on it is listed. Empty means
    /// every rating is allowed; unrated works are governed by
    /// `allow_unrated` alone. A work with no parental tag of its own is
    /// rated as its nearest rated ancestor, so an episode takes its season's
    /// or its series'.
    pub allowed_parental_rating_ids: Vec<TagId>,
    /// Whether works that neither carry nor inherit a parental tag are
    /// visible.
    pub allow_unrated: bool,
    pub max_stream_bitrate_bps: Option<u64>,
    pub max_concurrent_transcodes: Option<u32>,
}

impl UserRestrictions {
    pub fn unrestricted(user_id: UserId) -> Self {
        Self {
            user_id,
            allowed_parental_rating_ids: Vec::new(),
            allow_unrated: true,
            max_stream_bitrate_bps: None,
            max_concurrent_transcodes: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum WatchRoomState {
    Waiting,
    Playing,
    Paused,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct WatchRoom {
    pub id: WatchRoomId,
    pub host_user_id: UserId,
    pub edition_id: EditionId,
    /// When set, the host locked the room to this specific media file; when
    /// null, each participant picks their own best copy of `edition_id`.
    pub media_file_id: Option<MediaFileId>,
    pub state: WatchRoomState,
    pub position_ms: u64,
    pub sequence: u64,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct WatchRoomMember {
    pub room_id: WatchRoomId,
    pub user_id: UserId,
    pub joined_at: OffsetDateTime,
}

/// One viewing of a work, assembled from the player's progress
/// heartbeats. `watched_ms` is wall-clock time spent playing, not the
/// distance the playhead moved, so seeking doesn't inflate it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct PlaySession {
    pub id: PlaySessionId,
    pub user_id: UserId,
    /// The work that played: a movie, an episode, a track.
    pub work_id: WorkId,
    /// Top of `work_id`'s parent chain (the series of an episode, the
    /// artist of a track); `work_id` itself for a movie.
    pub root_work_id: WorkId,
    pub library_id: LibraryId,
    pub started_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
    pub watched_ms: u64,
    pub position_ms: u64,
    /// Whether the last heartbeat reported playback (not paused).
    pub playing: bool,
    /// The player reported a stop; later heartbeats open a new viewing.
    pub ended: bool,
    pub device: Option<String>,
}

#[async_graphql::ComplexObject]
impl PlaySession {
    async fn user(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<Option<User>> {
        complex_storage(ctx)?
            .get_user(self.user_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn library(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<Library>> {
        complex_storage(ctx)?
            .get_library(self.library_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Null when the work is gone or the viewer can't access it.
    async fn work(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<Option<Work>> {
        visible_work_by_id(ctx, self.work_id).await
    }

    /// Null when the work is gone or the viewer can't access it.
    async fn root_work(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<Work>> {
        visible_work_by_id(ctx, self.root_work_id).await
    }
}

async fn visible_work_by_id(
    ctx: &async_graphql::Context<'_>,
    id: WorkId,
) -> async_graphql::Result<Option<Work>> {
    let storage = complex_storage(ctx)?;
    let user = crate::access::request_user(ctx)?;
    let Some(work) = storage
        .get_work(id)
        .await
        .map_err(|e| async_graphql::Error::new(e.to_string()))?
    else {
        return Ok(None);
    };
    crate::access::visible_work(storage.as_ref(), user, work)
        .await
        .map_err(|e| async_graphql::Error::new(e.to_string()))
}

#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct UserPreference {
    pub user_id: UserId,
    pub key: String,
    pub value: async_graphql::Json<serde_json::Value>,
    pub updated_at: OffsetDateTime,
}

/// Namespace within a plugin's key-value store, selected by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginKvScope {
    /// Plugin-wide, not owned by any user.
    Plugin,
    /// Private to the identified user; removed with their account.
    User(UserId),
}

/// A live record in a plugin's key-value store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginKvEntry {
    /// Case-sensitive, ordered by UTF-8 bytes.
    pub key: String,
    /// Plugin-owned bytes.
    pub value: Vec<u8>,
    /// Opaque compare-and-swap token; a put never reuses a previous token.
    pub revision: String,
    /// The first instant at which the entry is absent, or `None` to keep it indefinitely.
    pub expires_at: Option<OffsetDateTime>,
}

/// One precondition or mutation in an atomic key-value batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginKvOp {
    /// Compare against the live value before any writes. `None` requires absence.
    Check {
        /// Key to compare.
        key: String,
        /// Expected opaque token, or absence.
        revision: Option<String>,
    },
    /// Write a new revision even if the value is unchanged.
    Put {
        /// Key to write.
        key: String,
        /// Replacement bytes.
        value: Vec<u8>,
        /// When the entry becomes absent, or `None` to keep it indefinitely.
        expires_at: Option<OffsetDateTime>,
    },
    /// Remove the key, if present.
    Delete {
        /// Key to remove.
        key: String,
    },
}

/// Outcome of an atomic key-value batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginKvApply {
    /// All preconditions held and all writes committed.
    Applied,
    /// A precondition failed; nothing changed.
    Conflict,
    /// The final state would exceed a plugin-wide limit; nothing changed.
    Quota,
}

/// Live key-value usage for one plugin across all its scopes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, SimpleObject)]
pub struct PluginKvUsage {
    /// Number of live entries.
    pub records: u64,
    /// Total key and value bytes, excluding storage metadata.
    pub bytes: u64,
}

/// Maximum number of live records per plugin, across all scopes.
pub const PLUGIN_KV_MAX_RECORDS: u64 = 4096;

/// Maximum live key and value bytes per plugin, across all scopes.
pub const PLUGIN_KV_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Host-side progress + health for one plugin background task. Written
/// only by the plugin-host scheduler — plugins never see `Storage` — so
/// it carries no GQL derive. `cursor` is an opaque token the plugin
/// handed back on its last run; `None` means the task has never
/// checkpointed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginTaskState {
    pub plugin_id: String,
    pub task: String,
    pub cursor: Option<String>,
    pub last_run_at: Option<OffsetDateTime>,
    pub consecutive_failures: u32,
}

/// One dynamically enqueued payload for a plugin background task
/// (host-tasks.enqueue). Dequeue is FIFO per (plugin, task) and
/// destructive: the returned row is deleted in the same call. `id` is
/// backend-assigned and monotonically increasing per table, so it
/// defines the queue order; `enqueued_at` is stamped host-side at
/// enqueue time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginTaskPayload {
    pub id: i64,
    pub plugin_id: String,
    pub task: String,
    pub payload: Option<String>,
    pub enqueued_at: OffsetDateTime,
}

/// One per-user plugin credential (OAuth token, API key) written by
/// the host after a plugin link flow. Plugins never see `Storage` —
/// the host reads these on a plugin's behalf. Deliberately carries no
/// GQL derive: `value` is a secret and must never reach the GraphQL
/// surface; the GQL layer shapes its own view type if it ever exposes
/// link state. `plugin_id` has no FK — plugins are not storage rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserPluginSecret {
    pub user_id: UserId,
    pub plugin_id: String,
    pub key: String,
    pub value: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// A user's secret URL for one plugin's per-user webhook route. Only the
/// token's hash is kept, so the URL is shown once, when it's made; making
/// another replaces it. No GQL derive: the hash stays on the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginWebhook {
    pub plugin_id: String,
    pub route_key: String,
    pub user_id: UserId,
    /// The part of the token that finds the row. It proves nothing alone.
    pub selector: String,
    /// SHA-256 hex of the whole token.
    pub token_hash: String,
    pub created_at: OffsetDateTime,
}

/// A verified identity owned by an external-auth plugin. Identity lookup is
/// exclusively by `(plugin_id, issuer, subject)`; profile fields are display
/// metadata and never participate in account matching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct ExternalIdentity {
    pub plugin_id: String,
    pub issuer: String,
    pub subject: String,
    pub user_id: UserId,
    pub username: Option<String>,
    pub display_name: Option<String>,
    pub email: Option<String>,
    pub linked_at: OffsetDateTime,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, SimpleObject)]
pub struct UserData {
    pub played: bool,
    pub position_ms: Option<i64>,
    pub play_count: u32,
    pub rating: Option<f32>,
    pub favorite: bool,
    /// When it was made a favorite here; null when it isn't one, or an
    /// import made it one.
    pub favorited_at: Option<OffsetDateTime>,
    /// The latest activity: a play finishing, progress, or a change of mark.
    pub last_played: Option<OffsetDateTime>,
    /// When it was last played to the end, here or as an import says.
    pub played_at: Option<OffsetDateTime>,
    /// Where the reader left an ebook, as the reader wrote it: an EPUB CFI,
    /// or a page of a PDF or comic. Opaque to the server. Null until it's
    /// opened, and once marked unread.
    pub book_locator: Option<String>,
    /// How far through the ebook the locator is, from 0 to 1.
    pub book_progress: Option<f64>,
    /// The speed the viewer plays this title at, from 0.5 to 4, on every
    /// device. Null until they change it there, when their
    /// `playbackPreferences.audiobookSpeed` applies.
    pub playback_speed: Option<f64>,
    /// The listener said never to pick this track for them ("Don't play
    /// this"): radios, shuffles, mixes, autoplay and play-throughs of its
    /// album or playlist pass it by. It still lists, and plays when picked.
    pub hidden: bool,
}

/// One title's state as a plugin imports it for a user, through
/// [`Storage::import_user_state`][crate::Storage::import_user_state]. Imports
/// only add: nothing here un-plays, un-rates or un-favorites.
#[derive(Debug, Clone, PartialEq)]
pub struct UserStateImport {
    pub work: WorkId,
    /// When it was last played to the end, if it was.
    pub played_at: Option<OffsetDateTime>,
    /// How many times it was played, when the plugin knows.
    pub play_count: Option<u32>,
    /// A 0–10 rating and when it was given.
    pub rating: Option<(f32, OffsetDateTime)>,
    /// Only `true` changes anything.
    pub favorite: bool,
}

/// A user's state on one work, with where each part came from: `None` is
/// this server, `Some` the source an import named.
#[derive(Debug, Clone, PartialEq)]
pub struct UserStateEntry {
    pub work: WorkId,
    pub played: bool,
    pub played_at: Option<OffsetDateTime>,
    pub play_count: u32,
    pub played_source: Option<String>,
    pub rating: Option<f32>,
    pub rated_at: Option<OffsetDateTime>,
    pub rating_source: Option<String>,
    pub favorite: bool,
    pub favorite_source: Option<String>,
}

/// A top-level work a user has played or started; see
/// [`Storage::watched_top_level_works`][crate::Storage::watched_top_level_works].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WatchedWork {
    pub work: WorkId,
    /// The latest activity on the work or any of its descendants.
    pub last_played: OffsetDateTime,
    /// The work or any descendant was played to completion.
    pub finished: bool,
    /// The furthest saved position on the work or any descendant.
    pub position_ms: Option<i64>,
    /// The work or any descendant is a favorite.
    pub favorite: bool,
    /// The highest of the user's ratings on the work and its descendants.
    pub rating: Option<f32>,
}

/// An invitation to create an ordinary account on this server.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct Invite {
    pub id: InviteId,
    pub created_by: UserId,
    /// What an account made from this invite can access.
    pub library_ids: Vec<LibraryId>,
    pub max_uses: u32,
    pub uses: u32,
    pub expires_at: OffsetDateTime,
    pub revoked_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
}

/// Another NoFlex server a user connects to. Clients talk to it directly; this
/// server only remembers the link so it follows the user between devices.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct LinkedServer {
    pub id: LinkedServerId,
    #[graphql(skip)]
    pub user_id: UserId,
    /// Scheme, host and port only.
    pub origin: String,
    pub name: String,
    /// The user's revocable key on that server.
    pub api_key: String,
    pub sync_enabled: bool,
    /// Watch activity before this has been carried across.
    pub synced_until: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
}

/// A client registered for smart transcoding and downloads. `id` is chosen by
/// the client, so it survives signing out.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct Device {
    pub id: DeviceId,
    #[graphql(skip)]
    pub user_id: UserId,
    pub name: String,
    /// The app it's running, as a session's `client` is. Together with `name`, what
    /// clients read to tell what kind of device this is.
    pub client: Option<String>,
    /// What the client measured it can play, in the shape of the transcoder's
    /// `ClientCapabilities`. Opaque here, since storage sits below it.
    #[graphql(skip)]
    pub capabilities: async_graphql::Json<serde_json::Value>,
    /// Prepare optimized versions for this device while the server is idle.
    pub smart_transcode: bool,
    /// Lowers what's prepared for this device; unset means its best.
    pub max_bitrate_bps: Option<u64>,
    /// Restricts the codecs prepared for this device; empty means any it
    /// supports.
    pub allowed_video_codecs: Vec<VideoCodec>,
    /// Keep likely-watched titles on this device.
    pub smart_downloads: bool,
    pub download_budget_bytes: Option<u64>,
    /// Enforced by the client, which alone knows its connection.
    pub downloads_wifi_only: bool,
    pub created_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
}

/// A series a device keeps upcoming episodes from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct DeviceSeriesSubscription {
    pub device_id: DeviceId,
    pub series_id: WorkId,
    /// How many upcoming episodes to keep, from 1 to 20.
    pub episode_count: u32,
    /// A paused subscription keeps its settings but does not request episodes.
    pub paused: bool,
}

/// Where an [`OptimizedVersion`] is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum OptimizedVersionStatus {
    Queued,
    Running,
    Ready,
    Failed,
}

/// Smart transcoding limits an administrator set from the web UI. `None` leaves
/// a limit to the server's configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmartTranscodingSettings {
    /// Where new versions are written; ones already made stay where they are.
    pub dir: Option<String>,
    /// Combined size of finished versions.
    pub max_storage_gb: Option<u64>,
    /// Size of any one version, estimated before preparing it.
    pub max_version_gb: Option<u64>,
}

/// How long background work (scans, metadata, analysis, optimized copies)
/// waits for a busy server before running anyway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Enum)]
pub enum BackgroundPriority {
    /// Background work waits up to 30 minutes while the server is busy, three
    /// hours while it's very busy.
    WatchingFirst,
    /// Up to 10 minutes, an hour while very busy: the shipped default.
    Balanced,
    /// Up to a minute, six while very busy.
    CatchUp,
}

impl BackgroundPriority {
    /// Longest background work waits for an elevated host; six times this
    /// while critical.
    pub fn max_defer(self) -> std::time::Duration {
        std::time::Duration::from_secs(match self {
            Self::WatchingFirst => 30 * 60,
            Self::Balanced => 10 * 60,
            Self::CatchUp => 60,
        })
    }

    /// The name it's stored under.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WatchingFirst => "watching_first",
            Self::Balanced => "balanced",
            Self::CatchUp => "catch_up",
        }
    }

    /// The priority [`Self::as_str`] names; `None` for any other text.
    pub fn parse(text: &str) -> Option<Self> {
        [Self::WatchingFirst, Self::Balanced, Self::CatchUp]
            .into_iter()
            .find(|p| p.as_str() == text)
    }
}

/// The model a vector index is built with. Vectors from different models can't be
/// compared, so anything that changes a model's output must change this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmbeddingModel {
    /// Vectors are stored and searched under this.
    pub namespace: String,
    pub model_id: String,
    pub dimensions: u32,
}

/// An OpenAI-compatible embeddings API an administrator chose over the local
/// embedder. Titles, overviews, credits and search text are sent to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct EmbeddingEndpoint {
    /// The API's base, such as `https://api.openai.com/v1`.
    pub url: String,
    /// Sent as a bearer token. Write-only: clients see only `has_api_key`.
    #[graphql(skip)]
    pub api_key: Option<String>,
    pub model: String,
    /// What the model returns, measured when the endpoint was saved.
    pub dimensions: u32,
    /// Asked of models that can shorten their output; most can't.
    pub request_dimensions: Option<u32>,
    /// Put before each query; many models were trained expecting one.
    pub query_prefix: String,
    /// Put before each document.
    pub document_prefix: String,
}

#[async_graphql::ComplexObject]
impl EmbeddingEndpoint {
    async fn has_api_key(&self) -> bool {
        self.api_key.is_some()
    }
}

/// Where the local embedding model runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum InferenceDevice {
    /// Works everywhere, and fast enough that this is the default.
    #[default]
    Cpu,
    /// An NVIDIA, Windows or Apple GPU, sharing it with hardware transcodes.
    Gpu,
    /// An Intel, Qualcomm or Apple neural processor.
    Npu,
    /// The first of NPU, GPU and CPU that works here.
    Auto,
}

/// How a model's output for each token becomes one vector for the text.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "lowercase")]
pub enum EmbeddingPooling {
    /// The graph's own `sentence_embedding` output when it has one, otherwise
    /// the mean of its tokens.
    #[default]
    Auto,
    /// The mean of every token's output, as most sentence-transformers models.
    Mean,
    /// The first token's output, as BGE and other BERT-style retrievers.
    Cls,
}

/// An ONNX embedding model an administrator chose over the local embedder's
/// built-in one. It runs on this server, from a folder in the models directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct LocalEmbeddingModel {
    /// Folder in the models directory holding the files.
    pub folder: String,
    /// The Hugging Face repository the folder was downloaded from, if it was.
    pub repo: Option<String>,
    /// The commit downloaded.
    pub revision: Option<String>,
    /// The ONNX graph, relative to `folder`.
    pub model_file: String,
    /// The Hugging Face `tokenizer.json`, relative to `folder`.
    pub tokenizer_file: String,
    pub pooling: EmbeddingPooling,
    /// What a search becomes before it's embedded; `{query}` is the search.
    pub query_template: String,
    /// What a title becomes before it's embedded; `{title}` and `{text}` are its.
    pub document_template: String,
    /// Longer text is cut to this many tokens.
    pub max_tokens: u32,
    /// Keep only this many leading dimensions, for models trained to allow it.
    pub truncate_dimensions: Option<u32>,
    /// What the model's vectors measured when it was saved.
    pub dimensions: u32,
}

/// What the planner last made of a [`SmartTranscodeMark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartTranscodeOutcome {
    /// Versions are queued, running or ready.
    Planned,
    /// Every device this is for already plays the original.
    NotNeeded,
    /// Larger than an administrator allows a version to be.
    TooLarge,
    /// Marked for the viewer's devices, and none has smart transcoding on.
    NoDevices,
}

/// A viewer marking a title they're going to watch: a hard signal to prepare
/// it, ahead of anything the planner guesses at, until they unmark it or watch
/// it. One per user, work and scope.
#[derive(Debug, Clone, PartialEq)]
pub struct SmartTranscodeMark {
    pub user_id: UserId,
    pub work_id: WorkId,
    /// The one device this is for, whatever its smart transcoding setting.
    /// `None` is all of the viewer's devices with smart transcoding on.
    pub device_id: Option<DeviceId>,
    /// Its place in the queue, which is first come, first served across users.
    pub created_at: OffsetDateTime,
    /// `None` until the planner has looked at it.
    pub outcome: Option<SmartTranscodeOutcome>,
    /// The files it stands for right now, set by the planner. A series moves on
    /// to later episodes as it's watched.
    pub media_file_ids: Vec<MediaFileId>,
}

/// A prepared copy of a media file, derived from it and never a media file
/// itself. `plan`, `index` and `probe` are the transcoder's types, opaque here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct OptimizedVersion {
    pub id: OptimizedVersionId,
    pub media_file_id: MediaFileId,
    /// What the version contains; unique per media file.
    pub variant_key: String,
    pub status: OptimizedVersionStatus,
    /// Lower runs sooner.
    pub priority: i32,
    #[graphql(skip)]
    pub plan: serde_json::Value,
    /// The source this was made from; a version of an older file is stale.
    #[graphql(skip)]
    pub source_size: u64,
    #[graphql(skip)]
    pub source_mtime: OffsetDateTime,
    /// 0.0 to 1.0 while running.
    pub progress: f32,
    pub attempts: u32,
    #[graphql(skip)]
    pub path: Option<String>,
    pub size_bytes: Option<u64>,
    /// Fragment byte ranges, once ready.
    #[graphql(skip)]
    pub index: Option<serde_json::Value>,
    /// What the finished file contains, once ready.
    #[graphql(skip)]
    pub probe: Option<serde_json::Value>,
    pub error: Option<String>,
    pub created_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
    pub last_used_at: Option<OffsetDateTime>,
    /// Since when nothing has wanted this finished copy. A copy left unwanted and
    /// unplayed for a day is swept up.
    pub unwanted_since: Option<OffsetDateTime>,
}

#[async_graphql::ComplexObject]
impl OptimizedVersion {
    /// The title this is a version of; null once it's gone, or for a viewer who
    /// can't see it.
    #[graphql(complexity = 3)]
    async fn work(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<Option<Work>> {
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        let work = self
            .source_work(storage.as_ref())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        match work {
            Some(work)
                if crate::access::user_can_access_work(storage.as_ref(), user, work.id)
                    .await
                    .map_err(|e| async_graphql::Error::new(e.to_string()))? =>
            {
                Ok(Some(work))
            }
            _ => Ok(None),
        }
    }

    /// What was done to the source, in words.
    async fn description(&self) -> String {
        describe_variant(&self.variant_key)
    }

    /// Who and which devices this was prepared for, and why. Administrator only.
    #[graphql(complexity = 20)]
    async fn targets(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<OptimizedTarget>> {
        if !crate::access::request_user(ctx)?.is_admin {
            return Err(async_graphql::Error::new("administrator only"));
        }
        self.resolve_targets(complex_storage(ctx)?.as_ref())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Viewers' marks wanting this, which an administrator can take back.
    /// Administrator only.
    #[graphql(complexity = 20)]
    async fn marks(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<OptimizedVersionMark>> {
        if !crate::access::request_user(ctx)?.is_admin {
            return Err(async_graphql::Error::new("administrator only"));
        }
        self.resolve_marks(complex_storage(ctx)?.as_ref())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }
}

/// A viewer's mark that's keeping a version wanted. A mark on a series or season
/// names that, not the episode the version is of.
#[derive(Debug, Clone, SimpleObject)]
pub struct OptimizedVersionMark {
    pub user: User,
    pub work: Work,
    /// The one device it's for. Null is all of the viewer's with it on.
    pub device: Option<Device>,
    pub marked_at: OffsetDateTime,
}

/// Why a version exists for a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum OptimizedReason {
    /// The viewer marked the title, for this device or all of theirs.
    Marked,
    /// The device has smart transcoding or smart downloads on, and the server
    /// expects it to be watched there.
    Predicted,
    /// It was wanted when planned, and neither is true any more.
    Earlier,
}

/// One device a version was prepared for.
#[derive(Debug, Clone, SimpleObject)]
pub struct OptimizedTarget {
    pub user: User,
    /// Null for a viewer who marked it with no device to reach.
    pub device: Option<Device>,
    pub reason: OptimizedReason,
}

impl OptimizedVersion {
    /// The devices the plan names, each with why, and any viewer who marked it
    /// without one. The plan is the transcoder's, so only its device ids are read.
    async fn resolve_targets(
        &self,
        storage: &dyn crate::Storage,
    ) -> crate::StorageResult<Vec<OptimizedTarget>> {
        let marks = storage
            .list_smart_transcode_marks()
            .await?
            .into_iter()
            .filter(|mark| mark.media_file_ids.contains(&self.media_file_id))
            .collect::<Vec<_>>();
        let planned = self.plan["devices"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| serde_json::from_value::<DeviceId>(id.clone()).ok());
        let mut seen = std::collections::HashSet::new();
        let mut targets = Vec::new();
        for id in planned {
            if !seen.insert(id) {
                continue;
            }
            let Some(device) = storage.get_device(id).await? else {
                continue;
            };
            let Some(user) = storage.get_user(device.user_id).await? else {
                continue;
            };
            let marked = marks.iter().any(|mark| {
                mark.user_id == device.user_id && mark.device_id.is_none_or(|one| one == id)
            });
            let reason = if marked {
                OptimizedReason::Marked
            } else if device.smart_transcode || device.smart_downloads {
                OptimizedReason::Predicted
            } else {
                OptimizedReason::Earlier
            };
            targets.push(OptimizedTarget {
                user,
                device: Some(device),
                reason,
            });
        }
        for mark in &marks {
            if targets.iter().any(|target| {
                target.user.id == mark.user_id && target.reason == OptimizedReason::Marked
            }) {
                continue;
            }
            if let Some(user) = storage.get_user(mark.user_id).await? {
                targets.push(OptimizedTarget {
                    user,
                    device: None,
                    reason: OptimizedReason::Marked,
                });
            }
        }
        targets.sort_by(|a, b| {
            let device =
                |target: &OptimizedTarget| target.device.as_ref().map(|device| device.name.clone());
            a.user
                .shown_name()
                .cmp(b.user.shown_name())
                .then_with(|| device(a).cmp(&device(b)))
        });
        Ok(targets)
    }

    async fn resolve_marks(
        &self,
        storage: &dyn crate::Storage,
    ) -> crate::StorageResult<Vec<OptimizedVersionMark>> {
        let mut marks = Vec::new();
        for mark in storage.list_smart_transcode_marks().await? {
            if !mark.media_file_ids.contains(&self.media_file_id) {
                continue;
            }
            let (Some(user), Some(work)) = (
                storage.get_user(mark.user_id).await?,
                storage.get_work(mark.work_id).await?,
            ) else {
                continue;
            };
            let device = match mark.device_id {
                Some(id) => storage.get_device(id).await?,
                None => None,
            };
            marks.push(OptimizedVersionMark {
                user,
                work,
                device,
                marked_at: mark.created_at,
            });
        }
        Ok(marks)
    }

    /// The title whose file this was made from.
    pub async fn source_work(
        &self,
        storage: &dyn crate::Storage,
    ) -> crate::StorageResult<Option<Work>> {
        let Some(media) = storage.media_file_by_id(self.media_file_id).await? else {
            return Ok(None);
        };
        let Some(edition) = storage.get_edition(media.edition_id).await? else {
            return Ok(None);
        };
        storage.get_work(edition.work_id).await
    }
}

/// Words for a variant key, which `OptimizeTarget::key` in `noflex-transcoder`
/// builds: `<video>/<audio>[+<audio>…]`, as `copy-h264/aac2` or
/// `av1-720p-1556k-av1main-tonemap/copy`.
fn describe_variant(key: &str) -> String {
    let (video, audio) = key.split_once('/').unwrap_or((key, ""));
    let codec = |name: &str| match name {
        "h264" => "H.264".to_string(),
        "h265" => "H.265".to_string(),
        other => other.to_uppercase(),
    };
    let converted_audio = audio
        .split('+')
        .find(|track| !matches!(*track, "" | "copy" | "none"))
        .map(|track| {
            let digits = track
                .find(|c: char| c.is_ascii_digit())
                .unwrap_or(track.len());
            let (name, channels) = track.split_at(digits);
            let layout = match channels {
                "1" => "mono".to_string(),
                "2" => "stereo".to_string(),
                "6" => "5.1".to_string(),
                "8" => "7.1".to_string(),
                "" => String::new(),
                other => format!("{other}-channel"),
            };
            format!("{} {layout}", codec(name)).trim().to_string()
        });
    let mut parts = video.split('-');
    let first = parts.next().unwrap_or_default();
    if first == "copy" || first == "none" {
        return match converted_audio {
            Some(audio) => format!("Video kept, audio converted to {audio}"),
            None => "Repackaged, nothing re-encoded".to_string(),
        };
    }
    let height = parts.next().unwrap_or_default();
    let tonemapped = video.ends_with("-tonemap");
    let target = format!(
        "{} {height}{}",
        codec(first),
        if tonemapped { " SDR" } else { "" }
    );
    match converted_audio {
        Some(audio) => format!("Converted to {target} with {audio}"),
        None => format!("Converted to {target}, audio kept"),
    }
}

/// How many versions there are of each kind, without reading any of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, SimpleObject)]
pub struct OptimizedVersionStats {
    pub ready: u32,
    pub queued: u32,
    pub running: u32,
    pub failed: u32,
    /// Disk the ready ones use.
    pub ready_bytes: u64,
}

/// The facts recommendations compare a top-level work by.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkFeatures {
    pub work: WorkId,
    pub kind: WorkKind,
    pub year: Option<i32>,
    pub community_rating: Option<f32>,
    /// The longest edition's runtime; `None` for works without their own
    /// editions, such as series.
    pub runtime_ms: Option<i64>,
    pub added_at: OffsetDateTime,
    pub tags: Vec<TagId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MediaRemoval {
    /// Works pruned because their last media-bearing descendant was removed.
    pub removed_works: Vec<WorkId>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, SimpleObject)]
pub struct Library {
    pub id: LibraryId,
    pub name: String,
    pub kind: LibraryKind,
    pub paths: Vec<String>,
    #[serde(default)]
    pub config: LibraryConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, SimpleObject)]
pub struct LibraryConfig {
    /// BCP-47 language tags in priority order (e.g. `["en", "ja"]`).
    #[serde(default)]
    pub preferred_languages: Vec<String>,
    /// Provider plugin ids in priority order (e.g. `["tmdb", "tvdb"]`).
    #[serde(default)]
    pub preferred_providers: Vec<String>,
    /// Normalized relative paths under each library root that the scanner
    /// skips recursively (e.g. `["incoming/.staging", "failed"]`).
    #[serde(default)]
    pub excluded_folders: Vec<String>,
    /// When true the long-lived watcher runs against the library roots.
    #[serde(default = "default_true")]
    pub watch_enabled: bool,
    #[serde(default)]
    pub scan_schedule: ScanSchedule,
    /// Which artwork readers see when a work has both provider and
    /// local images of a kind. Read on every image lookup, so changing
    /// it needs no rescan.
    #[serde(default)]
    pub artwork_preference: ArtworkPreference,
    /// Whether this library's works count as anime when browsing by
    /// [`ContentCategory`]. Read at query time, so changing it needs no
    /// rescan.
    #[serde(default)]
    pub content_category: LibraryCategory,
}

fn default_true() -> bool {
    true
}

/// Matches the serde and column defaults: a new library is watched.
impl Default for LibraryConfig {
    fn default() -> Self {
        Self {
            preferred_languages: Vec::new(),
            preferred_providers: Vec::new(),
            excluded_folders: Vec::new(),
            watch_enabled: true,
            scan_schedule: ScanSchedule::default(),
            artwork_preference: ArtworkPreference::default(),
            content_category: LibraryCategory::default(),
        }
    }
}

/// Tag namespace for [`ContentCategory`] classification.
pub const CATEGORY_TAG_NAMESPACE: &str = "category";

/// Tag namespace of the series a book belongs to. Its assignment's metadata
/// holds the book's place in it as `position`, written as its source writes
/// it (`"3"`, `"2.5"`).
pub const SERIES_TAG_NAMESPACE: &str = "series";

/// Tag namespace of a book's publisher: a publisher isn't a film's studio,
/// and browsing either shouldn't turn up the other.
pub const PUBLISHER_TAG_NAMESPACE: &str = "publisher";

/// Tag namespaces the server itself writes or reserves, which no plugin may
/// claim: metadata providers' (`genre`, `keyword`, `scale`, `studio`,
/// `person`, `parental`, [`SERIES_TAG_NAMESPACE`],
/// [`PUBLISHER_TAG_NAMESPACE`]), [`CATEGORY_TAG_NAMESPACE`], and those kept for
/// moods and music's styles, quality and edition labels, people's own tags,
/// and Photos' places and labels.
pub const CORE_TAG_NAMESPACES: &[&str] = &[
    "genre",
    "keyword",
    "scale",
    "studio",
    "person",
    "parental",
    SERIES_TAG_NAMESPACE,
    PUBLISHER_TAG_NAMESPACE,
    CATEGORY_TAG_NAMESPACE,
    crate::music_sonic::MOOD_TAG_NAMESPACE,
    crate::music_sonic::STYLE_TAG_NAMESPACE,
    "quality",
    "edition",
    "user",
    crate::photo_intelligence::PLACE_TAG_NAMESPACE,
    crate::photo_intelligence::PHOTO_LABEL_TAG_NAMESPACE,
];

/// One tag a plugin assigns through
/// [`Storage::set_source_tags`][crate::Storage::set_source_tags].
#[derive(Debug, Clone, PartialEq)]
pub struct SourceTag {
    pub slug: String,
    pub display: String,
    pub weight: f32,
}
/// Slug of the tag in [`CATEGORY_TAG_NAMESPACE`] that marks a work as anime.
pub const ANIME_TAG_SLUG: &str = "anime";

/// A library-level override of per-work anime classification.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum LibraryCategory {
    /// A work is anime when it carries the anime category tag.
    #[default]
    Auto,
    /// Every work here is anime.
    Anime,
    /// Nothing here is anime, whatever its tags say.
    General,
}

/// What viewers browse by, across libraries. Every top-level work belongs to
/// at most one category.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum ContentCategory {
    /// Movies that aren't anime.
    Movies,
    /// Series that aren't anime.
    Shows,
    /// Anime movies and series.
    Anime,
    Music,
    Audiobooks,
    /// Ebooks.
    Books,
    Photos,
}

impl ContentCategory {
    pub const ALL: [Self; 7] = [
        Self::Movies,
        Self::Shows,
        Self::Anime,
        Self::Music,
        Self::Audiobooks,
        Self::Books,
        Self::Photos,
    ];

    /// The work kinds this category can contain; anime classification
    /// narrows `Movies`, `Shows` and `Anime` further.
    pub fn kinds(self) -> &'static [WorkKind] {
        match self {
            Self::Movies => &[WorkKind::Movie],
            Self::Shows => &[WorkKind::Series],
            Self::Anime => &[WorkKind::Movie, WorkKind::Series],
            Self::Music => &[WorkKind::Artist, WorkKind::Album, WorkKind::Track],
            Self::Audiobooks => &[WorkKind::AudioBook],
            Self::Books => &[WorkKind::Book],
            Self::Photos => &[WorkKind::Photo],
        }
    }
}

/// How many top-level works in a category a caller can access.
#[derive(Debug, Clone, Copy, PartialEq, Eq, SimpleObject)]
pub struct ContentCategoryCount {
    pub category: ContentCategory,
    pub work_count: u64,
}

/// Library-level choice between metadata-provider artwork and artwork
/// found next to the media. Either way the other source fills kinds the
/// preferred one lacks, and generated art comes last.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum ArtworkPreference {
    #[default]
    PreferProvider,
    PreferLocal,
}

impl ArtworkPreference {
    /// The image source order readers pass to `Storage::image` and
    /// `Storage::list_images`.
    pub fn source_order(self) -> &'static [ImageSource] {
        match self {
            ArtworkPreference::PreferProvider => &[
                ImageSource::Provider,
                ImageSource::Local,
                ImageSource::Generated,
            ],
            ArtworkPreference::PreferLocal => &[
                ImageSource::Local,
                ImageSource::Provider,
                ImageSource::Generated,
            ],
        }
    }
}

impl ImageTarget {
    /// The source order for reading this target's images: its library's
    /// [`ArtworkPreference`] for works and editions, the default
    /// preference for tags (people span libraries) and for targets whose
    /// work or library no longer exists. Read fresh on every call, so a
    /// changed preference applies at once.
    pub async fn source_order<S: crate::Storage + ?Sized>(
        self,
        storage: &S,
    ) -> crate::StorageResult<&'static [ImageSource]> {
        let work = match self {
            ImageTarget::Work(id) => Some(id),
            ImageTarget::Edition(id) => storage.get_edition(id).await?.map(|e| e.work_id),
            ImageTarget::Tag(_) => None,
        };
        let library = match work {
            Some(id) => storage.get_work(id).await?.map(|w| w.library_id),
            None => None,
        };
        let preference = match library {
            Some(id) => storage
                .get_library(id)
                .await?
                .map(|l| l.config.artwork_preference)
                .unwrap_or_default(),
            None => ArtworkPreference::default(),
        };
        Ok(preference.source_order())
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
pub enum ScanSchedule {
    #[default]
    Disabled,
    Hourly,
    Daily,
    Weekly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, Enum)]
pub enum LibraryKind {
    #[default]
    Movies,
    Shows,
    Music,
    Audiobooks,
    /// Ebooks: EPUB, PDF and comic archives.
    Books,
    Photos,
    Mixed,
}

#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct Tag {
    pub id: TagId,
    pub namespace: String,
    pub parent_id: Option<TagId>,
    pub slug: String,
    pub display: String,
    /// Free-form per-tag metadata (e.g., role/character for people, photo URL).
    // `Json` is `#[serde(transparent)]`, so the stored column shape is
    // unchanged.
    pub metadata: async_graphql::Json<serde_json::Value>,
}

/// A tag with its work-assignment count — the browse surface for one
/// namespace (genres, people, …). `work_count` counts only
/// `target_kind = 'work'` assignments.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct TagSummary {
    pub tag: Tag,
    pub work_count: u32,
}

#[async_graphql::ComplexObject]
impl TagSummary {
    /// The tag's id, which a listing shows once, so it identifies the summary too.
    async fn id(&self) -> TagId {
        self.tag.id
    }
}

/// An author or a series on a shelf of books: how many of the shelf's
/// books it holds, and the first of them.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(complex)]
pub struct BookGroup {
    /// The author's `person` tag or the series' `series` tag.
    pub tag: Tag,
    /// The name as the shelf orders and heads it: an author's surname first
    /// ("Le Guin, Ursula K."), a series' as written.
    pub sort_name: String,
    /// How many of the shelf's books it holds.
    pub work_count: u32,
    /// Its first books in its own order: a series' by position, an
    /// author's by series, position and title.
    pub works: Vec<Work>,
}

#[async_graphql::ComplexObject]
impl BookGroup {
    /// The tag's id, which a shelf lists once, so it identifies the group too.
    async fn id(&self) -> TagId {
        self.tag.id
    }
}

/// A tag a provider credits a target with, for
/// [`Storage::replace_provider_tags`](crate::store::Storage::replace_provider_tags):
/// found by `namespace` and `slug`, or created from the rest.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderTag {
    pub namespace: String,
    pub slug: String,
    /// The display name of a tag this creates; an existing tag keeps its own.
    pub display: String,
    /// A new tag's metadata, or what's merged into an existing one's.
    pub metadata: serde_json::Value,
    /// The assignment's metadata, as for [`TagAssignment::metadata`].
    pub assignment: serde_json::Value,
}

/// Lays a [`ProviderTag::metadata`] over a stored tag's: `None` when that
/// changes nothing. Called again whenever the transaction reruns.
pub type TagMetadataMerge = fn(&serde_json::Value, &serde_json::Value) -> Option<serde_json::Value>;

/// One tag assignment row for a target: the tag plus the weight and
/// provenance source recorded when it was attached. Internal read type
/// — provider refresh replaces only `"provider:*"`-sourced assignments,
/// leaving user-set ones alone — so it carries no GQL derive.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TagAssignment {
    pub tag: Tag,
    pub weight: f32,
    pub source: String,
    /// What's true of the tag on this target alone; `{}` when nothing is.
    /// People carry `order` and `credits`: see [`Credit`].
    pub metadata: async_graphql::Json<serde_json::Value>,
}

/// One part a person played in a work. Someone who directed and starred has
/// two.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
#[graphql(complex)]
pub struct Credit {
    /// The person's tag; its `works` is their filmography.
    pub person_id: TagId,
    pub name: String,
    /// `Director`, `Writer`, `Producer`, `Composer` or `Actor`, as the provider
    /// reports it. Null when it doesn't say.
    pub role: Option<String>,
    pub character: Option<String>,
}

impl Credit {
    /// `assignments`' people as credits in billing order. People assigned before
    /// assignments carried credits have only the role on their tag, which may be
    /// from another work, so it's the role alone and they sort last.
    pub fn from_assignments(assignments: Vec<TagAssignment>) -> Vec<Self> {
        let text = |value: &serde_json::Value, key: &str| {
            value
                .get(key)
                .and_then(|text| text.as_str())
                .map(str::to_string)
        };
        let mut people = assignments
            .into_iter()
            .filter(|assignment| assignment.tag.namespace == "person")
            .collect::<Vec<_>>();
        people.sort_by_key(|assignment| {
            (
                assignment
                    .metadata
                    .0
                    .get("order")
                    .and_then(|order| order.as_u64())
                    .unwrap_or(u64::MAX),
                assignment.tag.display.clone(),
            )
        });
        let mut credits = Vec::new();
        for person in people {
            let parts = person.metadata.0.get("credits").and_then(|c| c.as_array());
            let credit = |role, character| Credit {
                person_id: person.tag.id,
                name: person.tag.display.clone(),
                role,
                character,
            };
            match parts {
                Some(parts) => credits.extend(
                    parts
                        .iter()
                        .map(|part| credit(text(part, "role"), text(part, "character"))),
                ),
                None => credits.push(credit(text(&person.tag.metadata.0, "role"), None)),
            }
        }
        credits
    }
}

#[async_graphql::ComplexObject]
impl Credit {
    /// The person's photo, from the provider that credited them; null until
    /// one is fetched, or when it has none.
    #[graphql(complexity = 2)]
    async fn photo(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<Image>> {
        crate::access::request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        let target = ImageTarget::Tag(self.person_id);
        let order = target
            .source_order(storage.as_ref())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        storage
            .image(target, noflex_core::ImageKind::Primary, order)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }
}

/// What an image is attached to. Broader than `TagTarget` because images also
/// hang off people (a `Tag` in the `person` namespace).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum ImageTarget {
    Work(WorkId),
    Edition(EditionId),
    Tag(TagId),
}

impl ImageTarget {
    pub fn kind_str(&self) -> &'static str {
        match self {
            ImageTarget::Work(_) => "work",
            ImageTarget::Edition(_) => "edition",
            ImageTarget::Tag(_) => "tag",
        }
    }

    pub fn id(&self) -> Uuid {
        match self {
            ImageTarget::Work(id) => id.into_uuid(),
            ImageTarget::Edition(id) => id.into_uuid(),
            ImageTarget::Tag(id) => id.into_uuid(),
        }
    }
}

/// Where an image came from. A target holds at most one image per
/// (kind, source), so local and provider artwork of one kind coexist and
/// readers pick between them by a source order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ImageSource {
    /// Found next to the media by the scanner; owned by scan reconcile.
    Local,
    /// Fetched from a metadata provider plugin into the image cache.
    Provider,
    /// Rendered by the server (e.g. episode frame grabs) as a last resort.
    Generated,
}

impl ImageSource {
    /// Every source, local first: the order readers used before sources
    /// existed (a local file always won).
    pub const ALL: &'static [ImageSource] = &[
        ImageSource::Local,
        ImageSource::Provider,
        ImageSource::Generated,
    ];

    /// The lowercase name stored by backends and used in `?source=`.
    pub fn as_str(self) -> &'static str {
        match self {
            ImageSource::Local => "local",
            ImageSource::Provider => "provider",
            ImageSource::Generated => "generated",
        }
    }

    /// Parses [`ImageSource::as_str`]'s spelling; `None` for anything else.
    // Inherent rather than `FromStr`, matching `ImageKind::from_str`.
    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        Some(match s {
            "local" => ImageSource::Local,
            "provider" => ImageSource::Provider,
            "generated" => ImageSource::Generated,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct Image {
    // The route segments derive from the target; exposing the tagged
    // enum itself would leak an input-ish union onto the read surface.
    #[graphql(skip)]
    pub target: ImageTarget,
    pub kind: ImageKind,
    pub source: ImageSource,
    pub path: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub language: Option<String>,
    /// The plugin behind a [`ImageSource::Provider`] row; `None` for any
    /// other source. Clients read [`Work::attributions`].
    #[graphql(skip)]
    pub provider: Option<String>,
}

/// How a metadata provider asks to be credited wherever its data shows.
// The logo's bytes stay out of this row: clients fetch them from `logo_url`,
// and `Storage::provider_attribution_logo` reads them for that route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct ProviderAttribution {
    /// The plugin's id, as in `MetadataMatch.provider` and `Plugin.id`.
    pub provider: String,
    /// The plugin's display name.
    pub name: String,
    /// The credit, shown as the provider wrote it.
    pub text: String,
    /// Where following the credit leads.
    pub url: Option<String>,
    /// `image/svg+xml` or a raster type; null without a logo.
    pub logo_mime: Option<String>,
    /// Changes with the logo's bytes, so its URL can be cached for good.
    #[graphql(skip)]
    pub logo_digest: Option<String>,
}

#[async_graphql::ComplexObject]
impl ProviderAttribution {
    /// Where the logo is served from, relative to this server. It needs no
    /// credential, so `<img src>` works as is. Null without a logo.
    async fn logo_url(&self) -> Option<String> {
        self.logo_digest
            .as_ref()
            .map(|digest| format!("/attributions/{}/logo?v={digest}", self.provider))
    }
}

/// A plugin's logo, for the route that serves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributionLogo {
    pub mime: String,
    pub bytes: Vec<u8>,
}

/// A field of a work, or of one of its editions, that a provider filled
/// while it was empty, rather than the provider that matched the work: the
/// work credits it, and only it replaces the value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkFill {
    /// A work field (`overview`) or an edition's (`edition/<id>/publisher`).
    pub field: String,
    /// The plugin id.
    pub provider: String,
}

/// A work waiting for providers to fill what its match left empty
/// ([`crate::Storage::queue_work_fill`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueuedFill {
    pub work: WorkId,
    /// Changes whenever the work is queued again.
    pub ticket: i64,
}

/// One source's rating of a work, as a plugin reported it. A work keeps one
/// per source, and its `communityRating` is the one from the first of the
/// server's rating sources it has.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(name = "Rating", complex)]
pub struct WorkRating {
    /// Whose rating it is, as a slug: `imdb`, `tmdb`, `rotten-tomatoes`, ...
    pub source: String,
    /// On the source's own scale, as it shows there.
    pub value: f32,
    /// The best `value` can be: 10 for "7.8/10", 100 for "87%".
    pub scale: f32,
    /// `value` out of 10, comparable across sources.
    pub normalized: f32,
    /// How many ratings `value` summarises, when the source says.
    pub votes: Option<u64>,
    /// The plugin that reported it, as `providerAttributions` names it.
    pub provider: String,
}

#[async_graphql::ComplexObject]
impl WorkRating {
    /// The source's name, to show beside its rating, as the plugin
    /// reporting it names it.
    async fn name(&self, ctx: &async_graphql::Context<'_>) -> String {
        self.info(ctx).label
    }

    /// `value` as the source writes it: "7.8", "74", or "87%" for a share.
    async fn display(&self, ctx: &async_graphql::Context<'_>) -> String {
        noflex_core::providers::rating_display(self.info(ctx).format, self.value, self.scale).0
    }

    /// What `display` is out of, as written after it ("/10", "/100"); null
    /// when `display` already says, as a percentage does.
    async fn out_of(&self, ctx: &async_graphql::Context<'_>) -> Option<String> {
        noflex_core::providers::rating_display(self.info(ctx).format, self.value, self.scale).1
    }
}

impl WorkRating {
    fn info(&self, ctx: &async_graphql::Context<'_>) -> noflex_core::RatingSourceInfo {
        noflex_core::providers::rating_source_info(
            noflex_core::external_id::vocabulary(ctx),
            &self.source,
        )
    }
}

impl Image {
    /// Keeps, per kind, the row from the earliest source in `order`,
    /// dropping rows whose source `order` omits. Output is ordered by kind
    /// text, the order [`crate::Storage::list_images`] promises. Backends
    /// that cannot resolve in the query share this so every engine picks
    /// identically.
    pub fn resolve_effective(rows: Vec<Image>, order: &[ImageSource]) -> Vec<Image> {
        let rank = |source: ImageSource| order.iter().position(|s| *s == source);
        let mut best: Vec<(usize, Image)> = Vec::new();
        for row in rows {
            let Some(r) = rank(row.source) else {
                continue;
            };
            match best.iter_mut().find(|(_, b)| b.kind == row.kind) {
                Some(slot) if r < slot.0 => *slot = (r, row),
                Some(_) => {}
                None => best.push((r, row)),
            }
        }
        let mut out: Vec<Image> = best.into_iter().map(|(_, image)| image).collect();
        out.sort_by(|a, b| a.kind.as_str().cmp(b.kind.as_str()));
        out
    }
}

#[async_graphql::ComplexObject]
impl Image {
    /// Serving route for this image, pinned to its source with
    /// `?source=` (so the URL changes when the effective source does),
    /// versioned by its stored path with `&v=` (so it changes when the file
    /// is replaced under a new name, as provider art is), and carrying a
    /// `&token=` that authenticates the caller without a header (so
    /// `<img src>` works) and stays identical for about an hour so
    /// browsers can cache it. Clients append `&w=`/`&h=` (and optionally
    /// `&fill=true`) to resize server-side. Without a configured signer
    /// the token is omitted and the route needs a header credential.
    async fn url(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<String> {
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        let visible = match self.target {
            ImageTarget::Work(id) => WorkCardLoader::from_context(ctx)?
                .load_one(WorkImageAccessKey(user.user_id, id))
                .await?
                .is_some(),
            ImageTarget::Edition(id) => {
                crate::access::user_can_access_edition(storage.as_ref(), user, id)
                    .await
                    .map_err(|e| async_graphql::Error::new(e.to_string()))?
            }
            ImageTarget::Tag(_) => true,
        };
        if !visible {
            return Err(async_graphql::Error::new("not found"));
        }
        // FNV-1a: stable across builds, unlike `DefaultHasher`, so cached
        // URLs survive a server upgrade.
        let version = self
            .path
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let path = format!(
            "/images/{}/{}/{}?source={}&v={:08x}",
            self.target.kind_str(),
            self.target.id(),
            self.kind.as_str(),
            self.source.as_str(),
            version as u32,
        );
        let Some(signer) = ctx.data_opt::<std::sync::Arc<dyn MediaUrlSigner>>() else {
            return Ok(path);
        };
        let token = signer
            .sign_image_token(
                user.user_id,
                crate::access::caller_session(ctx),
                self.target,
            )
            .map_err(async_graphql::Error::new)?;
        Ok(format!("{path}&token={}", percent_encode(&token)))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct Session {
    pub id: SessionId,
    pub user_id: UserId,
    pub client: Option<String>,
    pub device: Option<String>,
    pub device_id: Option<String>,
    pub app_version: Option<String>,
    pub remote_addr: Option<String>,
    pub created_at: OffsetDateTime,
    pub last_seen_at: OffsetDateTime,
    /// Absolute expiry of the session's refresh token; past this the
    /// session is dead even if nobody explicitly revoked it.
    pub expires_at: OffsetDateTime,
    /// SHA-256 hex of the current refresh token. Rotated on every
    /// refresh; `None` means the session can't be refreshed. Never
    /// leaves the server — skipped on the GQL surface.
    #[graphql(skip)]
    pub refresh_token_hash: Option<String>,
    /// When the session was left waiting for its user's PIN; unset while it's
    /// open. A locked session authenticates nothing and can't refresh until the
    /// PIN opens it. Locking and unlocking change it; saving the session never
    /// does.
    pub locked_at: Option<OffsetDateTime>,
}

/// What a refresh-token hash resolves to. See
/// [`Storage::session_by_refresh_token`](crate::Storage::session_by_refresh_token).
#[derive(Debug, Clone)]
pub enum RefreshTokenLookup {
    /// The hash is the session's current refresh token.
    Current(Session),
    /// The hash was once current for a live session and has since been
    /// rotated away.
    Retired(RetiredRefreshToken),
    /// Never issued, or its session no longer exists.
    Unknown,
}

/// A refresh token its session has rotated away from.
#[derive(Debug, Clone)]
pub struct RetiredRefreshToken {
    /// The owning session as it stands now, current hash included.
    pub session: Session,
    /// When the rotation that retired this token committed.
    pub retired_at: OffsetDateTime,
    /// Whether no later rotation has happened, i.e. the session's current
    /// token directly replaced this one.
    pub latest: bool,
}

/// A long-lived programmatic credential. The key hash never leaves the
/// backend, so it isn't on this type — authentication resolves a row by
/// hash and the caller checks `revoked_at`.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct ApiKey {
    pub id: ApiKeyId,
    pub user_id: UserId,
    pub name: String,
    pub created_at: OffsetDateTime,
    /// `None` while the key is active; `Some` stamps the revocation.
    pub revoked_at: Option<OffsetDateTime>,
    pub scope: ApiKeyScope,
    /// When it last let something in, to the minute; `None` if never.
    pub last_used_at: Option<OffsetDateTime>,
}

/// What an API key opens.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ApiKeyScope {
    /// Everything its owner may do.
    #[default]
    Full,
    /// Only a music client's API (OpenSubsonic): browsing and playing
    /// music and the owner's own listening. GraphQL and every other route
    /// refuse it, so a key typed into a music app opens nothing else.
    Music,
}

impl ApiKeyScope {
    /// The stored spelling.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Music => "music",
        }
    }

    /// The scope a stored spelling names; anything unknown is the narrower
    /// [`Self::Music`].
    #[must_use]
    pub fn parse(text: &str) -> Self {
        match text {
            "full" => Self::Full,
            _ => Self::Music,
        }
    }
}

/// A pending device-linking request (Plex-PIN-style). `user_id` is
/// `None` until a signed-in user authorizes the code; past `expires_at`
/// the row is dead regardless of authorization state.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct DeviceCode {
    pub id: DeviceCodeId,
    pub code: String,
    pub user_id: Option<UserId>,
    pub client: Option<String>,
    pub device: Option<String>,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanEvent {
    pub library_id: LibraryId,
    pub started_at: OffsetDateTime,
    pub finished_at: Option<OffsetDateTime>,
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
    pub errored: u32,
}

/// The scope and change captured by the scanner's file transaction. A removal
/// keeps the original scope even after the file, edition and work are pruned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScannedMediaFileChange {
    /// The file added, updated or removed.
    pub media_file: MediaFileId,
    /// The work the file belongs to, or belonged to before the removal.
    pub work: WorkId,
    /// That work's kind.
    pub kind: WorkKind,
    /// What happened to the file.
    pub change: EventChange,
}

impl ScannedMediaFileChange {
    /// The transient copy of this committed occurrence.
    pub fn event(self, id: PluginEventId, library: LibraryId) -> DomainEvent {
        DomainEvent::MediaFileChanged {
            id,
            library,
            media_file: self.media_file,
            work: Some(self.work),
            kind: Some(self.kind),
            change: self.change,
        }
    }
}

/// Work changes from a scan. The durable store keeps the first
/// [`MAX_DURABLE_SCAN_WORK_IDS`] IDs of each list in the order supplied.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanChanges {
    /// Works the scan created.
    pub added: Vec<WorkId>,
    /// Existing works whose files the scan changed.
    pub updated: Vec<WorkId>,
    /// Works the scan pruned once their last file went.
    pub removed: Vec<WorkId>,
}

/// Cap on each work ID list in a replayable scan event. File counts stay exact.
pub const MAX_DURABLE_SCAN_WORK_IDS: usize = 128;

/// Maximum age of an event that may be offered for delivery.
pub const PLUGIN_EVENT_RETENTION: time::Duration = time::Duration::days(7);

/// Topics allowed in the outbox; transient user events have no representation here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DurableTopic {
    /// A library scan finished.
    ScanCompleted,
    /// The scanner added, updated or removed a file.
    MediaFileChanged,
}

impl DurableTopic {
    /// All replayable topics, excluding user, Photos and guest publications.
    pub const ALL: [Self; 2] = [Self::ScanCompleted, Self::MediaFileChanged];

    /// The topic's name in plugin manifests, grants and event envelopes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ScanCompleted => "scan-completed",
            Self::MediaFileChanged => "media-file-changed",
        }
    }
}

/// An outbox event's stored payload, independent of guest bindings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginEventPayload {
    /// A [`DurableTopic::ScanCompleted`] event.
    ScanCompleted {
        /// Files the scan added.
        added: u32,
        /// Files the scan updated.
        updated: u32,
        /// Files the scan removed.
        removed: u32,
        /// The works those changed, each list cut to
        /// [`MAX_DURABLE_SCAN_WORK_IDS`].
        works: ScanChanges,
    },
    /// A [`DurableTopic::MediaFileChanged`] event.
    MediaFileChanged(ScannedMediaFileChange),
}

/// The next event one plugin is to receive on a topic.
#[derive(Debug, Clone)]
pub struct PluginEventDelivery {
    /// The event's ID, the same on every attempt, for consumers to dedupe by.
    pub id: PluginEventId,
    /// The library the event happened in.
    pub library_id: LibraryId,
    /// When the event was committed, to the second.
    pub occurred_at: OffsetDateTime,
    /// What happened.
    pub payload: PluginEventPayload,
    /// Failed attempts this plugin has made at this event so far.
    pub failures: u32,
    /// The event's position in its topic; pass the delivery back to settle it.
    pub sequence: i64,
}

/// Settle a claimed occurrence after (or without) invoking the plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginEventDisposition {
    /// Acknowledge success, or skip under the configured failure policy.
    Advance,
    /// Record a failure and hold this topic at its head until `at`.
    RetryAt(OffsetDateTime),
    /// Admission failed or the plugin was unloaded; don't count it as a guest failure.
    DeferUntil(OffsetDateTime),
}

/// Append-only activity log entry. Server actions, scan
/// events, and play events all funnel through this shape.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
pub struct ActivityEntry {
    #[graphql(skip_output, derived(owned, name = "id", into = "async_graphql::ID"))]
    pub id: i64,
    pub kind: ActivityKind,
    pub actor: Option<String>,
    pub subject: Option<String>,
    pub detail: Option<String>,
    pub occurred_at: OffsetDateTime,
}

/// One row of a per-user play history page. `target_kind`
/// and `target_id` together identify the Edition or Work the play
/// attached to (split for GQL-friendliness); `data` is the full
/// `UserData` snapshot at page-read time. A viewer has one row per
/// target, so the target's id, exposed as `id`, identifies the row too.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(name = "HistoryRow", complex)]
pub struct HistoryRow {
    pub target_kind: PlayTargetKind,
    #[graphql(skip_output, derived(owned, name = "id", into = "async_graphql::ID"))]
    pub target_id: Uuid,
    pub data: UserData,
    /// Backend-minted position just after this row; passing it to
    /// `Storage::list_play_history` resumes with the next older row.
    #[graphql(skip)]
    #[serde(skip)]
    pub cursor: crate::query::PageCursor,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HistoryPage {
    pub rows: Vec<HistoryRow>,
    /// Opaque cursor for the page after this one; `None` when no
    /// older rows remain.
    pub next_cursor: Option<String>,
}

/// Canonical representation of a library scan's status. Rendered
/// as a flat GQL object with the closed [`ScanState`] enum, RFC 3339
/// timestamp strings, and an optional [`ScanSummary`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, SimpleObject)]
#[graphql(name = "LibraryScanStatus")]
pub struct LibraryScanStatus {
    pub state: ScanState,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub summary: Option<ScanSummary>,
    pub error: Option<String>,
}

/// Per-scan delta counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, SimpleObject)]
pub struct ScanSummary {
    pub added: i32,
    pub updated: i32,
    pub removed: i32,
    pub errored: i32,
}

/// Taxonomy of append-only activity log entries. The
/// GraphQL `Activity.kind` field renders this as a GQL enum
/// (`SCAN_COMPLETED`, `PLAY_PROGRESS`, …). `Custom` is the
/// catch-all for plugins that emit their own event names —
/// the GQL `From<String>` falls through to it.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug, Serialize, Deserialize)]
pub enum ActivityKind {
    ScanStarted,
    ScanCompleted,
    PlayStarted,
    PlayProgress,
    PlayCompleted,
    ItemAdded,
    ItemUpdated,
    ItemRemoved,
    LibraryCreated,
    LibraryUpdated,
    LibraryDeleted,
    /// A rotated-away refresh token was presented; its session was
    /// revoked. `actor` is the session's user, `subject` the session.
    RefreshTokenReuse,
    /// An administrator approved a device code as someone else, signing a
    /// device in for them. `actor` is the administrator, `subject` the
    /// user the device now belongs to.
    DeviceApprovedFor,
    Custom,
}

impl ActivityKind {
    /// Wire/spelling form. Storage persists the `to_string()` of this
    /// (e.g. `scan.started`) so the GQL filter on the activity query can
    /// compare against the canonical variant.
    pub fn as_str(self) -> &'static str {
        match self {
            ActivityKind::ScanStarted => "scan.started",
            ActivityKind::ScanCompleted => "scan.completed",
            ActivityKind::PlayStarted => "play.started",
            ActivityKind::PlayProgress => "play.progress",
            ActivityKind::PlayCompleted => "play.completed",
            ActivityKind::ItemAdded => "item.added",
            ActivityKind::ItemUpdated => "item.updated",
            ActivityKind::ItemRemoved => "item.removed",
            ActivityKind::LibraryCreated => "library.created",
            ActivityKind::LibraryUpdated => "library.updated",
            ActivityKind::LibraryDeleted => "library.deleted",
            ActivityKind::RefreshTokenReuse => "auth.refresh_token_reuse",
            ActivityKind::DeviceApprovedFor => "auth.device_approved_for",
            ActivityKind::Custom => "custom",
        }
    }
}

impl std::str::FromStr for ActivityKind {
    type Err = std::convert::Infallible;
    /// Parse a kind [`ActivityKind::as_str`] wrote. Anything else, such as
    /// a plugin's own kind, is [`ActivityKind::Custom`], so a stray row never
    /// breaks the activity query.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "scan.started" => ActivityKind::ScanStarted,
            "scan.completed" => ActivityKind::ScanCompleted,
            "play.started" => ActivityKind::PlayStarted,
            "play.progress" => ActivityKind::PlayProgress,
            "play.completed" => ActivityKind::PlayCompleted,
            "item.added" => ActivityKind::ItemAdded,
            "item.updated" => ActivityKind::ItemUpdated,
            "item.removed" => ActivityKind::ItemRemoved,
            "library.created" => ActivityKind::LibraryCreated,
            "library.updated" => ActivityKind::LibraryUpdated,
            "library.deleted" => ActivityKind::LibraryDeleted,
            "auth.refresh_token_reuse" => ActivityKind::RefreshTokenReuse,
            "auth.device_approved_for" => ActivityKind::DeviceApprovedFor,
            _ => ActivityKind::Custom,
        })
    }
}

/// GraphQL mirror of [`noflex_scanner::ScanStatus`]'s variant
/// tag. The full status (timestamps, summary, error message)
/// is rendered on `LibraryScanStatus` itself; this enum is
/// the closed set of legal values for the `state` field.
#[derive(Enum, Copy, Clone, Eq, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum ScanState {
    #[default]
    Idle,
    Running,
    Completed,
    /// Stopped by an administrator; what it reached is kept.
    Cancelled,
    Failed,
}

// ---- Plex-style export jobs --------------------------------------------
//
// A user kicks off an `exportJob(editionId, format=MP4)` mutation; the
// background worker (`noflex-server::download::DownloadWorker`) consumes
// the queue, runs ffmpeg, and stamps the job with `output_path` on
// completion. The user then hits `GET /download/{job_id}/file` (with
// HTTP range support) to pull the bytes for offline playback.
//
// Mirrors Plex's `/SyncJobs` endpoint.

/// Container the user asked the worker to produce. MP4 is the
/// only "fast" target — copy-remux with `+faststart` for direct
/// browser playback. MKV is allowed for users who want lossless
/// archival; it goes through the same remux path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    #[graphql(name = "MP4")]
    Mp4,
    Mkv,
}

/// Closed set of durable queue states. `CancelRequested` keeps cancellation
/// observable until the worker holding the lease has stopped its subprocess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Enum)]
#[serde(rename_all = "snake_case")]
pub enum ExportJobStatus {
    Queued,
    Running,
    CancelRequested,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct ExportJob {
    pub id: ExportJobId,
    pub user_id: UserId,
    pub edition_id: EditionId,
    pub format: ExportFormat,
    pub status: ExportJobStatus,
    /// 0.0..1.0; the worker updates this every progress tick
    /// (every ~5s) by reading ffmpeg's `time=` stderr field.
    pub progress: f32,
    /// Absolute path to the produced file. Set by the worker on
    /// successful completion; `None` while queued/running.
    pub output_path: Option<String>,
    /// Worker-stamped failure message. `None` unless status is
    /// `Failed`. Truncated stderr from the ffmpeg subprocess.
    pub error: Option<String>,
    pub created_at: OffsetDateTime,
    pub started_at: Option<OffsetDateTime>,
    pub finished_at: Option<OffsetDateTime>,
}

// ---- Collections and playlists -----------------------------------------
//
// Collections are admin-curated, library-scoped groupings of works
// ("Studio Ghibli", "Oscar Winners 2024"); membership is an explicit
// ordered list, not a saved filter. Playlists are user-owned ordered
// sequences of play targets (works or editions). Both keep their item
// lists in side tables (`collection_items` / `playlist_items`) so the
// row types here stay flat.

/// An admin-curated grouping of works within one library. The ordered
/// membership is exposed on GQL as the complex `items` field below,
/// resolved through `Storage::collection_items` — not part of this
/// row type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct Collection {
    pub id: CollectionId,
    pub library_id: LibraryId,
    pub title: String,
    pub sort_title: String,
    pub overview: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    /// The plugin that syncs this collection; unset for one an
    /// administrator curates. A plugin-owned collection's title, overview
    /// and membership are the plugin's until it is detached.
    pub plugin_id: Option<String>,
    /// The plugin's own name for the list, unique per plugin and library.
    #[graphql(skip)]
    pub plugin_key: Option<String>,
}

/// What [`Storage::sync_plugin_collection`][crate::Storage::sync_plugin_collection]
/// makes of one plugin list.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginCollectionSync {
    pub plugin_id: String,
    pub key: String,
    pub title: String,
    pub overview: Option<String>,
    /// In list order; works that no longer exist are skipped.
    pub works: Vec<WorkId>,
}

/// What removing a plugin's library data deleted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, SimpleObject)]
#[graphql(name = "PluginDataRemoval")]
pub struct PluginDataRemoval {
    /// Tag assignments the plugin had made.
    pub tag_assignments: u64,
    /// Collections it still owned. Detached ones are left alone.
    pub collections: u64,
}

/// A user-owned ordered list of play targets. Like [`Collection`], the
/// items live outside the row and surface on GQL as a complex field.
#[derive(Debug, Clone, Serialize, Deserialize, SimpleObject)]
#[graphql(complex)]
pub struct Playlist {
    pub id: PlaylistId,
    pub owner_id: UserId,
    pub title: String,
    pub overview: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
    /// A smart playlist's rules: its items are the tracks matching them for
    /// whoever reads it, found as it's read. `None` for chosen items.
    #[graphql(skip)]
    #[serde(default)]
    pub smart: Option<SmartRules>,
    /// Goes up with every change to its items: send it with
    /// `setPlaylistItems` to have the change refused if someone else's
    /// landed first.
    #[serde(default)]
    pub version: i64,
}

/// What someone may do with a playlist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, async_graphql::Enum)]
pub enum PlaylistAccess {
    /// Theirs: they rename, delete, share it and edit its rules.
    Owner,
    /// Shared with them to edit: they add, remove and reorder its items.
    Edit,
    /// Shared with them to listen.
    Listen,
}

impl PlaylistAccess {
    /// Whether this access adds, removes and reorders items.
    pub fn edits(self) -> bool {
        matches!(self, Self::Owner | Self::Edit)
    }
}

/// Someone a playlist is shared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistShare {
    pub user_id: UserId,
    pub can_edit: bool,
    pub shared_at: OffsetDateTime,
}

/// What a smart playlist holds: tracks matching `rules`, in `sort` order,
/// at most `limit` of them.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartRules {
    pub rules: crate::query::WorkRules,
    pub sort: crate::query::SortOrder,
    pub limit: Option<u32>,
}

/// The most tracks a smart playlist with a limit holds: one page of them.
pub const SMART_PLAYLIST_MAX: u32 = 500;

/// One resolved playlist entry. Exactly one of `work` / `edition` is
/// set; `kind` says which, so clients don't have to probe both.
/// Items live as bare play targets in storage; this is the hydrated
/// GQL read shape. A playlist holds a target once, so the target's id,
/// exposed as `id`, identifies the entry too.
#[derive(Debug, Clone, SimpleObject)]
pub struct PlaylistItem {
    #[graphql(skip_output, derived(owned, name = "id", into = "async_graphql::ID"))]
    pub target_id: Uuid,
    pub kind: PlayTargetKind,
    pub work: Option<Work>,
    pub edition: Option<Edition>,
}

// The complex fields pull `Arc<dyn Storage>` out of the request
// context, same as a resolver — the orphan rule forces them to live
// here rather than in `noflex-graphql`, because
// `impl ComplexObject for Collection` needs a local type.
// `pub(crate)` so other modules in this crate (e.g. `search`) can
// reuse the same wiring for their ComplexObject impls.
pub(crate) fn complex_storage<'a>(
    ctx: &'a async_graphql::Context<'a>,
) -> async_graphql::Result<&'a std::sync::Arc<dyn crate::Storage>> {
    ctx.data::<std::sync::Arc<dyn crate::Storage>>()
        .map_err(|_| async_graphql::Error::new("storage not configured"))
}

/// Batches edition → owning-work lookups for resolvers that hop from an
/// edition id to its work (e.g. `HistoryRow.work`). Missing editions are
/// absent from the result map. No access filtering: pair with
/// [`crate::search::WorkLoader`], which applies it.
pub struct EditionWorkLoader {
    storage: std::sync::Arc<dyn crate::Storage>,
}

impl EditionWorkLoader {
    pub fn new(storage: std::sync::Arc<dyn crate::Storage>) -> Self {
        Self { storage }
    }
}

impl async_graphql::dataloader::Loader<EditionId> for EditionWorkLoader {
    type Value = WorkId;
    type Error = String;

    async fn load(
        &self,
        keys: &[EditionId],
    ) -> Result<std::collections::HashMap<EditionId, WorkId>, Self::Error> {
        Ok(self
            .storage
            .get_editions(keys)
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|edition| (edition.id, edition.work_id))
            .collect())
    }
}

/// `work_id` hydrated through the request's access-filtering
/// [`crate::search::WorkLoader`]; `None` when missing or not visible.
async fn load_visible_work(
    ctx: &async_graphql::Context<'_>,
    work_id: WorkId,
) -> async_graphql::Result<Option<Work>> {
    let loader = ctx
        .data::<async_graphql::dataloader::DataLoader<crate::search::WorkLoader>>()
        .map_err(|_| async_graphql::Error::new("work loader not configured"))?;
    loader
        .load_one(crate::search::WorkLoadKey {
            work_id,
            user: crate::access::request_user(ctx)?,
            access_checked: false,
        })
        .await
        .map_err(async_graphql::Error::new)
        .map(Option::flatten)
}

#[async_graphql::ComplexObject]
impl Work {
    /// Where `overview` is quoted from, when its license asks for credit
    /// wherever it shows (an encyclopedia's article under CC BY-SA): show
    /// it under the text, linking its page. Null for an overview of the
    /// provider's own, or one an administrator wrote.
    #[graphql(complexity = 2)]
    async fn overview_source(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<noflex_core::providers::TextSource>> {
        crate::access::request_user(ctx)?;
        if self.overview.is_none() {
            return Ok(None);
        }
        complex_storage(ctx)?
            .work_overview_source(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// Who to credit for what this work shows: the provider of its metadata,
    /// then those that filled in what it left empty (fields, tags,
    /// chapters), then the providers of any artwork in use from elsewhere,
    /// then those of its ratings. A provider that asked for no credit is
    /// left out.
    #[graphql(complexity = 5)]
    async fn attributions(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<ProviderAttribution>> {
        crate::access::request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        let mut providers: Vec<String> = self.metadata_provider.iter().cloned().collect();
        let library = storage
            .get_library(self.library_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        let order = library
            .map(|library| library.config.artwork_preference)
            .unwrap_or_default();
        let images = storage
            .list_images(ImageTarget::Work(self.id), order.source_order())
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        let ratings = storage
            .work_ratings(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        let rated_by = ratings.into_iter().map(|rating| rating.provider);
        let filled_by = storage
            .work_fills(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .into_iter()
            .map(|fill| fill.provider);
        // Every provider-sourced tag is a provider's answer, the matching
        // one's or one that filled in a namespace it left empty.
        let tagged_by = storage
            .tag_assignments_for_target(TagTarget::Work(self.id))
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .into_iter()
            .filter_map(|a| a.source.strip_prefix("provider:").map(str::to_string));
        for provider in filled_by
            .chain(tagged_by)
            .chain(images.into_iter().filter_map(|image| image.provider))
            .chain(rated_by)
        {
            if !providers.contains(&provider) {
                providers.push(provider);
            }
        }
        if providers.is_empty() {
            return Ok(Vec::new());
        }
        let known = storage
            .list_provider_attributions()
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(providers
            .iter()
            .filter_map(|id| known.iter().find(|a| a.provider == *id).cloned())
            .collect())
    }

    /// What a track's tags say beyond its work: its performers, totals,
    /// ReplayGain and more. Null for anything but a track.
    async fn music_track(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::music::MusicTrack>> {
        if self.kind != WorkKind::Track {
            return Ok(None);
        }
        crate::music::MusicLoader::from_context(ctx)?
            .load_one(crate::music::MusicTrackKey(self.id))
            .await
    }

    /// What an album's tracks say of its release. Null for anything but an
    /// album.
    async fn music_album(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<crate::music::MusicAlbum>> {
        if self.kind != WorkKind::Album {
            return Ok(None);
        }
        Ok(crate::music::MusicLoader::from_context(ctx)?
            .load_one(crate::music::MusicAlbumKey(self.id))
            .await?
            .map(|album| crate::music::MusicAlbum {
                edition_keys: crate::music::edition_keys(self),
                work_id: Some(self.id),
                artist_id: self.parent_id,
                ..album
            }))
    }

    /// Other artists' albums this artist performs on, newest first. Empty
    /// for anything but an artist. `first` defaults to 20, max 100.
    #[graphql(complexity = "5 + first.unwrap_or(20).clamp(1, 100) as usize * child_complexity")]
    async fn appears_on(
        &self,
        ctx: &async_graphql::Context<'_>,
        first: Option<i32>,
    ) -> async_graphql::Result<Vec<Work>> {
        let user = crate::access::request_user(ctx)?;
        if self.kind != WorkKind::Artist {
            return Ok(Vec::new());
        }
        let limit = first.unwrap_or(20).clamp(1, 100) as u32;
        complex_storage(ctx)?
            .artist_appearances(self.id, user.user_id, limit)
            .await
            .map_err(|e| {
                tracing::error!(work = %self.id, error = %e, "artist appearances failed");
                async_graphql::Error::new("storage error")
            })
    }

    /// An artist's most played tracks, their own and those they're credited
    /// on, by everyone's plays. Empty for anything but an artist. `first`
    /// defaults to 10, max 100.
    #[graphql(complexity = "5 + first.unwrap_or(10).clamp(1, 100) as usize * child_complexity")]
    async fn top_tracks(
        &self,
        ctx: &async_graphql::Context<'_>,
        first: Option<i32>,
    ) -> async_graphql::Result<Vec<Work>> {
        let user = crate::access::request_user(ctx)?;
        if self.kind != WorkKind::Artist {
            return Ok(Vec::new());
        }
        let limit = first.unwrap_or(10).clamp(1, 100) as u32;
        complex_storage(ctx)?
            .artist_top_tracks(self.id, user.user_id, limit)
            .await
            .map_err(|e| {
                tracing::error!(work = %self.id, error = %e, "artist top tracks failed");
                async_graphql::Error::new("storage error")
            })
    }

    /// What sounds most like this track, album or artist: works of its
    /// kind in its library, nearest in sound first, as music's sonic
    /// analysis hears them, leaving out a track's other copies. Empty for
    /// anything else, and until the analysis has heard it. `first` defaults
    /// to 20, max 100.
    #[graphql(complexity = "5 + first.unwrap_or(20).clamp(1, 100) as usize * child_complexity")]
    async fn similar(
        &self,
        ctx: &async_graphql::Context<'_>,
        first: Option<i32>,
    ) -> async_graphql::Result<Vec<Work>> {
        let user = crate::access::request_user(ctx)?;
        if !matches!(
            self.kind,
            WorkKind::Track | WorkKind::Album | WorkKind::Artist
        ) {
            return Ok(Vec::new());
        }
        let limit = first.unwrap_or(20).clamp(1, 100) as u32;
        complex_storage(ctx)?
            .sonically_similar(self.id, user.user_id, limit)
            .await
            .map_err(|e| {
                tracing::error!(work = %self.id, error = %e, "similar works failed");
                async_graphql::Error::new("storage error")
            })
    }

    /// The series this book belongs to, each with the book's place in it;
    /// a series' `works` are its books, whose own places order them. Empty
    /// for anything else.
    #[graphql(complexity = 5)]
    async fn book_series(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<SeriesPlace>> {
        crate::access::request_user(ctx)?;
        let assignments = complex_storage(ctx)?
            .tag_assignments_for_target(TagTarget::Work(self.id))
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(assignments
            .into_iter()
            .filter(|a| a.tag.namespace == SERIES_TAG_NAMESPACE)
            .map(|a| SeriesPlace {
                position: a
                    .metadata
                    .0
                    .get("position")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_string),
                series: a.tag,
            })
            .collect())
    }

    /// The same book in this server's other formats or libraries: an
    /// ebook's audiobooks and an audiobook's ebooks. Found by an identifier
    /// both carry (any id of the work itself, an ISBN, an ASIN), or by the
    /// same title, subtitle aside, from the same author. Only what the caller may see; empty for anything but a
    /// book.
    #[graphql(complexity = 10)]
    async fn other_formats(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<Work>> {
        let user = crate::access::request_user(ctx)?;
        let is_book = |kind: WorkKind| matches!(kind, WorkKind::Book | WorkKind::AudioBook);
        if !is_book(self.kind) {
            return Ok(Vec::new());
        }
        let storage = complex_storage(ctx)?;
        let internal = |e: crate::StorageError| {
            tracing::error!(work = %self.id, error = %e, "other formats lookup failed");
            async_graphql::Error::new("storage error")
        };
        let mut candidates: Vec<Work> = Vec::new();
        let vocabulary = noflex_core::external_id::vocabulary(ctx);
        for id in self
            .external_ids
            .iter()
            .filter(|id| shared_book_id(vocabulary, id))
        {
            candidates.extend(storage.works_by_external_id(id).await.map_err(internal)?);
        }
        let title = book_title_key(&self.title);
        let authors: Vec<TagId> = storage
            .tag_assignments_for_target(TagTarget::Work(self.id))
            .await
            .map_err(internal)?
            .into_iter()
            .filter(|a| {
                a.tag.namespace == "person"
                    && a.metadata
                        .0
                        .get("credits")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|credits| {
                            credits.iter().any(|credit| {
                                credit.get("role").and_then(serde_json::Value::as_str)
                                    == Some("Author")
                            })
                        })
            })
            .map(|a| a.tag.id)
            .collect();
        for author in authors.into_iter().take(MAX_AUTHORS_COMPARED) {
            let page = storage
                .list_works(&crate::query::ListWorksQuery {
                    access_user_id: Some(user.user_id),
                    tag: Some(author),
                    kinds: vec![WorkKind::Book, WorkKind::AudioBook],
                    recursive: true,
                    limit: 200,
                    ..Default::default()
                })
                .await
                .map_err(internal)?;
            candidates.extend(
                page.items
                    .into_iter()
                    .filter(|work| !title.is_empty() && book_title_key(&work.title) == title),
            );
        }
        let mut found: Vec<Work> = Vec::new();
        for work in candidates {
            if work.id == self.id || !is_book(work.kind) || found.iter().any(|w| w.id == work.id) {
                continue;
            }
            if let Some(work) = crate::access::visible_work(storage.as_ref(), user, work)
                .await
                .map_err(internal)?
            {
                found.push(work);
            }
        }
        Ok(found)
    }

    /// Every source's rating of this work, on its own scale: the server's
    /// rating sources first, in their order, then the rest by source. Empty
    /// when no plugin rated it.
    #[graphql(complexity = 5)]
    async fn ratings(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<WorkRating>> {
        crate::access::request_user(ctx)?;
        complex_storage(ctx)?
            .work_ratings(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// People credited on this work, in billing order, one entry per part.
    /// Empty when no provider named any.
    #[graphql(complexity = 5)]
    async fn credits(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<Credit>> {
        crate::access::request_user(ctx)?;
        let assignments = complex_storage(ctx)?
            .tag_assignments_for_target(TagTarget::Work(self.id))
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(Credit::from_assignments(assignments))
    }

    /// This work's tags in the given namespaces (`genre`, `parental`, `studio`,
    /// …), ordered by namespace then name. A photo's places and labels are
    /// never among them.
    #[graphql(complexity = 5)]
    async fn tags(
        &self,
        ctx: &async_graphql::Context<'_>,
        namespaces: Vec<String>,
    ) -> async_graphql::Result<Vec<Tag>> {
        crate::access::request_user(ctx)?;
        let mut tags = complex_storage(ctx)?
            .tags_for_target(TagTarget::Work(self.id))
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        // A photo's places and labels are read through its own library, by
        // its owner: anyone it's shared with reaches its work too.
        tags.retain(|tag| {
            namespaces.contains(&tag.namespace)
                && !crate::photo_intelligence::PHOTO_TAG_NAMESPACES
                    .contains(&tag.namespace.as_str())
        });
        tags.sort_by(|a, b| (&a.namespace, &a.display).cmp(&(&b.namespace, &b.display)));
        Ok(tags)
    }

    /// The effective image of each kind attached to this work (posters,
    /// backdrops, logos, …) under its library's artwork preference,
    /// ordered by kind. A season or an episode with no poster of its own
    /// has the nearest one above it, its season's or its series', so a card
    /// for it is a poster like any other title's; an episode's own still is
    /// its `THUMB`.
    #[graphql(complexity = 2)]
    async fn images(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<Vec<Image>> {
        crate::access::request_user(ctx)?;
        let loader = WorkCardLoader::from_context(ctx)?;
        let mut images = loader
            .load_one(WorkImagesKey(self.id))
            .await?
            .unwrap_or_default();
        if !images.iter().any(|image| image.kind == ImageKind::Primary)
            && let Some(poster) = self.poster_above(loader).await?
        {
            let at = images.partition_point(|image| image.kind.as_str() < poster.kind.as_str());
            images.insert(at, poster);
        }
        Ok(images)
    }

    /// The requesting user's play state for this work itself (not its
    /// editions). Null when the request is unauthenticated.
    #[graphql(complexity = 2)]
    async fn user_data(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<UserData>> {
        let Ok(user) = crate::access::request_user(ctx) else {
            return Ok(None);
        };
        Ok(Some(
            WorkCardLoader::from_context(ctx)?
                .load_one(WorkUserDataKey(user.user_id, self.id))
                .await?
                .unwrap_or_default(),
        ))
    }

    /// Runtime of the work's first edition (in `editions` order), so
    /// clients can render `userData.positionMs / runtimeMs`. Null when
    /// the work has no edition or the first has no known runtime.
    #[graphql(complexity = 2)]
    async fn runtime_ms(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<i64>> {
        crate::access::request_user(ctx)?;
        WorkCardLoader::from_context(ctx)?
            .load_one(WorkRuntimeKey(self.id))
            .await
    }

    /// Provider IDs of the series this episode belongs to, which identify it
    /// across servers together with its season and episode numbers. Empty
    /// for anything but an episode. Paths and other server-local IDs never
    /// appear.
    #[graphql(complexity = 2)]
    async fn series_external_ids(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<ExternalIdView>> {
        crate::access::request_user(ctx)?;
        let series = self.load_episode_series(ctx).await?;
        Ok(series
            .map(|series| {
                ExternalIdView::list(ctx, &series.external_ids, IdSubject::Work(WorkKind::Series))
            })
            .unwrap_or_default())
    }

    /// What providers and the work's own files identify it by, in any
    /// namespace, each with its label and link. Paths and other
    /// server-local keys never appear.
    async fn external_ids(&self, ctx: &async_graphql::Context<'_>) -> Vec<ExternalIdView> {
        ExternalIdView::list(ctx, &self.external_ids, IdSubject::Work(self.kind))
    }

    /// Title of the series this season or episode belongs to, for showing it
    /// away from its series. Null for other works or when no series is found.
    #[graphql(complexity = 2)]
    async fn series_title(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        crate::access::request_user(ctx)?;
        let series = match (self.kind, self.parent_id) {
            (WorkKind::Season, Some(parent)) => load_visible_work(ctx, parent)
                .await?
                .filter(|parent| parent.kind == WorkKind::Series),
            _ => self.load_episode_series(ctx).await?,
        };
        Ok(series.map(|series| series.title))
    }

    /// The series a season or an episode belongs to, for going to it from
    /// either. An episode whose `parentId` differs from this is in a
    /// season; one filed straight under its series has the two the same.
    /// Null for anything else, or an episode with no series above it.
    #[graphql(complexity = 2)]
    async fn series_id(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<WorkId>> {
        crate::access::request_user(ctx)?;
        if self.kind == WorkKind::Season {
            return Ok(self.parent_id);
        }
        Ok(self
            .load_episode_parent(ctx)
            .await?
            .and_then(|parent| match parent.kind {
                WorkKind::Series => Some(parent.id),
                _ => parent.parent_id,
            }))
    }

    /// What the server is still doing to this newly found work; null once
    /// it has done what it can, whether or not it found a match. Read from
    /// memory, so it costs a list of cards nothing.
    #[graphql(complexity = 0)]
    async fn indexing(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> Option<crate::indexing::IndexingStage> {
        ctx.data_opt::<std::sync::Arc<crate::indexing::IndexingProgress>>()?
            .stage(self)
    }
}

/// A book's place in a series.
#[derive(Debug, Clone, SimpleObject)]
pub struct SeriesPlace {
    /// The series' tag, in the `series` namespace.
    pub series: Tag,
    /// As its source writes it (`"3"`, `"2.5"`); null when it doesn't say.
    pub position: Option<String>,
}

/// The most of a book's authors [`Work::other_formats`] looks through.
const MAX_AUTHORS_COMPARED: usize = 3;

/// Whether `id` names a book across its formats: an id of the work itself,
/// or a standard identifier a printing and a recording may share. A
/// provider's id for one edition doesn't.
fn shared_book_id(vocabulary: Option<&dyn noflex_core::Vocabulary>, id: &ExternalId) -> bool {
    id.is(noflex_core::external_id::ISBN)
        || id.is(noflex_core::external_id::ASIN)
        || noflex_core::external_id::scope_of(vocabulary, &id.namespace) == IdScope::Work
}

/// A book's title as compared across formats: lower-case letters and
/// digits, without its subtitle, bracketed notes or leading article.
fn book_title_key(title: &str) -> String {
    let mut main = String::new();
    let mut depth = 0_u32;
    for c in title.split([':', ';']).next().unwrap_or_default().chars() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            c if depth == 0 => main.extend(c.to_lowercase()),
            _ => {}
        }
    }
    let words: Vec<String> = main
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect();
    let skip = usize::from(
        matches!(words.first().map(String::as_str), Some("the" | "a" | "an")) && words.len() > 1,
    );
    words[skip..].join(" ")
}

impl Work {
    /// Unconfirmed, of a kind providers match automatically, and never
    /// matched by a provider: what the metadata sweep looks for. Ids the
    /// scanner read from a book's files don't count: they're how a provider
    /// finds it, not a match.
    pub fn awaits_identification(&self) -> bool {
        self.metadata_status == MetadataStatus::Unconfirmed
            && self.metadata_provider.is_none()
            && matches!(
                self.kind,
                WorkKind::Movie
                    | WorkKind::Series
                    | WorkKind::Season
                    | WorkKind::Episode
                    | WorkKind::Artist
                    | WorkKind::Album
                    | WorkKind::AudioBook
                    | WorkKind::Book
            )
    }

    /// The poster of a season's series, or of an episode's season, or its
    /// series' where the season has none.
    async fn poster_above(
        &self,
        loader: &async_graphql::dataloader::DataLoader<WorkCardLoader>,
    ) -> async_graphql::Result<Option<Image>> {
        if !matches!(self.kind, WorkKind::Season | WorkKind::Episode) {
            return Ok(None);
        }
        let mut above = self.parent_id;
        while let Some(id) = above {
            let images = loader.load_one(WorkImagesKey(id)).await?;
            if let Some(poster) = images
                .into_iter()
                .flatten()
                .find(|image| image.kind == ImageKind::Primary)
            {
                return Ok(Some(poster));
            }
            above = loader
                .load_one(WorkAncestorKey(id))
                .await?
                .filter(|parent| parent.kind == WorkKind::Season)
                .and_then(|season| season.parent_id);
        }
        Ok(None)
    }

    /// The immediate parent of an episode, whether it has a season or not.
    async fn load_episode_parent(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<Work>> {
        let (WorkKind::Episode, Some(parent)) = (self.kind, self.parent_id) else {
            return Ok(None);
        };
        WorkCardLoader::from_context(ctx)?
            .load_one(WorkAncestorKey(parent))
            .await
    }

    /// The batched equivalent of [`Self::series_of_episode`]; unlike `seriesId`,
    /// it follows the parent chain through two hops.
    async fn load_episode_series(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<Work>> {
        let Some(series) = self
            .load_episode_parent(ctx)
            .await?
            .and_then(|parent| parent.parent_id)
        else {
            return Ok(None);
        };
        WorkCardLoader::from_context(ctx)?
            .load_one(WorkAncestorKey(series))
            .await
    }

    /// The series above an episode, through its season. `None` for anything else.
    pub async fn series_of_episode(
        &self,
        storage: &dyn crate::Storage,
    ) -> crate::StorageResult<Option<Work>> {
        let (WorkKind::Episode, Some(season)) = (self.kind, self.parent_id) else {
            return Ok(None);
        };
        match storage
            .get_work(season)
            .await?
            .and_then(|season| season.parent_id)
        {
            Some(series) => storage.get_work(series).await,
            None => Ok(None),
        }
    }
}

#[async_graphql::ComplexObject]
impl HistoryRow {
    /// The work this row refers to — for an edition target, that
    /// edition's work. Null when it no longer exists or the viewer
    /// can't access it.
    async fn work(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<Option<Work>> {
        let work_id = match self.target_kind {
            PlayTargetKind::Work => WorkId::from_uuid(self.target_id),
            PlayTargetKind::Edition => {
                let loader = ctx
                    .data::<async_graphql::dataloader::DataLoader<EditionWorkLoader>>()
                    .map_err(|_| async_graphql::Error::new("edition loader not configured"))?;
                let Some(work_id) = loader
                    .load_one(EditionId::from_uuid(self.target_id))
                    .await
                    .map_err(async_graphql::Error::new)?
                else {
                    return Ok(None);
                };
                work_id
            }
        };
        load_visible_work(ctx, work_id).await
    }
}

#[async_graphql::ComplexObject]
impl WatchRoom {
    /// The work behind this room's edition. Null when it no longer exists or
    /// the viewer can't access it.
    async fn work(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<Option<Work>> {
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        let Some(edition) = storage
            .get_edition(self.edition_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
        else {
            return Ok(None);
        };
        let Some(work) = storage
            .get_work(edition.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
        else {
            return Ok(None);
        };
        crate::access::visible_work(storage.as_ref(), user, work)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// The edition this room is bound to. Null when the underlying work is
    /// missing or inaccessible to the viewer.
    async fn edition(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<Edition>> {
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        let Some(edition) = storage
            .get_edition(self.edition_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
        else {
            return Ok(None);
        };
        if !crate::access::user_can_access_work(storage.as_ref(), user, edition.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
        {
            return Ok(None);
        }
        Ok(Some(edition))
    }

    /// Who's in the room, host first and then in the order they joined. Only a
    /// member is told.
    #[graphql(complexity = 2)]
    async fn members(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<WatchRoomMember>> {
        let user = crate::access::request_user(ctx)?;
        let mut members = complex_storage(ctx)?
            .list_watch_room_members(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        if !members.iter().any(|member| member.user_id == user.user_id) {
            return Ok(Vec::new());
        }
        members.sort_by_key(|member| (member.user_id != self.host_user_id, member.joined_at));
        Ok(members)
    }
}

#[async_graphql::ComplexObject]
impl WatchRoomMember {
    /// Null if the account is gone.
    async fn name(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        crate::access::request_user(ctx)?;
        Ok(complex_storage(ctx)?
            .get_user(self.user_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .map(|user| user.shown_name().to_string()))
    }

    /// Their picture, as on [`User`]. Null without one, or if the account is gone.
    async fn avatar_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        crate::access::request_user(ctx)?;
        let user = complex_storage(ctx)?
            .get_user(self.user_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        match user {
            Some(user) => user.signed_avatar_url(ctx),
            None => Ok(None),
        }
    }
}

#[async_graphql::ComplexObject]
impl ExportJob {
    /// The work this was exported from. Null when it no longer exists or
    /// the viewer can't access it.
    async fn work(&self, ctx: &async_graphql::Context<'_>) -> async_graphql::Result<Option<Work>> {
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        let Some(edition) = storage
            .get_edition(self.edition_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
        else {
            return Ok(None);
        };
        let Some(work) = storage
            .get_work(edition.work_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
        else {
            return Ok(None);
        };
        crate::access::visible_work(storage.as_ref(), user, work)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }
}

#[async_graphql::ComplexObject]
impl User {
    /// What to call them: the name they've chosen, or their username.
    async fn name(&self) -> &str {
        self.shown_name()
    }

    /// Their picture, 512 pixels square, relative to this server, and a new URL
    /// when it changes. Carries a token as [`Image`]'s does, so `<img src>` works.
    /// Null without one, for clients to fall back to `name`'s initials.
    async fn avatar_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        self.signed_avatar_url(ctx)
    }

    /// Whether they may see who else is on the server when sharing
    /// (`shareDirectory`): always for an administrator, otherwise as one
    /// allowed (`updateUser(canBrowsePeople:)`).
    async fn can_browse_people(&self) -> bool {
        self.may_browse_people()
    }

    /// Libraries this user has been explicitly granted, by id.
    /// Self-serve via `viewer { libraryAccess }`; admins get the same
    /// grants joined to full rows through `userLibraryAccess`.
    async fn library_access(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<LibraryId>> {
        complex_storage(ctx)?
            .list_user_libraries(self.id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }
}

/// Where a person tag's metadata keeps what providers said of them: their
/// ids (a list of [`ExternalId`]s) and their details.
pub const PERSON_IDS_KEY: &str = "external_ids";
pub const PERSON_BIOGRAPHY_KEY: &str = "biography";
pub const PERSON_BORN_KEY: &str = "born";
pub const PERSON_DIED_KEY: &str = "died";
pub const PERSON_BIRTHPLACE_KEY: &str = "birthplace";

/// What the library keeps of a person, as providers described them. It
/// stays when those providers are gone.
#[derive(Debug, Clone, SimpleObject)]
pub struct PersonInfo {
    pub biography: Option<String>,
    /// ISO 8601: `YYYY`, `YYYY-MM` or `YYYY-MM-DD`.
    pub born: Option<String>,
    pub died: Option<String>,
    pub birthplace: Option<String>,
    /// What providers know them by, each with its label and link.
    pub external_ids: Vec<ExternalIdView>,
    /// Their photo as the library keeps it; null until one is fetched, or
    /// when no provider had one.
    pub photo: Option<Image>,
}

#[async_graphql::ComplexObject]
impl Tag {
    /// For a person, what the library keeps of them; null for any other
    /// tag.
    async fn person(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<PersonInfo>> {
        if self.namespace != "person" {
            return Ok(None);
        }
        let photo = Credit {
            person_id: self.id,
            name: self.display.clone(),
            role: None,
            character: None,
        }
        .photo(ctx)
        .await?;
        let meta = &self.metadata.0;
        let text = |key: &str| {
            meta.get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        let ids: Vec<ExternalId> = meta
            .get(PERSON_IDS_KEY)
            .and_then(serde_json::Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(|id| serde_json::from_value(id.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        Ok(Some(PersonInfo {
            biography: text(PERSON_BIOGRAPHY_KEY),
            born: text(PERSON_BORN_KEY),
            died: text(PERSON_DIED_KEY),
            birthplace: text(PERSON_BIRTHPLACE_KEY),
            external_ids: ExternalIdView::list(ctx, &ids, IdSubject::Person),
            photo,
        }))
    }

    /// Works carrying this tag (a person's filmography, a genre's
    /// members, …), newest `addedAt` first like the top-level `works`
    /// query. `first` defaults to 50, max 200.
    #[graphql(complexity = "crate::connection::cost(first, 50, 200, child_complexity)")]
    async fn works(
        &self,
        ctx: &async_graphql::Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, Work>> {
        let window = crate::connection::Window::new(first, after, 50, 200)?;
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        let resumed = window.after.is_some();
        let page = storage
            .list_works(&crate::query::ListWorksQuery {
                access_user_id: user.access_user_id(),
                tag: Some(self.id),
                recursive: true,
                limit: window.first,
                cursor: window.after,
                ..Default::default()
            })
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(crate::connection::from_item_page(page, resumed))
    }
}

#[async_graphql::ComplexObject]
impl Collection {
    /// Visible members in membership order. `first` defaults to
    /// `ITEM_PAGE_DEFAULT` (50), max `ITEM_PAGE_MAX` (100).
    #[graphql(
        complexity = "crate::connection::cost(first, crate::query::ITEM_PAGE_DEFAULT, crate::query::ITEM_PAGE_MAX, child_complexity)"
    )]
    async fn items(
        &self,
        ctx: &async_graphql::Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, Work>> {
        let window = crate::connection::Window::new(
            first,
            after,
            crate::query::ITEM_PAGE_DEFAULT,
            crate::query::ITEM_PAGE_MAX,
        )?;
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        let resumed = window.after.is_some();
        // A hidden collection returns an empty connection without examining its cursor.
        if resumed
            && !crate::access::user_can_see_library(storage.as_ref(), user, self.library_id)
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?
        {
            return Ok(crate::connection::empty());
        }
        let page = storage
            .collection_items(self.id, user, window.first, window.after)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(crate::connection::from_item_page(page, resumed))
    }
}

/// How many of a playlist's first tracks its cover is drawn from.
const COVER_TRACKS: u32 = 100;

impl Playlist {
    /// The albums of the playlist's first tracks that `user` can see, each
    /// once, in the order their tracks come: what its cover is made of.
    pub async fn cover_albums<S: crate::Storage + ?Sized>(
        &self,
        storage: &S,
        user: crate::RequestUser,
    ) -> async_graphql::Result<Vec<WorkId>> {
        let fail = |e: crate::StorageError| async_graphql::Error::new(e.to_string());
        let works: Vec<Work> = match &self.smart {
            Some(smart) => {
                self.smart_tracks(storage, user, smart, COVER_TRACKS, None)
                    .await?
                    .items
            }
            None => {
                let targets = storage
                    .playlist_items(self.id, user, COVER_TRACKS, None)
                    .await
                    .map_err(fail)?
                    .items;
                let mut ids = Vec::with_capacity(targets.len());
                let editions: Vec<EditionId> = targets
                    .iter()
                    .filter_map(|t| match t {
                        noflex_core::PlayTarget::Edition(id) => Some(*id),
                        noflex_core::PlayTarget::Work(_) => None,
                    })
                    .collect();
                let editions: std::collections::HashMap<EditionId, WorkId> = storage
                    .get_editions(&editions)
                    .await
                    .map_err(fail)?
                    .into_iter()
                    .map(|e| (e.id, e.work_id))
                    .collect();
                for target in targets {
                    match target {
                        noflex_core::PlayTarget::Work(id) => ids.push(id),
                        noflex_core::PlayTarget::Edition(id) => ids.extend(editions.get(&id)),
                    }
                }
                let mut works: std::collections::HashMap<WorkId, Work> = storage
                    .get_works(&ids)
                    .await
                    .map_err(fail)?
                    .into_iter()
                    .map(|w| (w.id, w))
                    .collect();
                ids.iter().filter_map(|id| works.remove(id)).collect()
            }
        };
        let mut albums = Vec::new();
        for work in works {
            let album = match work.kind {
                WorkKind::Track => work.parent_id,
                WorkKind::Album => Some(work.id),
                _ => None,
            };
            if let Some(album) = album
                && !albums.contains(&album)
            {
                albums.push(album);
            }
        }
        Ok(albums)
    }

    /// A page of `smart`'s tracks as `user` may see them: the rules read
    /// the owner's view of the library (their plays, favorites and
    /// ratings), and only what `user` can see is kept. With a limit, the
    /// list is one page of at most that many, whatever `first` asks.
    pub async fn smart_tracks<S: crate::Storage + ?Sized>(
        &self,
        storage: &S,
        user: crate::RequestUser,
        smart: &SmartRules,
        first: u32,
        after: Option<crate::query::PageCursor>,
    ) -> async_graphql::Result<crate::query::ItemPage<Work>> {
        let (limit, cursor) = match smart.limit {
            // A limited list is its first page and nothing more.
            Some(_) if after.is_some() => return Ok(crate::query::ItemPage::empty()),
            Some(limit) => (limit.clamp(1, SMART_PLAYLIST_MAX), None),
            None => (first, after),
        };
        let mut page = storage
            .list_works(&crate::query::ListWorksQuery {
                access_user_id: Some(user.user_id),
                kinds: vec![WorkKind::Track],
                rules: Some(smart.rules.clone()),
                viewer: Some(self.owner_id),
                recursive: true,
                sort: smart.sort,
                limit,
                cursor,
                ..Default::default()
            })
            .await
            .map_err(|e| {
                tracing::warn!(playlist = %self.id, error = %e, "smart playlist read failed");
                async_graphql::Error::new(e.to_string())
            })?;
        if smart.limit.is_some() {
            page.has_next = false;
        }
        Ok(page)
    }
}

impl Playlist {
    /// What `user` may do with it; an administrator manages anyone's as
    /// its owner would. `None` when it's neither theirs nor shared with
    /// them.
    pub async fn access_for<S: crate::Storage + ?Sized>(
        &self,
        storage: &S,
        user: crate::RequestUser,
    ) -> Result<Option<PlaylistAccess>, crate::StorageError> {
        if self.owner_id == user.user_id {
            return Ok(Some(PlaylistAccess::Owner));
        }
        let shared = storage.playlist_access(self.id, user.user_id).await?;
        Ok(if user.is_admin {
            Some(PlaylistAccess::Owner)
        } else {
            shared
        })
    }
}

/// Someone a playlist belongs to or is shared with, as others see them:
/// never their username, which signs them in.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
pub struct PlaylistPerson {
    pub id: UserId,
    pub name: String,
}

impl PlaylistPerson {
    /// `user` as others see them; `None` for a user who's gone.
    pub async fn of<S: crate::Storage + ?Sized>(
        storage: &S,
        user: UserId,
    ) -> Result<Option<Self>, crate::StorageError> {
        Ok(storage.get_user(user).await?.map(|user| Self {
            id: user.id,
            name: user.shown_name().to_string(),
        }))
    }
}

/// Someone a playlist is shared with, and how.
#[derive(Debug, Clone, PartialEq, Eq, SimpleObject)]
#[graphql(name = "PlaylistShare")]
pub struct PlaylistShareView {
    pub person: PlaylistPerson,
    /// They add, remove and reorder its items; otherwise they listen.
    pub can_edit: bool,
    pub shared_at: OffsetDateTime,
}

#[async_graphql::ComplexObject]
impl Playlist {
    /// Its items are the tracks matching rules, found as it's read.
    async fn smart(&self) -> bool {
        self.smart.is_some()
    }

    /// Whose it is.
    async fn owner(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<PlaylistPerson>> {
        crate::access::request_user(ctx)?;
        PlaylistPerson::of(complex_storage(ctx)?.as_ref(), self.owner_id)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    /// What the caller may do with it: `OWNER` for their own (and for an
    /// administrator), `EDIT` or `LISTEN` as it's shared with them.
    async fn access(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<PlaylistAccess> {
        let user = crate::access::request_user(ctx)?;
        Ok(self
            .access_for(complex_storage(ctx)?.as_ref(), user)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .unwrap_or(PlaylistAccess::Listen))
    }

    /// Who it's shared with, first shared first. Only its owner sees
    /// this; it's empty for anyone else.
    async fn shares(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Vec<PlaylistShareView>> {
        let user = crate::access::request_user(ctx)?;
        let storage = complex_storage(ctx)?;
        let fail = |e: crate::StorageError| async_graphql::Error::new(e.to_string());
        if self
            .access_for(storage.as_ref(), user)
            .await
            .map_err(fail)?
            != Some(PlaylistAccess::Owner)
        {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for share in storage.playlist_shares(self.id).await.map_err(fail)? {
            if let Some(person) = PlaylistPerson::of(storage.as_ref(), share.user_id)
                .await
                .map_err(fail)?
            {
                out.push(PlaylistShareView {
                    person,
                    can_edit: share.can_edit,
                    shared_at: share.shared_at,
                });
            }
        }
        Ok(out)
    }

    /// Its cover, relative to this server, as `Image.url` is: a mosaic of
    /// the covers of the first four albums its tracks come from, or the
    /// one album's cover when they come from fewer. Null when none of them
    /// has a cover. Changes as those albums do, and carries a token like
    /// `Image.url`'s; append `&w=` (it's square) to size it.
    async fn cover_url(
        &self,
        ctx: &async_graphql::Context<'_>,
    ) -> async_graphql::Result<Option<String>> {
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        if self
            .access_for(storage.as_ref(), user)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .is_none()
        {
            return Ok(None);
        }
        let mut covered = Vec::new();
        for album in self.cover_albums(storage.as_ref(), user).await? {
            let target = ImageTarget::Work(album);
            let order = target
                .source_order(storage.as_ref())
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?;
            if storage
                .image(target, noflex_core::ImageKind::Primary, order)
                .await
                .map_err(|e| async_graphql::Error::new(e.to_string()))?
                .is_some()
            {
                covered.push(album);
                if covered.len() == 4 {
                    break;
                }
            }
        }
        if covered.is_empty() {
            return Ok(None);
        }
        // FNV-1a of the albums drawn, so the URL moves when they do.
        let version = covered
            .iter()
            .flat_map(|album| *album.into_uuid().as_bytes())
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
            });
        let path = format!(
            "/images/playlist/{}/primary?v={:08x}",
            self.id, version as u32
        );
        let Some(signer) = ctx.data_opt::<std::sync::Arc<dyn MediaUrlSigner>>() else {
            return Ok(Some(path));
        };
        let token = signer
            .sign_playlist_cover_token(user.user_id, crate::access::caller_session(ctx), self.id)
            .map_err(async_graphql::Error::new)?;
        Ok(Some(format!("{path}&token={}", percent_encode(&token))))
    }

    /// A smart playlist's rules, sort and limit, as set; null for chosen
    /// items.
    async fn smart_rules(&self) -> Option<async_graphql::Json<SmartRules>> {
        self.smart.clone().map(async_graphql::Json)
    }

    /// Visible entries in playlist order, hydrated. `first` defaults to
    /// `ITEM_PAGE_DEFAULT` (50), max `ITEM_PAGE_MAX` (100).
    #[graphql(
        complexity = "crate::connection::cost(first, crate::query::ITEM_PAGE_DEFAULT, crate::query::ITEM_PAGE_MAX, child_complexity)"
    )]
    async fn items(
        &self,
        ctx: &async_graphql::Context<'_>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, PlaylistItem>> {
        let window = crate::connection::Window::new(
            first,
            after,
            crate::query::ITEM_PAGE_DEFAULT,
            crate::query::ITEM_PAGE_MAX,
        )?;
        let storage = complex_storage(ctx)?;
        let user = crate::access::request_user(ctx)?;
        if self
            .access_for(storage.as_ref(), user)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?
            .is_none()
        {
            return Ok(crate::connection::empty());
        }
        let resumed = window.after.is_some();
        if let Some(smart) = &self.smart {
            let page = self
                .smart_tracks(storage.as_ref(), user, smart, window.first, window.after)
                .await?;
            let cursors = page.item_cursors.into_iter().map(|cursor| cursor.0);
            let items = page.items.into_iter().map(|work| PlaylistItem {
                target_id: work.id.into_uuid(),
                kind: PlayTargetKind::Work,
                work: Some(work),
                edition: None,
            });
            return Ok(crate::connection::from_edges(
                cursors.zip(items),
                resumed,
                page.has_next,
            ));
        }
        let page = storage
            .playlist_items(self.id, user, window.first, window.after)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        let work_ids = page
            .items
            .iter()
            .filter_map(|target| match target {
                noflex_core::PlayTarget::Work(id) => Some(*id),
                noflex_core::PlayTarget::Edition(_) => None,
            })
            .collect::<Vec<_>>();
        let edition_ids = page
            .items
            .iter()
            .filter_map(|target| match target {
                noflex_core::PlayTarget::Edition(id) => Some(*id),
                noflex_core::PlayTarget::Work(_) => None,
            })
            .collect::<Vec<_>>();
        let works = storage
            .get_works(&work_ids)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        let editions = storage
            .get_editions(&edition_ids)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        let works = works
            .into_iter()
            .map(|work| (work.id, work))
            .collect::<std::collections::HashMap<_, _>>();
        let editions = editions
            .into_iter()
            .map(|edition| (edition.id, edition))
            .collect::<std::collections::HashMap<_, _>>();
        let items = page
            .items
            .into_iter()
            .map(|target| match target {
                noflex_core::PlayTarget::Work(id) => works
                    .get(&id)
                    .cloned()
                    .map(|work| PlaylistItem {
                        target_id: id.into_uuid(),
                        kind: PlayTargetKind::Work,
                        work: Some(work),
                        edition: None,
                    })
                    .ok_or_else(|| async_graphql::Error::new("playlist item disappeared")),
                noflex_core::PlayTarget::Edition(id) => editions
                    .get(&id)
                    .cloned()
                    .map(|edition| PlaylistItem {
                        target_id: id.into_uuid(),
                        kind: PlayTargetKind::Edition,
                        work: None,
                        edition: Some(edition),
                    })
                    .ok_or_else(|| async_graphql::Error::new("playlist item disappeared")),
            })
            .collect::<async_graphql::Result<Vec<_>>>()?;
        Ok(crate::connection::from_edges(
            page.item_cursors
                .into_iter()
                .map(|cursor| cursor.0)
                .zip(items),
            resumed,
            page.has_next,
        ))
    }
}

/// One admin-set dispatch priority, persisted so it survives restarts.
/// `hook`/`work_kind` are the manifest's kebab-case spellings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginOverrideRow {
    pub plugin_id: String,
    pub hook: String,
    pub work_kind: String,
    pub priority: i32,
}

/// One change to a plugin's admin-set settings, applied by
/// [`Storage::update_plugin_settings`](crate::store::Storage::update_plugin_settings).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSettingWrite {
    pub key: String,
    /// The value to keep, already checked against the plugin's schema;
    /// `None` clears it.
    pub value: Option<String>,
    /// Whether the value is a secret, which is kept apart and never listed.
    pub secret: bool,
}

#[cfg(test)]
mod variant_tests {
    use super::describe_variant;

    #[test]
    fn variant_keys_read_as_what_was_done() {
        for (key, words) in [
            (
                "copy-h264/aac2",
                "Video kept, audio converted to AAC stereo",
            ),
            ("copy-h265/copy+copy", "Repackaged, nothing re-encoded"),
            (
                "av1-720p-1556k-av1main/aac1",
                "Converted to AV1 720p with AAC mono",
            ),
            (
                "h264-1080p-8000k-high-tonemap/copy",
                "Converted to H.264 1080p SDR, audio kept",
            ),
            (
                "av1-2160p-9000k-av1main/copy+opus6",
                "Converted to AV1 2160p with OPUS 5.1",
            ),
            ("none/aac2", "Video kept, audio converted to AAC stereo"),
        ] {
            assert_eq!(describe_variant(key), words);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work(kind: WorkKind, ids: &[(&str, &str)]) -> Work {
        let now = OffsetDateTime::now_utc();
        Work {
            id: WorkId::new(),
            kind,
            parent_id: None,
            library_id: LibraryId::new(),
            title: "Mistborn".into(),
            sort_title: "mistborn".into(),
            year: None,
            release_date: None,
            overview: None,
            tagline: None,
            original_title: None,
            community_rating: None,
            external_ids: ids
                .iter()
                .map(|(namespace, value)| ExternalId::new(*namespace, *value))
                .collect(),
            index_number: None,
            index_end: None,
            parent_index: None,
            metadata_status: MetadataStatus::Unconfirmed,
            locked_fields: vec![],
            metadata_provider: None,
            scan_key: Some("fs:book:x".into()),
            added_at: now,
            updated_at: now,
        }
    }

    #[test]
    fn book_titles_compare_without_subtitles_notes_or_articles() {
        assert_eq!(book_title_key("The Hobbit"), "hobbit");
        assert_eq!(
            book_title_key("The Hobbit: or There and Back Again"),
            book_title_key("Hobbit (Unabridged)")
        );
        assert_ne!(book_title_key("Dune"), book_title_key("Dune Messiah"));
        assert_eq!(book_title_key("The"), "the");
    }

    #[test]
    fn a_books_own_identifiers_still_leave_it_to_identify() {
        let scanned = [
            ("isbn", "9780765311788"),
            ("asin", "B002UZMLXM"),
            ("gutenberg", "1342"),
        ];
        assert!(work(WorkKind::Book, &scanned).awaits_identification());
        assert!(work(WorkKind::AudioBook, &scanned).awaits_identification());
        let mut matched = work(
            WorkKind::Book,
            &[("isbn", "9780765311788"), ("examplecat", "shelf/42")],
        );
        matched.metadata_provider = Some("examplecat".into());
        matched.metadata_status = MetadataStatus::Confirmed;
        assert!(!matched.awaits_identification());
        let mut edited = work(WorkKind::Movie, &[]);
        edited.metadata_status = MetadataStatus::UserEdited;
        assert!(!edited.awaits_identification());
    }

    #[test]
    fn books_pair_by_work_ids_and_shared_standards_never_by_an_edition() {
        assert!(shared_book_id(
            None,
            &ExternalId::new("isbn", "9780765311788")
        ));
        assert!(shared_book_id(None, &ExternalId::new("examplecat", "w/1")));
        struct Editions;
        impl noflex_core::Vocabulary for Editions {
            fn namespace(&self, namespace: &str) -> Option<noflex_core::IdNamespace> {
                (namespace == "examplecat-edition").then(|| noflex_core::IdNamespace {
                    label: "Example edition".into(),
                    scope: IdScope::Edition,
                    link: None,
                    links: Default::default(),
                })
            }
            fn rating_source(&self, _: &str) -> Option<noflex_core::RatingSourceInfo> {
                None
            }
        }
        assert!(!shared_book_id(
            Some(&Editions),
            &ExternalId::new("examplecat-edition", "e/1")
        ));
    }
}
