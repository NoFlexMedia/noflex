// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, future::Future};

use async_trait::async_trait;
use noflex_core::{
    AlbumCommentId, AlbumId, ApiKeyId, CollectionId, DeviceCodeId, DeviceId, DownloadedSubtitleId,
    EditionId, EmbeddingTarget, ExportJobId, ExternalId, ImageKind, InviteId, LibraryId,
    LinkedServerId, MediaFileId, MediaRequestId, NotificationId, OptimizedVersionId,
    PhotoClusterId, PhotoDetectionId, PhotoFolderId, PhotoImportId, PlaySessionId, PlayTarget,
    PlaylistId, ProblemReportId, Segment, SegmentSource, SessionId, ShareLinkId, TagId, TagTarget,
    UserId, WatchRoomId, WorkId, WorkKind,
};
use time::OffsetDateTime;
use tokio::io::AsyncWrite;

use crate::{
    domain::{
        AccountPurge, ActivityEntry, ActivityKind, ApiKey, AudioPrints, BookGroup, ChaptersSource,
        Collection, ContentCategoryCount, Device, DeviceCode, DeviceSeriesSubscription,
        DownloadedSubtitle, Edition, EditionBook, EmbeddingEndpoint, EmbeddingModel,
        EpisodeAudioPrints, ExportFormat, ExportJob, ExportJobStatus, ExternalIdentity,
        HistoryPage, Image, ImageSource, ImageTarget, InferenceDevice, Invite, Library,
        LinkedServer, LocalEmbeddingModel, MediaFile, OptimizedVersion, OptimizedVersionStats,
        OptimizedVersionStatus, PlaySession, Playlist, PluginCollectionSync, PluginDataRemoval,
        PluginKvApply, PluginKvEntry, PluginKvOp, PluginKvScope, PluginKvUsage, PluginOverrideRow,
        PluginSettingWrite, PluginTaskPayload, PluginTaskState, PluginWebhook, ProviderTag,
        RefreshTokenLookup, ScanEvent, SegmentFetch, SeriesEpisodeEdition, ServerReset, Session,
        SmartTranscodeMark, SmartTranscodeOutcome, SmartTranscodingSettings, SourceTag, Tag,
        TagAssignment, TagMetadataMerge, TagSummary, TrickplayAsset, User, UserData,
        UserPluginSecret, UserPreference, UserRestrictions, UserStateEntry, UserStateImport,
        VideoScan, WatchRoom, WatchRoomMember, WatchRoomState, WatchedWork, Work, WorkFeatures,
    },
    error::StorageResult,
    music::{MusicAlbum, MusicTrack, TrackArtist},
    photo_edits::{EditRender, PhotoEdit, PhotoEditRecipe},
    photo_imports::{
        AttachedPhotoFolder, ImportedPhotoDetails, PhotoImport, PhotoImportArchive,
        PhotoImportState,
    },
    photo_intelligence::{
        AnalysisRecord, AnalysisSlot, ClusterCentroid, ClusterPlan, ClusteringState, DetectionKind,
        DetectionPool, DetectionVector, DuplicatePair, PendingAnalysis, PhotoCluster,
        PhotoDetection, PhotoMapPoint, PhotoPlace, PhotoSearchLists, PhotoSearchQuery,
        SlotProgress,
    },
    photo_locked::{PhotoAssetFiles, ResealedFile, SealedUnder},
    photo_saver::{Optimization, PhotoCommit, PhotoFile, PhotoImageFormat},
    photo_sharing::{
        AlbumAccess, AlbumActivity, AlbumMember, PartnerShare, PhotoAlbum, PhotoChange, PhotoScope,
        ShareLink, TrashPurge,
    },
    photo_social::{AlbumComment, AlbumLike, AlbumUnread},
    photos::{
        Derivation, NewPhotoAsset, PhotoAsset, PhotoDerivative, PhotoDerivativeKind, PhotoFidelity,
        PhotoLibrary, PhotoMonth, PhotoPolicy, PhotoUpload, PhotoUsage, UploadStart,
    },
    play_queue::{PlayQueue, QueueItem, QueueItems},
    query::{
        BookGroupsQuery, HybridQuery, ItemPage, ListTagsQuery, ListWorksQuery, Page, PageCursor,
        PlaySessionQuery, SearchFilters, TagQuery, WorkFacetValues, WorkFacetsQuery, WorkSection,
    },
    reports::{FiledReport, ProblemCategory, ProblemReport, ReportEntry, ReportFilter},
    requests::{
        MediaRequest, Notification, RequestEvent, RequestFilter, RequestPolicyOverride, TitleMatch,
        WatchlistItem,
    },
    search::{HealthReport, SearchHit, VectorHit},
};

#[derive(Debug, Clone)]
pub struct ExportJobLease {
    pub job: ExportJob,
    pub lease_token: String,
    pub attempt_count: u32,
}

#[derive(Debug, Clone)]
pub struct ExportJobCancellation {
    pub job: ExportJob,
    pub changed: bool,
}

/// The single trait every backend implements. Method shapes are operation-
/// level, not query-level: no SQL strings, no `Row`s, no dialect leaks.
///
/// `dyn Storage` is the canonical way the rest of the server consumes this.
#[async_trait]
pub trait Storage: Send + Sync + 'static {
    // ---- Lifecycle ------------------------------------------------------
    async fn migrate(&self) -> StorageResult<()>;
    async fn health(&self) -> StorageResult<HealthReport>;
    async fn backup_to(&self, writer: &mut (dyn AsyncWrite + Send + Unpin)) -> StorageResult<()>;

    // ---- Transactions ---------------------------------------------------
    /// Begin a transaction. Returned object owns its own connection.
    async fn begin(&self) -> StorageResult<Box<dyn Transaction>>;

    // ---- Works ----------------------------------------------------------
    async fn get_work(&self, id: WorkId) -> StorageResult<Option<Work>>;
    /// Fetches works in the same order as `ids`, omitting missing rows.
    async fn get_works(&self, ids: &[WorkId]) -> StorageResult<Vec<Work>> {
        let mut works = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(work) = self.get_work(*id).await? {
                works.push(work);
            }
        }
        Ok(works)
    }
    /// Keyset page of works matching `q`. A `Random` sort ignores
    /// `q.cursor` and never reports `has_next`.
    async fn list_works(&self, q: &ListWorksQuery) -> StorageResult<ItemPage<Work>>;

    /// The [`WorkSection`]s of `q`'s listing, in its order, together
    /// counting every work it lists; none for an order that isn't
    /// [`SortOrder::sectioned`]. `q.limit` and `q.cursor` are ignored.
    async fn work_sections(&self, q: &ListWorksQuery) -> StorageResult<Vec<WorkSection>>;

    /// Keyset page of the authors or series holding books `q` selects, in
    /// [`BookGroup::sort_name`] order, each with its count and first
    /// `q.samples` books. A group is a book's `person` tag credited as
    /// Author, or its `series` tag; one with none of the caller's books in
    /// scope is left out. A malformed cursor starts from the top.
    async fn list_book_groups(&self, q: &BookGroupsQuery) -> StorageResult<ItemPage<BookGroup>>;

    /// The values each [`WorkFacet`](crate::query::WorkFacet) takes among the
    /// top-level works `q` selects, for offering as filters. A facet with none is
    /// left out, as are those with no list to offer: years are offered by decade,
    /// and ratings, watch state, favorites and match status not at all.
    async fn work_facets(&self, q: &WorkFacetsQuery) -> StorageResult<Vec<WorkFacetValues>>;
    /// Inserts or replaces `work`. Its `community_rating` is written only
    /// while [`noflex_core::WorkField::CommunityRating`] is locked, as an
    /// administrator's own; otherwise the store derives it from the work's
    /// ratings (see [`Storage::replace_work_ratings`]).
    async fn upsert_work(&self, work: &Work) -> StorageResult<()>;
    async fn delete_work(&self, id: WorkId) -> StorageResult<()>;
    /// Every work carrying `id`, in any library. Matching is exact, so
    /// callers pass ids as [`ExternalId::normalized`] makes them.
    async fn works_by_external_id(&self, id: &ExternalId) -> StorageResult<Vec<Work>>;
    /// One result per title, in input order. Pick the top-level work from
    /// the first matching identity (lowest work id on a tie), then apply
    /// visibility. A hidden match is not replaced with a different work.
    async fn visible_library_works_for_titles(
        &self,
        user: UserId,
        titles: &[TitleMatch],
    ) -> StorageResult<Vec<Option<Work>>>;
    /// The work the scanner keyed `key` ([`Work::scan_key`]).
    async fn work_by_scan_key(&self, key: &str) -> StorageResult<Option<Work>>;

    // ---- Editions / Media files ----------------------------------------
    async fn editions_for_work(&self, work: WorkId) -> StorageResult<Vec<Edition>>;
    /// Runtime of each work's first edition by name. Omits works with no
    /// edition or an unknown first runtime, even if a later edition has one.
    async fn work_runtimes(&self, works: &[WorkId]) -> StorageResult<HashMap<WorkId, i64>>;
    async fn get_edition(&self, id: EditionId) -> StorageResult<Option<Edition>>;
    /// Fetches editions in the same order as `ids`, omitting missing rows.
    async fn get_editions(&self, ids: &[EditionId]) -> StorageResult<Vec<Edition>> {
        let mut editions = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(edition) = self.get_edition(*id).await? {
                editions.push(edition);
            }
        }
        Ok(editions)
    }
    /// Writes `edition`, returning the id of the stored row. When a row with
    /// `edition.id` exists it is updated in place — renames and re-parents
    /// keep the id — and `edition.id` is returned. Otherwise the edition is
    /// inserted, or merged into the row already holding its
    /// `(work_id, name)`, whose id is returned. Renaming onto a
    /// `(work_id, name)` owned by a different edition is a
    /// [`StorageError::Constraint`].
    async fn upsert_edition(&self, edition: &Edition) -> StorageResult<EditionId>;
    async fn delete_edition(&self, id: EditionId) -> StorageResult<()>;
    /// What `edition` says of itself as a book's or an audiobook's; `None`
    /// for any other edition, and for one nothing was recorded of.
    async fn edition_book(&self, edition: EditionId) -> StorageResult<Option<EditionBook>>;
    /// Record `book` as what `edition` says of itself, replacing what was.
    /// An unknown edition is a [`StorageError::Constraint`].
    async fn set_edition_book(&self, edition: EditionId, book: &EditionBook) -> StorageResult<()>;
    // ---- Music ------------------------------------------------------------
    /// What each of `albums`' tags say of its release, for those that have a
    /// record; anything but an album has none.
    async fn music_albums(&self, albums: &[WorkId]) -> StorageResult<HashMap<WorkId, MusicAlbum>>;
    /// Record `album_type` as a metadata provider's reading of `album`,
    /// unless its files tag a type of their own. Returns whether it was
    /// written; an album with no record writes nothing.
    async fn set_provider_album_type(
        &self,
        album: WorkId,
        album_type: crate::music::AlbumType,
    ) -> StorageResult<bool>;
    /// What each of `tracks`' tags say beyond its work, for those that have
    /// a record; anything but a track has none.
    async fn music_tracks(&self, tracks: &[WorkId]) -> StorageResult<HashMap<WorkId, MusicTrack>>;
    /// What online lyrics providers last answered for `track`, if they
    /// were asked.
    async fn online_lyrics(
        &self,
        track: WorkId,
    ) -> StorageResult<Option<crate::music::OnlineLyrics>>;
    /// Keep `lyrics` for its track in place of what was kept. A missing
    /// track is [`StorageError::NotFound`].
    async fn record_online_lyrics(&self, lyrics: &crate::music::OnlineLyrics) -> StorageResult<()>;
    /// Albums holding a track that credits `artist` but filed under another
    /// album artist, that `user` can see, newest first.
    async fn artist_appearances(
        &self,
        artist: WorkId,
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<Work>>;
    /// Tracks of `artist`'s albums or crediting them, that `user` can see,
    /// most played by everyone first, then by title.
    async fn artist_top_tracks(
        &self,
        artist: WorkId,
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<Work>>;
    /// The queue `id`, if `owner` owns it.
    async fn play_queue(
        &self,
        id: noflex_core::PlayQueueId,
        owner: UserId,
    ) -> StorageResult<Option<PlayQueue>>;
    /// Up to `limit` of queue `id`'s items in play order, from `offset`.
    async fn play_queue_items(
        &self,
        id: noflex_core::PlayQueueId,
        offset: u32,
        limit: u32,
    ) -> StorageResult<Vec<QueueItem>>;
    /// Write `queue`, with `items` replacing its items when given, as
    /// `queue.version + 1`, unless it's stored at a version other than
    /// `expected` (`None` for a new queue): then `None`, and nothing is
    /// written. Past the owner's newest [`KEPT_QUEUES`](crate::play_queue::KEPT_QUEUES),
    /// older queues are deleted.
    async fn save_play_queue(
        &self,
        queue: &PlayQueue,
        items: Option<&QueueItems>,
        expected: Option<i64>,
    ) -> StorageResult<Option<PlayQueue>>;
    /// Record that `owner` is `position_ms` into item `item` of queue `id`.
    /// Moving to another item is a change (the version goes up); moving
    /// within one isn't. `None` when it isn't theirs or has no such item.
    async fn set_play_queue_position(
        &self,
        id: noflex_core::PlayQueueId,
        owner: UserId,
        item: u32,
        position_ms: i64,
    ) -> StorageResult<Option<PlayQueue>>;
    /// `owner`'s queues, most recently changed first.
    async fn list_play_queues(&self, owner: UserId, limit: u32) -> StorageResult<Vec<PlayQueue>>;
    /// Delete `owner`'s queue `id`, returning it if there was one.
    async fn delete_play_queue(
        &self,
        id: noflex_core::PlayQueueId,
        owner: UserId,
    ) -> StorageResult<Option<PlayQueue>>;
    /// The tracks `user` listened to between `from` and `to`, most listened
    /// first: how many times each, and for how long in all. Only tracks
    /// still in the library count.
    async fn listened_tracks(
        &self,
        user: UserId,
        from: OffsetDateTime,
        to: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<crate::music::Listened>>;
    /// How many times everyone together has played each of `works`; a work
    /// nobody has played is absent.
    async fn play_counts(&self, works: &[WorkId]) -> StorageResult<HashMap<WorkId, u64>>;
    /// Each of `tracks`' performers in credit order; a track with none is
    /// absent.
    async fn track_artists(
        &self,
        tracks: &[WorkId],
    ) -> StorageResult<HashMap<WorkId, Vec<TrackArtist>>>;
    /// Replace `edition`'s chapters with `chapters`, from `source`, but only
    /// while what it has came from one of `replacing`: the check and the
    /// write are one, so an administrator's chapters saved meanwhile stay.
    /// Returns whether they were written; an unknown edition, or an empty
    /// `replacing`, writes nothing.
    async fn set_edition_chapters(
        &self,
        edition: EditionId,
        chapters: &[crate::domain::Chapter],
        source: ChaptersSource,
        replacing: &[ChaptersSource],
    ) -> StorageResult<bool>;

    async fn media_files_for_edition(&self, edition: EditionId) -> StorageResult<Vec<MediaFile>>;
    async fn upsert_media_file(&self, media: &MediaFile) -> StorageResult<()>;
    async fn delete_media_file(&self, id: MediaFileId) -> StorageResult<()>;
    /// Removes a media file, then prunes its empty edition and any now-empty
    /// work ancestry in one transaction. Polymorphic dependent rows for each
    /// removed target are deleted with it.
    async fn remove_media_file_and_prune(
        &self,
        id: MediaFileId,
    ) -> StorageResult<crate::domain::MediaRemoval>;
    async fn media_file_by_path(&self, path: &str) -> StorageResult<Option<MediaFile>>;
    async fn media_file_by_id(&self, id: MediaFileId) -> StorageResult<Option<MediaFile>>;

    // ---- Downloaded subtitles --------------------------------------------
    /// Keep a downloaded subtitle. One its media file already has from the
    /// same provider and handle stays, and is what's returned; otherwise
    /// it's `subtitle`. A media file that's gone is
    /// [`StorageError::NotFound`](crate::error::StorageError::NotFound).
    async fn insert_downloaded_subtitle(
        &self,
        subtitle: &DownloadedSubtitle,
    ) -> StorageResult<DownloadedSubtitle>;
    async fn get_downloaded_subtitle(
        &self,
        id: DownloadedSubtitleId,
    ) -> StorageResult<Option<DownloadedSubtitle>>;
    /// A media file's downloaded subtitles, oldest first, which is the order
    /// they follow its own tracks in.
    async fn downloaded_subtitles_for_media(
        &self,
        media: MediaFileId,
    ) -> StorageResult<Vec<DownloadedSubtitle>>;
    /// Returns what was removed, if anything was.
    async fn delete_downloaded_subtitle(
        &self,
        id: DownloadedSubtitleId,
    ) -> StorageResult<Option<DownloadedSubtitle>>;
    /// Record that it was served or burned in at `at`. A later use already
    /// recorded stands; one that's gone is no error.
    async fn touch_downloaded_subtitle(
        &self,
        id: DownloadedSubtitleId,
        at: OffsetDateTime,
    ) -> StorageResult<()>;
    /// Remove every downloaded subtitle last used before `cutoff`, returning
    /// them so their files can go too.
    async fn delete_downloaded_subtitles_unused_since(
        &self,
        cutoff: OffsetDateTime,
    ) -> StorageResult<Vec<DownloadedSubtitle>>;

    // ---- Trickplay ------------------------------------------------------
    async fn get_trickplay(&self, edition: EditionId) -> StorageResult<Option<TrickplayAsset>>;
    async fn upsert_trickplay(&self, asset: &TrickplayAsset) -> StorageResult<()>;
    async fn delete_trickplay(&self, edition: EditionId) -> StorageResult<()>;
    /// Editions whose preferred media file has no current trickplay
    /// manifest, keyset-paginated by edition id. Source mtime and size
    /// changes make an existing manifest current only after regeneration.
    async fn editions_missing_trickplay(
        &self,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Edition>>;

    // ---- Segments -------------------------------------------------------
    /// Every stored segment of `edition`, from each source that found one,
    /// in order of start. What its chapter titles name isn't stored; see
    /// [`Edition::segments_shown`].
    async fn edition_segments(&self, edition: EditionId) -> StorageResult<Vec<Segment>>;
    /// Replaces `source`'s segments of `edition` with `segments`, leaving
    /// other sources' alone. Empty clears them. A segment from 0 to 0 says
    /// the edition has none of its kind, which outranks a less trusted
    /// source finding one; it's never shown.
    ///
    /// # Errors
    /// [`StorageError::InvalidInput`] if a segment isn't from `source`, two
    /// of one kind overlap, one ends at or before its start, or a kind is
    /// said to have none and some.
    async fn replace_edition_segments(
        &self,
        edition: EditionId,
        source: SegmentSource,
        segments: &[Segment],
    ) -> StorageResult<()>;
    async fn upsert_audio_prints(&self, prints: &AudioPrints) -> StorageResult<()>;
    /// Forgets the audio prints of `edition`'s media files, so they're made
    /// again.
    async fn delete_audio_prints(&self, edition: EditionId) -> StorageResult<()>;
    /// Episode editions whose first part has no current [`AudioPrints`],
    /// keyset-paginated by edition id. A print made from another version of
    /// the file (path, size or mtime) isn't current.
    async fn editions_missing_audio_prints(
        &self,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Edition>>;
    /// Each episode of `series` whose edition's first part has current
    /// [`AudioPrints`], in viewing order (season, then episode, specials
    /// first). An episode with several editions appears once per edition.
    async fn series_audio_prints(&self, series: WorkId) -> StorageResult<Vec<EpisodeAudioPrints>>;
    /// Each episode edition of `series` with a media file, in the order of
    /// [`series_audio_prints`](Self::series_audio_prints), and whether its
    /// first part has current [`AudioPrints`].
    async fn series_episode_editions(
        &self,
        series: WorkId,
    ) -> StorageResult<Vec<SeriesEpisodeEdition>>;
    async fn upsert_video_scan(&self, scan: &VideoScan) -> StorageResult<()>;
    /// Forgets that `edition`'s media files were searched for credits, so
    /// they're searched again.
    async fn delete_video_scans(&self, edition: EditionId) -> StorageResult<()>;
    /// Movie and episode editions whose first part has no current
    /// [`VideoScan`], keyset-paginated by edition id. A scan of another
    /// version of the file (path, size or mtime) isn't current.
    async fn editions_missing_video_scans(
        &self,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Edition>>;
    /// When `edition`'s marker providers were last asked, and what came of
    /// it; `None` before they ever were.
    async fn segment_fetch(&self, edition: EditionId) -> StorageResult<Option<SegmentFetch>>;
    /// Record `fetch`, and when `segments` is given, replace the edition's
    /// [`SegmentSource::Remote`] segments with them in the same
    /// transaction. `None` keeps the remote segments it had, as a failed
    /// fetch must.
    ///
    /// # Errors
    /// [`StorageError::InvalidInput`] as for
    /// [`replace_edition_segments`](Self::replace_edition_segments).
    async fn record_segment_fetch(
        &self,
        fetch: &SegmentFetch,
        segments: Option<&[Segment]>,
    ) -> StorageResult<()>;
    /// Up to `limit` movie and episode editions with a known runtime whose
    /// marker providers were never asked, then those due again by `now`,
    /// soonest due first.
    async fn editions_due_for_segment_fetch(
        &self,
        now: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<EditionId>>;
    /// Forget every edition's segment fetch, so each is asked again; the
    /// remote segments stay until a new answer replaces them.
    async fn reset_segment_fetches(&self) -> StorageResult<u64>;

    // ---- Requests -------------------------------------------------------
    /// Inserts or replaces `request` whole. The caller holds the request's
    /// lock across its read and this write.
    async fn upsert_media_request(&self, request: &MediaRequest) -> StorageResult<()>;
    async fn get_media_request(&self, id: MediaRequestId) -> StorageResult<Option<MediaRequest>>;
    /// Newest first, keyset-paginated.
    async fn list_media_requests(
        &self,
        filter: &RequestFilter,
    ) -> StorageResult<Page<MediaRequest>>;
    /// Up to `limit` local movie IDs from a bounded sample of `user`'s newest
    /// requests. Only their own unshared requests still available and first
    /// fulfilled in `[since, now]` count. Newest fulfillment first, breaking
    /// ties by descending request ID. The caller checks access and playability.
    async fn recently_fulfilled_movie_requests(
        &self,
        user: UserId,
        since: OffsetDateTime,
        now: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<WorkId>>;
    /// Every request of `kind` that isn't final and carries any of `ids`:
    /// the open requests for that title. Empty `ids` find none.
    async fn open_media_requests(
        &self,
        kind: WorkKind,
        ids: &[ExternalId],
    ) -> StorageResult<Vec<MediaRequest>>;
    /// For each title in input order, the oldest open request the caller can
    /// see: their own, one they watch, or any if they administer the server.
    async fn first_visible_open_requests_for_titles(
        &self,
        user: crate::RequestUser,
        titles: &[TitleMatch],
    ) -> StorageResult<Vec<Option<MediaRequest>>>;
    /// Requests the reconciler should look at by `now`, soonest due first.
    async fn media_requests_due(
        &self,
        now: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<MediaRequest>>;
    /// The request mirrored from `plugin`'s `connection` as `upstream_ref`.
    async fn media_request_by_upstream(
        &self,
        plugin: &str,
        connection: &str,
        upstream_ref: &str,
    ) -> StorageResult<Option<MediaRequest>>;
    /// Requests of `kind` `user` made since `since`, rejected and cancelled
    /// ones aside: what their quota counts.
    async fn count_user_requests(
        &self,
        user: UserId,
        kind: WorkKind,
        since: OffsetDateTime,
    ) -> StorageResult<u32>;
    /// Add `user` to those who asked for `request`; false when they had.
    async fn add_request_watcher(
        &self,
        request: MediaRequestId,
        user: UserId,
    ) -> StorageResult<bool>;
    async fn request_watchers(&self, request: MediaRequestId) -> StorageResult<Vec<UserId>>;
    async fn append_request_event(&self, event: &RequestEvent) -> StorageResult<()>;
    /// Oldest first.
    async fn request_events(&self, request: MediaRequestId) -> StorageResult<Vec<RequestEvent>>;
    async fn user_request_policy(
        &self,
        user: UserId,
    ) -> StorageResult<Option<RequestPolicyOverride>>;
    /// `None` clears it, so the defaults apply again.
    async fn set_user_request_policy(
        &self,
        user: UserId,
        policy: Option<&RequestPolicyOverride>,
    ) -> StorageResult<()>;

    // ---- Problem reports ------------------------------------------------
    /// File `report`, unless an open report of the same category about the
    /// same work is there already, in which case its reporter joins that
    /// one and `report.description` goes in its thread. Either way the
    /// thread records it, in the same serial transaction as the check.
    async fn file_problem_report(&self, report: &ProblemReport) -> StorageResult<FiledReport>;
    async fn get_problem_report(&self, id: ProblemReportId)
    -> StorageResult<Option<ProblemReport>>;
    /// Newest first, keyset-paginated, and only reports on works
    /// `filter.viewer` can see.
    async fn list_problem_reports(
        &self,
        filter: &ReportFilter,
    ) -> StorageResult<Page<ProblemReport>>;
    /// The open report of `category` about `work`, if there is one.
    async fn open_problem_report(
        &self,
        work: WorkId,
        category: ProblemCategory,
    ) -> StorageResult<Option<ProblemReport>>;
    /// How many reports are open on works `viewer` can see.
    async fn count_open_problem_reports(&self, viewer: UserId) -> StorageResult<u32>;
    /// Write `report`'s new state and add `entry` to its thread together.
    /// Reopening one fails with [`crate::StorageError::Conflict`] while
    /// another report of its category about its work is open.
    async fn update_problem_report(
        &self,
        report: &ProblemReport,
        entry: &ReportEntry,
    ) -> StorageResult<()>;
    async fn append_report_entry(&self, entry: &ReportEntry) -> StorageResult<()>;
    /// Oldest first.
    async fn report_entries(&self, report: ProblemReportId) -> StorageResult<Vec<ReportEntry>>;
    /// Everyone who joined `report`, its reporter aside, in the order they
    /// did.
    async fn report_watchers(&self, report: ProblemReportId) -> StorageResult<Vec<UserId>>;

    // ---- Notifications --------------------------------------------------
    async fn insert_notification(&self, notification: &Notification) -> StorageResult<()>;
    /// Newest first, keyset-paginated.
    async fn list_notifications(
        &self,
        user: UserId,
        unread_only: bool,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Notification>>;
    async fn unread_notification_count(&self, user: UserId) -> StorageResult<u32>;
    /// Mark `ids` of `user`'s notifications read, or all of them when
    /// empty. Returns how many changed.
    async fn mark_notifications_read(
        &self,
        user: UserId,
        ids: &[NotificationId],
    ) -> StorageResult<u64>;

    // ---- Watchlist ------------------------------------------------------
    /// Inserts or replaces `item`, by its user and key.
    async fn upsert_watchlist_item(&self, item: &WatchlistItem) -> StorageResult<()>;
    /// The item on `user`'s watchlist of `kind` carrying any of `ids`.
    async fn watchlist_item_matching(
        &self,
        user: UserId,
        kind: WorkKind,
        ids: &[ExternalId],
    ) -> StorageResult<Option<WatchlistItem>>;
    /// For each title in input order, whether any of its identities match
    /// an item of the same kind on `user`'s watchlist.
    async fn watchlisted_titles(
        &self,
        user: UserId,
        titles: &[TitleMatch],
    ) -> StorageResult<Vec<bool>>;
    /// Takes `key` off `user`'s watchlist and returns what it was; `None`
    /// when it wasn't on it.
    async fn remove_watchlist_item(
        &self,
        user: UserId,
        key: &str,
    ) -> StorageResult<Option<WatchlistItem>>;
    /// Newest first.
    async fn watchlist(&self, user: UserId) -> StorageResult<Vec<WatchlistItem>>;

    // ---- Integration settings -------------------------------------------
    /// The JSON document an administrator saved under `key` (request
    /// defaults, segment settings, acquisition routes), or `None`.
    async fn integration_setting(&self, key: &str) -> StorageResult<Option<String>>;
    /// Save `value` (JSON) under `key`, replacing what was there.
    async fn set_integration_setting(&self, key: &str, value: &str) -> StorageResult<()>;

    // ---- Tags -----------------------------------------------------------
    async fn upsert_tag(&self, tag: &Tag) -> StorageResult<TagId>;
    async fn get_tag(&self, id: TagId) -> StorageResult<Option<Tag>>;
    /// Tags ordered by case-folded display name, each with its work
    /// count. Keyset-paginated; a malformed cursor is an
    /// [`StorageError::InvalidInput`], never silently ignored.
    async fn list_tags(&self, q: &ListTagsQuery) -> StorageResult<ItemPage<TagSummary>>;
    async fn tag_by_slug(&self, namespace: &str, slug: &str) -> StorageResult<Option<Tag>>;
    async fn assign_tag(
        &self,
        tag: TagId,
        target: TagTarget,
        weight: f32,
        source: &str,
    ) -> StorageResult<()> {
        self.assign_tag_with_metadata(tag, target, weight, source, &serde_json::json!({}))
            .await
    }
    /// [`Storage::assign_tag`], with what's true of the tag on this target
    /// alone: a person's role and character belong to the work, not the person.
    async fn assign_tag_with_metadata(
        &self,
        tag: TagId,
        target: TagTarget,
        weight: f32,
        source: &str,
        metadata: &serde_json::Value,
    ) -> StorageResult<()>;
    async fn unassign_tag(&self, tag: TagId, target: TagTarget) -> StorageResult<()>;
    /// In one transaction, replace what providers credited `target` with in
    /// each namespace `tags` names: remove every `provider:*`-sourced
    /// assignment there, then assign each of `tags` as `source` at weight 1,
    /// finding it by namespace and slug or creating it. An existing tag takes
    /// in the tag's metadata through `merge`. Namespaces `tags` doesn't name,
    /// and assignments from any other source, are left alone. Returns each
    /// tag's id, in `tags` order.
    ///
    /// Calls naming the same new tag at once create it once, and every call
    /// assigns that one.
    async fn replace_provider_tags(
        &self,
        target: TagTarget,
        source: &str,
        tags: &[ProviderTag],
        merge: TagMetadataMerge,
    ) -> StorageResult<Vec<TagId>>;
    async fn tags_for_target(&self, target: TagTarget) -> StorageResult<Vec<Tag>>;
    /// Assignments for a target with their weight and provenance source.
    async fn tag_assignments_for_target(
        &self,
        target: TagTarget,
    ) -> StorageResult<Vec<TagAssignment>>;
    async fn search_works_by_tags(&self, q: &TagQuery) -> StorageResult<Page<WorkId>>;

    // ---- Users / sessions ----------------------------------------------
    async fn get_user(&self, id: UserId) -> StorageResult<Option<User>>;
    async fn get_user_by_username(&self, username: &str) -> StorageResult<Option<User>>;
    async fn upsert_user(&self, user: &User) -> StorageResult<()>;
    /// Inserts `user` only if no user row exists, atomically with that
    /// check, so concurrent first-run setups admit exactly one
    /// administrator. Returns `false`, writing nothing, when any user
    /// already exists. `user` must have `is_admin` set and the `Admin`
    /// role, else [`StorageError::InvalidInput`]; a duplicate name or id
    /// cannot occur on an empty table.
    async fn create_initial_admin(&self, user: &User) -> StorageResult<bool>;
    /// Replaces the user's picture, a JPEG, and sets their
    /// [`User::avatar_updated_at`] to `at`. [`Self::upsert_user`] leaves both alone.
    async fn set_user_avatar(
        &self,
        user: UserId,
        image: &[u8],
        at: OffsetDateTime,
    ) -> StorageResult<()>;
    /// The bytes given to [`Self::set_user_avatar`]; `None` without a picture.
    async fn user_avatar(&self, user: UserId) -> StorageResult<Option<Vec<u8>>>;
    /// Whether there was a picture to remove.
    async fn delete_user_avatar(&self, user: UserId) -> StorageResult<bool>;
    async fn delete_user(&self, id: UserId) -> StorageResult<()>;
    async fn list_users(&self) -> StorageResult<Vec<User>>;

    // ---- Account deletion and server reset -----------------------------
    /// Delete `user` with everything that cascades from them, and queue an
    /// [`AccountPurge`] for what doesn't, in one transaction. Their sessions and
    /// API keys go with the row, so nothing they hold authenticates afterwards.
    /// `None`, writing nothing, when there's no such user.
    ///
    /// # Errors
    ///
    /// [`StorageError::Conflict`] when `user` is the only administrator, checked
    /// in the same transaction: only [`Self::request_server_reset`] removes them.
    async fn delete_account(
        &self,
        user: UserId,
        at: OffsetDateTime,
    ) -> StorageResult<Option<AccountPurge>>;
    /// Every purge [`Self::delete_account`] queued and
    /// [`Self::finish_account_purge`] hasn't cleared, oldest first.
    async fn pending_account_purges(&self) -> StorageResult<Vec<AccountPurge>>;
    /// Forget what the activity log says about `user`: rows about them, and
    /// their own playback and security events, go. Where they only acted on
    /// something else, as an administrator removing a title, the row stays
    /// without them. Returns how many rows changed.
    async fn forget_user_activity(&self, user: UserId) -> StorageResult<u64>;
    /// Clear `user`'s purge once it's done; a no-op without one.
    async fn finish_account_purge(&self, user: UserId) -> StorageResult<()>;
    /// Begin erasing the server, as its only administrator, `admin`, deletes
    /// their account: record `reset` for [`Self::pending_server_reset`], and
    /// revoke every session, API key, device code and invite, so nobody is
    /// signed in or can sign in meanwhile. Returns `false`, writing nothing,
    /// unless `admin` is an administrator and no other user is, checked in the
    /// same transaction.
    async fn request_server_reset(&self, admin: UserId, reset: &ServerReset)
    -> StorageResult<bool>;
    async fn pending_server_reset(&self) -> StorageResult<Option<ServerReset>>;
    /// Delete every row the server has stored, except the record of applied
    /// migrations and the pending [`ServerReset`], leaving the database as
    /// first-run setup finds it. Holds off every other query while it runs, and
    /// can be run again after being cut short.
    async fn erase_all_data(&self) -> StorageResult<()>;
    /// Clear the pending [`ServerReset`] once it's done; a no-op without one.
    async fn finish_server_reset(&self) -> StorageResult<()>;

    // ---- External identities -------------------------------------------
    async fn external_identity(
        &self,
        plugin_id: &str,
        issuer: &str,
        subject: &str,
    ) -> StorageResult<Option<ExternalIdentity>>;
    async fn list_external_identities(&self, user: UserId) -> StorageResult<Vec<ExternalIdentity>>;
    /// Links a verified provider identity to `identity.user_id`, or
    /// refreshes the profile claims of an existing link. A user holds at
    /// most one identity per plugin, and an `(plugin_id, issuer, subject)`
    /// belongs to at most one user: violating either is a
    /// [`StorageError::Conflict`]. An unknown user is a
    /// [`StorageError::Constraint`].
    async fn link_external_identity(&self, identity: &ExternalIdentity) -> StorageResult<()>;
    async fn unlink_external_identity(&self, user: UserId, plugin_id: &str) -> StorageResult<bool>;

    /// Set the hash of a user's PIN, or clear it with `None`. Clearing also
    /// opens every locked session of theirs, as nothing else could again.
    /// An unknown user is a no-op.
    async fn set_user_pin(&self, user: UserId, pin_hash: Option<&str>) -> StorageResult<()>;
    /// The hash [`Self::set_user_pin`] stored; `None` without a PIN or a user.
    async fn user_pin_hash(&self, user: UserId) -> StorageResult<Option<String>>;
    /// Let a user see who else is on the server when sharing, or stop them
    /// ([`User::browses_people`](crate::domain::User::browses_people)).
    /// Saving the user never changes it. An unknown user is a no-op.
    async fn set_user_browses_people(&self, user: UserId, allowed: bool) -> StorageResult<()>;

    async fn list_user_preferences(&self, user: UserId) -> StorageResult<Vec<UserPreference>>;
    async fn set_user_preference(&self, preference: &UserPreference) -> StorageResult<()>;
    async fn delete_user_preference(&self, user: UserId, key: &str) -> StorageResult<bool>;

    // ---- Sessions -------------------------------------------------------
    async fn create_session(&self, session: &Session) -> StorageResult<()>;
    async fn get_session(&self, id: SessionId) -> StorageResult<Option<Session>>;
    async fn list_sessions_for_user(&self, user: UserId) -> StorageResult<Vec<Session>>;
    async fn touch_session(&self, id: SessionId, at: OffsetDateTime) -> StorageResult<()>;
    async fn revoke_session(&self, id: SessionId) -> StorageResult<()>;
    /// Classify the SHA-256 hex of a presented refresh token against
    /// current and retired hashes in one consistent read. Expiry is not
    /// checked: the caller inspects `expires_at` on a hit. A session with
    /// a `None` hash matches nothing. Deleting a session (revocation,
    /// pruning, user deletion) deletes its retired hashes, which then
    /// resolve `Unknown`.
    async fn session_by_refresh_token(&self, hash: &str) -> StorageResult<RefreshTokenLookup>;
    /// Compare-and-swap rotation: when `session_id`'s current hash is
    /// `expected_hash`, atomically retire it (stamped `now`, kept until
    /// the session is deleted), install `new_hash`, and set `expires_at`
    /// and `last_seen_at`. Returns `false`, writing nothing, when another
    /// rotation or a revocation won first. A `new_hash` that is already
    /// some session's current hash is a
    /// [`StorageError::Constraint`](crate::StorageError::Constraint).
    async fn rotate_refresh_token(
        &self,
        session_id: SessionId,
        expected_hash: &str,
        new_hash: &str,
        new_expires_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> StorageResult<bool>;

    /// Leave a session waiting for its user's PIN, stamping
    /// [`Session::locked_at`] with `at`. Returns `false`, writing nothing,
    /// when the session is gone or already locked.
    async fn lock_session(&self, id: SessionId, at: OffsetDateTime) -> StorageResult<bool>;
    /// Open a locked session and forget its wrong PINs. A no-op for one
    /// that's open or gone.
    async fn unlock_session(&self, id: SessionId) -> StorageResult<()>;
    /// Count a wrong PIN against a session, returning how many it has taken
    /// since it last opened; `0` when the session is gone.
    async fn record_pin_failure(&self, id: SessionId) -> StorageResult<u32>;

    async fn grant_library_access(&self, user: UserId, library: LibraryId) -> StorageResult<()>;
    async fn revoke_library_access(&self, user: UserId, library: LibraryId) -> StorageResult<()>;
    async fn list_user_libraries(&self, user: UserId) -> StorageResult<Vec<LibraryId>>;
    /// The libraries `user` can see, in name order: their own Photos library,
    /// and every server library if they're an administrator or else the ones
    /// they've been granted. Another user's Photos library is never among
    /// them, whoever asks. An unknown user sees nothing.
    async fn visible_library_ids(&self, user: UserId) -> StorageResult<Vec<LibraryId>>;

    // ---- Photos ----------------------------------------------------------
    /// The policy an administrator set for `user`, if any; see
    /// [`PhotoPolicy::default_for`] for the one that applies without.
    async fn get_photo_policy(&self, user: UserId) -> StorageResult<Option<PhotoPolicy>>;
    /// Replace `policy.user_id`'s policy. It only gates what comes next: a
    /// library the user already has stays. An unknown user is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn set_photo_policy(&self, policy: &PhotoPolicy) -> StorageResult<()>;
    /// Create `library` as `photos.owner_id`'s own Photos library, both rows
    /// at once. `photos.library_id` must be `library.id`. A user has at most
    /// one: a second is [`StorageError::Conflict`](crate::StorageError::Conflict),
    /// and an unknown owner [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn create_photo_library(
        &self,
        library: &Library,
        photos: &PhotoLibrary,
    ) -> StorageResult<()>;
    /// `owner`'s Photos library, if they have one.
    async fn photo_library_of(&self, owner: UserId) -> StorageResult<Option<PhotoLibrary>>;
    /// The Photos library `library` is, if it's one.
    async fn get_photo_library(&self, library: LibraryId) -> StorageResult<Option<PhotoLibrary>>;
    /// Replace the settings of `photos.library_id`'s Photos library; its
    /// owner and creation time never change. An unknown library is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn update_photo_library(&self, photos: &PhotoLibrary) -> StorageResult<()>;
    /// The data key of `library`'s Photos library, as wrapped, if one has
    /// been set.
    async fn photo_library_key(&self, library: LibraryId) -> StorageResult<Option<Vec<u8>>>;
    /// Set `library`'s wrapped data key, whose check value is `key_check`
    /// ([`SealedUnder::Library`] names it by that), unless one already is,
    /// and return whichever is now stored: two callers racing to set one
    /// both get the winner's. An unknown library is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn init_photo_library_key(
        &self,
        library: LibraryId,
        wrapped: &[u8],
        key_check: &[u8; 32],
    ) -> StorageResult<Vec<u8>>;
    /// Whether anything depends on the server's Photos key: a library's
    /// data key, wrapped under it, or a Locked Folder, whose passphrase is
    /// peppered with it.
    async fn photos_key_in_use(&self) -> StorageResult<bool>;
    /// What `library` takes up: what its assets keep, and its uploads in
    /// flight.
    async fn photo_usage(&self, library: LibraryId) -> StorageResult<PhotoUsage>;
    /// Start `upload`, unless the library has its content already
    /// ([`UploadStart::Existing`]) or is uploading it
    /// ([`UploadStart::Resume`]), or it would take the library's
    /// [`photo_usage`](Self::photo_usage) past `quota_bytes`.
    ///
    /// Content the library has only as an optimized copy, its original
    /// discarded, is started anyway when the owner may keep originals: the
    /// upload [`restores`](PhotoUpload::restores) that asset, matched by
    /// checksum alone: a device's id for it can be another photo's.
    ///
    /// An upload outside the Locked Folder never matches what's in it, an
    /// asset or an upload, so it can't tell what the folder holds; it's a
    /// new asset beside the locked one. One bound for the folder matches
    /// the folder first and then the library, finding a photo out in the
    /// library as `Existing` for the caller to move in.
    async fn begin_photo_upload(
        &self,
        upload: &PhotoUpload,
        quota_bytes: Option<u64>,
    ) -> StorageResult<UploadStart>;
    async fn get_photo_upload(&self, id: MediaFileId) -> StorageResult<Option<PhotoUpload>>;
    /// Forget an upload, returning it; its reservation goes with it.
    async fn delete_photo_upload(&self, id: MediaFileId) -> StorageResult<Option<PhotoUpload>>;
    /// Uploads begun before `before`, oldest first, for abandoning.
    async fn stale_photo_uploads(&self, before: OffsetDateTime) -> StorageResult<Vec<PhotoUpload>>;
    /// Turn upload `upload` into `asset`, all at once: the upload is gone and
    /// the work, edition, media file and asset are there, or nothing
    /// changed. A missing upload is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound); content the
    /// library got meanwhile is a
    /// [`StorageError::Conflict`](crate::StorageError::Conflict).
    ///
    /// Captures that belong together are put together here:
    /// - a Live Photo's clip joins the still with its `content_id`, which
    ///   arrives first either way: a clip that came first is absorbed;
    /// - a RAW joins the JPEG or HEIC with its `file_stem` taken within two
    ///   seconds of it, the same way round;
    /// - a burst's frames go under its cover (the camera's pick, else the
    ///   earliest) as `parent_id`, so only the cover is on the timeline.
    async fn commit_photo_upload(
        &self,
        upload: MediaFileId,
        asset: &NewPhotoAsset,
    ) -> StorageResult<PhotoCommit>;
    /// Land upload `upload`, which [`restores`](PhotoUpload::restores) an
    /// asset, as that asset's original again: `file` becomes its primary
    /// upload, its optimized copy is a copy again, and it's kept as
    /// [`PhotoFidelity::Original`] when its owner may keep originals.
    /// A missing upload, or one that restores nothing, is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound); an asset
    /// that moved into or out of the Locked Folder since the upload began is
    /// [`StorageError::Conflict`](crate::StorageError::Conflict), as `file` is
    /// sealed for the side it left.
    async fn restore_photo_original(
        &self,
        upload: MediaFileId,
        file: &PhotoFile,
    ) -> StorageResult<WorkId>;
    async fn get_photo_asset(&self, work: WorkId) -> StorageResult<Option<PhotoAsset>>;
    /// The file a photo or video was uploaded as, while it's kept.
    async fn photo_original_file(&self, work: WorkId) -> StorageResult<Option<MediaFile>>;
    /// Up to `limit` photos and videos whose pictures aren't made yet,
    /// newest first.
    async fn photo_assets_to_derive(&self, limit: u32) -> StorageResult<Vec<PhotoAsset>>;
    /// Record what making `work`'s pictures, `sealed` under its key, came
    /// to, replacing any it had and queueing their files for removal.
    /// A motion clip among the parts cut out queues `work` for its copies
    /// again, as a browser needs the clip's. A `work` whose files aren't
    /// under that key any more is [`StorageError::Conflict`](crate::StorageError::Conflict).
    async fn record_photo_derivation(
        &self,
        work: WorkId,
        sealed: SealedUnder,
        derivation: &Derivation,
    ) -> StorageResult<()>;
    async fn photo_derivative(
        &self,
        work: WorkId,
        kind: PhotoDerivativeKind,
        format: PhotoImageFormat,
    ) -> StorageResult<Option<PhotoDerivative>>;
    /// Every path `works`' files and pictures are stored at, each with its
    /// work, in no particular order: what an owner's URLs are versioned by
    /// ([`photo_url_version`](crate::photo_versions::photo_url_version)).
    async fn photo_stored_paths(&self, works: &[WorkId]) -> StorageResult<Vec<(WorkId, String)>>;
    /// Keep a picture made when it was first asked for, `sealed` under its
    /// asset's key, replacing any of the same kind and format and queueing
    /// its file for removal. An asset whose files aren't under that key any
    /// more is [`StorageError::Conflict`](crate::StorageError::Conflict).
    async fn record_photo_derivative(
        &self,
        derivative: &PhotoDerivative,
        sealed: SealedUnder,
    ) -> StorageResult<()>;
    /// The months `scope` has photos in for `viewer`, newest first, with how
    /// many. A scope `viewer` can't see is empty.
    async fn photo_months(
        &self,
        viewer: UserId,
        scope: PhotoScope,
    ) -> StorageResult<Vec<PhotoMonth>>;
    /// `scope`'s photos and videos taken in `month` (`YYYY-MM`) for
    /// `viewer`, newest first.
    async fn photo_month_assets(
        &self,
        viewer: UserId,
        scope: PhotoScope,
        month: &str,
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// Which of `checksums` (SHA-256, hex) `library` already has, as an asset
    /// or as a part of one, in its Locked Folder when `locked` and out of it
    /// otherwise; a part the storage saver discarded, such as a Live Photo's
    /// clip, still counts through its copy. With `restore`, a photo kept
    /// only as its optimized copy that sending again would bring the
    /// original back to isn't had.
    async fn photo_checksums_present(
        &self,
        library: LibraryId,
        checksums: &[String],
        locked: bool,
        restore: bool,
    ) -> StorageResult<Vec<String>>;
    /// Which of `device_asset_ids` (a device's own ids for its files)
    /// `library` already has a photo for, trashed ones included, each once.
    async fn photo_device_assets_present(
        &self,
        library: LibraryId,
        device_asset_ids: &[String],
    ) -> StorageResult<Vec<String>>;
    /// Which of `checksums` (SHA-256, hex) `library` keeps right now as the
    /// exact file uploaded, outside the Locked Folder and the trash, each
    /// once, with how it's kept. Where two photos hold one, `ORIGINAL` wins.
    async fn photo_originals_held(
        &self,
        library: LibraryId,
        checksums: &[String],
    ) -> StorageResult<Vec<crate::photo_saver::PhotoHeldOriginal>>;

    // ---- Photos: encryption on disk ---------------------------------------
    /// Libraries with files kept otherwise than their setting says, uploads
    /// or imports under way that will land so, or a data key they no longer
    /// need.
    async fn photo_libraries_to_convert(&self) -> StorageResult<Vec<LibraryId>>;
    /// Up to `limit` assets of `library`, outside its Locked Folder, with a
    /// file kept otherwise than the library's setting says.
    async fn photo_assets_to_convert(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// How many of `library`'s files outside its Locked Folder there are,
    /// and how many are kept otherwise than its setting says.
    async fn photo_conversion(
        &self,
        library: LibraryId,
    ) -> StorageResult<crate::photo_encryption::PhotoConversion>;
    /// Put `work`'s files, written again `to` a form at new paths, in place
    /// of its own: `files` maps each of its paths to the new one, and every
    /// old path is queued for removal. `files` that aren't exactly its own
    /// are [`StorageError::Conflict`](crate::StorageError::Conflict), as are
    /// a `work` in the Locked Folder and a data key that isn't the one `to`
    /// names (released since).
    async fn convert_photo_asset(
        &self,
        work: WorkId,
        to: SealedUnder,
        files: &[ResealedFile],
    ) -> StorageResult<()>;
    /// Forget `library`'s data key, returning whether it did: only once the
    /// library isn't encrypted and nothing is sealed under the key, no file
    /// outside its Locked Folder and no upload or import under way.
    async fn release_photo_library_key(&self, library: LibraryId) -> StorageResult<bool>;

    // ---- Photos: locked folder and imports -------------------------------
    /// `library`'s Locked Folder key as its owner's passphrase wraps it,
    /// if they've set one up.
    async fn photo_locked_key(&self, library: LibraryId) -> StorageResult<Option<Vec<u8>>>;
    /// Set up `library`'s Locked Folder with `wrapped` as its key, whose
    /// check value is `key_check` ([`SealedUnder::Folder`] names it by
    /// that). One that's set up already is
    /// [`StorageError::Conflict`](crate::StorageError::Conflict), an unknown
    /// library [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn create_photo_locked_folder(
        &self,
        library: LibraryId,
        wrapped: &[u8],
        key_check: &[u8; 32],
        at: OffsetDateTime,
    ) -> StorageResult<()>;
    /// Replace the wrapped key of `library`'s Locked Folder, for a new
    /// passphrase over the same key. Without one it's
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn replace_photo_locked_key(
        &self,
        library: LibraryId,
        wrapped: &[u8],
        at: OffsetDateTime,
    ) -> StorageResult<()>;
    /// Delete `library`'s Locked Folder and every asset in it, queueing their
    /// files for [`photo_file_removals`](Self::photo_file_removals). Returns
    /// how many assets went.
    async fn reset_photo_locked_folder(&self, library: LibraryId) -> StorageResult<u32>;
    /// The assets in `library`'s Locked Folder, newest first.
    async fn locked_photo_assets(&self, library: LibraryId) -> StorageResult<Vec<PhotoAsset>>;
    /// Up to `limit` locked stills in `library` whose pictures aren't made,
    /// newest first. [`photo_assets_to_derive`](Self::photo_assets_to_derive)
    /// leaves them out, as only an unlocked folder's key can make them.
    async fn locked_photo_assets_to_derive(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// Every sealed file `work` keeps.
    async fn photo_asset_files(&self, work: WorkId) -> StorageResult<PhotoAssetFiles>;
    /// Move `work` into its library's Locked Folder or out of it, with its
    /// files sealed again `to` the other side's key at new paths: `files`
    /// maps each of its paths to the new one, and every old path is queued
    /// for removal. A `work` already where it's going is
    /// [`StorageError::Conflict`](crate::StorageError::Conflict), as are
    /// `files` that aren't exactly its own and a folder whose key isn't the
    /// one `to` names (reset since).
    async fn move_photo_asset(
        &self,
        work: WorkId,
        to: SealedUnder,
        files: &[ResealedFile],
    ) -> StorageResult<()>;
    /// Queue `paths` for removal from disk, for files never recorded anywhere
    /// else.
    async fn queue_photo_file_removals(&self, paths: &[String]) -> StorageResult<()>;
    /// Up to `limit` sealed files waiting to be removed, oldest first.
    async fn photo_file_removals(&self, limit: u32) -> StorageResult<Vec<String>>;
    /// Forget files that have been removed.
    async fn forget_photo_file_removals(&self, paths: &[String]) -> StorageResult<()>;
    /// The file to download `work` as: its original while it's kept, else
    /// the first file of any other edition.
    async fn photo_download_file(&self, work: WorkId) -> StorageResult<Option<MediaFile>>;
    /// Create `import` with the Takeout `archives` it reads.
    ///
    /// While it's [`Receiving`](PhotoImportState::Receiving) them, the
    /// archives' declared sizes count against the library's quota as an
    /// upload's do, and it's the library's only one receiving: another is
    /// [`StorageError::Conflict`](crate::StorageError::Conflict), and one
    /// that would take [`photo_usage`](Self::photo_usage) past
    /// `quota_bytes` is
    /// [`StorageError::InvalidInput`](crate::StorageError::InvalidInput).
    async fn create_photo_import(
        &self,
        import: &PhotoImport,
        archives: &[PhotoImportArchive],
        quota_bytes: Option<u64>,
    ) -> StorageResult<()>;
    /// Imports still receiving their archives that began before `before`,
    /// oldest first, for giving up on.
    async fn stale_photo_imports(&self, before: OffsetDateTime) -> StorageResult<Vec<PhotoImport>>;
    async fn get_photo_import(&self, import: PhotoImportId) -> StorageResult<Option<PhotoImport>>;
    /// Up to `limit` of `library`'s imports, newest first.
    async fn photo_imports(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoImport>>;
    /// Record how `import` is going: its state, counts, error and finish.
    /// A cancelled import stays cancelled, only one still receiving is
    /// queued (one queued, running or finished is left as it is), and the
    /// state returned is the one stored. An unknown import is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn update_photo_import(&self, import: &PhotoImport) -> StorageResult<PhotoImportState>;
    /// The oldest queued import, if any.
    async fn next_queued_photo_import(&self) -> StorageResult<Option<PhotoImport>>;
    /// Queue again every import a stop cut short while running.
    async fn requeue_running_photo_imports(&self) -> StorageResult<u32>;
    async fn photo_import_archives(
        &self,
        import: PhotoImportId,
    ) -> StorageResult<Vec<PhotoImportArchive>>;
    /// Record what an import knows of `work` beyond its bytes; see
    /// [`ImportedPhotoDetails`]. An album name finds the owner's album of
    /// that title, the oldest when there are several, or makes one.
    async fn record_imported_photo_details(
        &self,
        work: WorkId,
        details: &ImportedPhotoDetails,
    ) -> StorageResult<()>;
    /// Attach `folder`. The same path twice to one library is
    /// [`StorageError::Conflict`](crate::StorageError::Conflict).
    async fn attach_photo_folder(&self, folder: &AttachedPhotoFolder) -> StorageResult<()>;
    /// Detach a folder, returning it; what it imported stays.
    async fn detach_photo_folder(
        &self,
        folder: PhotoFolderId,
    ) -> StorageResult<Option<AttachedPhotoFolder>>;
    async fn get_attached_photo_folder(
        &self,
        folder: PhotoFolderId,
    ) -> StorageResult<Option<AttachedPhotoFolder>>;
    /// The folders attached to `library`, or to every library, by path.
    async fn attached_photo_folders(
        &self,
        library: Option<LibraryId>,
    ) -> StorageResult<Vec<AttachedPhotoFolder>>;

    // ---- Photos: organizing and sharing -----------------------------------
    /// Apply `change` to those of `works` in `owner`'s own library, returning
    /// them as they are now; any other photo is left alone and left out.
    /// Restoring takes only trashed photos, and nothing but restoring touches
    /// one in the trash.
    async fn change_photo_assets(
        &self,
        owner: UserId,
        works: &[WorkId],
        change: &PhotoChange,
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// Delete trashed photos for good: their rows go at once, their sealed
    /// files are queued for [`photo_file_removals`](Self::photo_file_removals).
    /// Returns the photos deleted.
    async fn purge_trashed_photos(&self, purge: &TrashPurge) -> StorageResult<Vec<WorkId>>;

    /// Create `album`, empty; its derived counts are ignored. An unknown
    /// owner is [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn create_photo_album(&self, album: &PhotoAlbum) -> StorageResult<()>;
    async fn get_photo_album(&self, album: AlbumId) -> StorageResult<Option<PhotoAlbum>>;
    /// The albums `user` owns or is a member of, most recently changed first.
    async fn photo_albums_for(&self, user: UserId) -> StorageResult<Vec<PhotoAlbum>>;
    /// Replace `album`'s title, description, cover and fidelity; the rest
    /// never changes. An unknown album is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn update_photo_album(&self, album: &PhotoAlbum) -> StorageResult<PhotoAlbum>;
    /// Delete an album, returning it as it was. Its photos stay where they
    /// are; its members and links go with it.
    async fn delete_photo_album(&self, album: AlbumId) -> StorageResult<Option<PhotoAlbum>>;
    /// `user`'s standing in `album`, or `None` when it isn't theirs to see.
    async fn photo_album_access(
        &self,
        album: AlbumId,
        user: UserId,
    ) -> StorageResult<Option<AlbumAccess>>;
    /// The picture that stands for `album`, as `viewer` may see it.
    async fn photo_album_cover(
        &self,
        album: AlbumId,
        viewer: UserId,
    ) -> StorageResult<Option<PhotoAsset>>;
    /// Add those of `works` that are in `by`'s own library and not trashed,
    /// and record that `by` added them. Returns the ones newly added. `by`
    /// is checked as it writes: the album's owner or a contributor may add;
    /// a viewer is [`StorageError::Conflict`](crate::StorageError::Conflict),
    /// anyone else, or a missing album,
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn add_photo_album_items(
        &self,
        album: AlbumId,
        by: UserId,
        works: &[WorkId],
        at: OffsetDateTime,
    ) -> StorageResult<Vec<WorkId>>;
    /// Take `works` out of `album` for `by`, checked as it writes: its owner
    /// takes out any, a contributor only those they added, a viewer none
    /// ([`StorageError::Conflict`](crate::StorageError::Conflict)), and anyone
    /// else finds no album
    /// ([`StorageError::NotFound`](crate::StorageError::NotFound)). Returns the
    /// ones taken out.
    async fn remove_photo_album_items(
        &self,
        album: AlbumId,
        by: UserId,
        works: &[WorkId],
    ) -> StorageResult<Vec<WorkId>>;
    async fn photo_album_members(&self, album: AlbumId) -> StorageResult<Vec<AlbumMember>>;
    /// Give `member.user_id` the album with `member.role`, or change their
    /// role; joining is recorded in the album's activity. The owner can't be a
    /// member ([`StorageError::Conflict`](crate::StorageError::Conflict)); an
    /// unknown album or user is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn set_photo_album_member(&self, member: &AlbumMember) -> StorageResult<AlbumMember>;
    /// Take `user` off `album`, with the photos they added, returning the
    /// membership they had. Leaving is recorded in the album's activity.
    async fn remove_photo_album_member(
        &self,
        album: AlbumId,
        user: UserId,
        at: OffsetDateTime,
    ) -> StorageResult<Option<AlbumMember>>;
    /// Up to `limit` of what happened in `album`, newest first: photos
    /// added, people coming and going, and the likes and comments
    /// [`photo_album_comments`](Self::photo_album_comments) and
    /// [`photo_album_likes`](Self::photo_album_likes) would show.
    async fn photo_album_activity(
        &self,
        album: AlbumId,
        limit: u32,
    ) -> StorageResult<Vec<AlbumActivity>>;

    // ---- Album likes and comments --------------------------------------
    /// Like `album` as a whole (`work` `None`) or a photo in it as `user`, or
    /// take the like back. Only its owner and members like, and only a photo
    /// it shows now: anything else is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound). Liking twice
    /// changes nothing.
    async fn set_photo_album_like(
        &self,
        album: AlbumId,
        work: Option<WorkId>,
        user: UserId,
        liked: bool,
        at: OffsetDateTime,
    ) -> StorageResult<()>;
    /// Who likes `album` or `work` in it, longest-standing first, as `viewer`
    /// may see: nobody for anyone but its owner and members, or for a photo
    /// it doesn't show now. A like counts only while its author is in it.
    async fn photo_album_likes(
        &self,
        album: AlbumId,
        work: Option<WorkId>,
        viewer: UserId,
    ) -> StorageResult<Vec<AlbumLike>>;
    /// Add `comment` by its author, under the same rule as a like. Its
    /// derived fields are ignored; returns it as read back.
    async fn add_photo_album_comment(&self, comment: &AlbumComment) -> StorageResult<AlbumComment>;
    /// The newest `limit` comments on `album` or `work` in it, oldest first,
    /// as `viewer` may see, under the rule for likes; a comment by someone
    /// who has left stays, marked `former_member`.
    async fn photo_album_comments(
        &self,
        album: AlbumId,
        work: Option<WorkId>,
        viewer: UserId,
        limit: u32,
    ) -> StorageResult<Vec<AlbumComment>>;
    /// Delete a comment as `by`, returning it: its author and the album's
    /// owner may, anyone else gets
    /// [`StorageError::Conflict`](crate::StorageError::Conflict). `None` for a
    /// comment `by` can't see.
    async fn delete_photo_album_comment(
        &self,
        comment: AlbumCommentId,
        by: UserId,
    ) -> StorageResult<Option<AlbumComment>>;
    /// Note that `user` looked at `album` at `at`; for anyone not its owner or
    /// a member, nothing.
    async fn mark_photo_album_seen(
        &self,
        album: AlbumId,
        user: UserId,
        at: OffsetDateTime,
    ) -> StorageResult<()>;
    /// What's new in `album` for `user` since they last looked; `None` when it
    /// isn't theirs to see.
    async fn photo_album_unread(
        &self,
        album: AlbumId,
        user: UserId,
    ) -> StorageResult<Option<AlbumUnread>> {
        Ok(self
            .photo_albums_unread(user, &[album])
            .await?
            .remove(&album))
    }
    /// Unread activity for albums the viewer owns or has joined. Missing
    /// or inaccessible albums are absent; a readable album may have zero.
    async fn photo_albums_unread(
        &self,
        user: UserId,
        albums: &[AlbumId],
    ) -> StorageResult<HashMap<AlbumId, AlbumUnread>>;
    /// Whether `link` shows its album's comments. Only an album's link can;
    /// for another, turning it on is
    /// [`StorageError::InvalidInput`](crate::StorageError::InvalidInput).
    async fn set_share_link_comments(&self, link: ShareLinkId, show: bool) -> StorageResult<()>;
    /// Whether `link` shows its album's comments.
    async fn share_link_shows_comments(&self, link: ShareLinkId) -> StorageResult<bool>;
    /// The newest `limit` comments `link` shows, oldest first: none unless it
    /// shows comments, else those on its album and on the photos it shows now.
    async fn share_link_comments(
        &self,
        link: ShareLinkId,
        limit: u32,
    ) -> StorageResult<Vec<AlbumComment>>;

    /// Share `share.owner_id`'s library with `share.partner_id`, replacing
    /// whatever the owner shared before; a new partner starts without it in
    /// their timeline. Sharing with oneself is
    /// [`StorageError::InvalidInput`](crate::StorageError::InvalidInput), an
    /// unknown user [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn set_partner_share(&self, share: &PartnerShare) -> StorageResult<PartnerShare>;
    /// Limit what `owner` shares with `partner` to `people`, or with none to
    /// the whole library again, returning the share as it now stands. Applies
    /// only while `owner` still shares with `partner`, so a change made from
    /// a stale read never brings back a share stopped or replaced meanwhile.
    async fn set_partner_share_people(
        &self,
        owner: UserId,
        partner: UserId,
        people: &[PhotoClusterId],
    ) -> StorageResult<Option<PartnerShare>>;
    /// What `owner` shares, if anything.
    async fn partner_share_of(&self, owner: UserId) -> StorageResult<Option<PartnerShare>>;
    /// What partners share with `partner`.
    async fn partner_shares_to(&self, partner: UserId) -> StorageResult<Vec<PartnerShare>>;
    /// Stop `owner` sharing with `partner`, returning what they shared.
    async fn delete_partner_share(
        &self,
        owner: UserId,
        partner: UserId,
    ) -> StorageResult<Option<PartnerShare>>;
    /// The partner's choice of whether `owner`'s photos join their timeline.
    async fn set_partner_share_in_timeline(
        &self,
        owner: UserId,
        partner: UserId,
        in_timeline: bool,
    ) -> StorageResult<Option<PartnerShare>>;

    /// Create `link`, showing its album or those of `works` in its owner's
    /// library. Its derived count is ignored.
    async fn create_share_link(&self, link: &ShareLink, works: &[WorkId]) -> StorageResult<()>;
    async fn get_share_link(&self, link: ShareLinkId) -> StorageResult<Option<ShareLink>>;
    /// `owner`'s links, newest first.
    async fn share_links_of(&self, owner: UserId) -> StorageResult<Vec<ShareLink>>;
    /// Replace `link`'s expiry and whether it allows downloads; the rest never
    /// changes. An unknown link is
    /// [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn update_share_link(&self, link: &ShareLink) -> StorageResult<ShareLink>;
    /// Delete a link, which stops it opening, returning it as it was.
    async fn delete_share_link(&self, link: ShareLinkId) -> StorageResult<Option<ShareLink>>;
    /// What `link` shows now: its owner's photos in it that aren't trashed,
    /// newest first. Expiry is the caller's to check.
    async fn share_link_assets(&self, link: ShareLinkId) -> StorageResult<Vec<PhotoAsset>>;
    /// `work`, if `link` shows it now.
    async fn share_link_asset(
        &self,
        link: ShareLinkId,
        work: WorkId,
    ) -> StorageResult<Option<PhotoAsset>>;

    // ---- Photos: storage saver and multi-frame captures -----------------
    /// Every file `work` is kept as, primary first.
    async fn photo_files(&self, work: WorkId) -> StorageResult<Vec<PhotoFile>>;
    /// Add `file` to its work, as a new media file of its original edition.
    async fn add_photo_file(&self, file: &PhotoFile) -> StorageResult<()>;
    /// The frames of the burst `cover` is the cover of: the cover, then the
    /// rest in the order they were taken.
    async fn photo_burst(&self, cover: WorkId) -> StorageResult<Vec<PhotoAsset>>;
    /// Set how `works` in `library` are kept on their own (`None` leaves it
    /// to their rules), returning them as they now are. Others are skipped.
    ///
    /// How an asset is kept is the first of its own fidelity, its albums'
    /// rule, its device folder's rule (the upload's hint) and its library's
    /// default; [`PhotoFidelity::Optimized`] whatever they say when its owner
    /// may not keep originals. An asset that comes to be optimized while its
    /// original is kept has it discarded at `discard_at`, unless it already
    /// had a date; one that comes to be kept as original keeps its original.
    async fn set_photo_fidelity(
        &self,
        library: LibraryId,
        works: &[WorkId],
        fidelity: Option<PhotoFidelity>,
        discard_at: OffsetDateTime,
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// Resolve again how every asset in `library` is kept, after a rule above
    /// them changed, as [`set_photo_fidelity`](Self::set_photo_fidelity) says.
    async fn refresh_photo_fidelity(
        &self,
        library: LibraryId,
        discard_at: OffsetDateTime,
    ) -> StorageResult<()>;
    /// Up to `limit` assets whose optimized copies are wanted and not yet
    /// made, newest first: every video and motion clip, uploaded or cut
    /// out of its still, for playing, and stills kept optimized. A locked asset only from `open_locked`, the libraries
    /// whose Locked Folder is open, as its files' key is out of reach
    /// otherwise.
    async fn photo_assets_to_optimize(
        &self,
        limit: u32,
        open_locked: &[LibraryId],
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// Record what making `work`'s optimized copies, `sealed` under its key,
    /// came to. A `work` whose files aren't under that key any more is
    /// [`StorageError::Conflict`](crate::StorageError::Conflict).
    async fn record_photo_optimization(
        &self,
        work: WorkId,
        sealed: SealedUnder,
        optimization: &Optimization,
    ) -> StorageResult<()>;
    /// Mark the optimized copy `file` as decoded and matching its original.
    async fn mark_photo_file_verified(&self, file: MediaFileId) -> StorageResult<()>;
    /// Keep what ffprobe said of the photo video `file` as its `probe_json`:
    /// the transcoder's report of its streams, with the RFC 6381 `codecs` a
    /// browser is asked about. Nothing happens when `file` is gone.
    async fn record_photo_file_probe(
        &self,
        file: MediaFileId,
        probe: &serde_json::Value,
    ) -> StorageResult<()>;
    /// Why the storage saver kept `work`'s still as its original, as its
    /// last [`record_photo_optimization`](Self::record_photo_optimization)
    /// said; `None` when it made a copy or hasn't looked yet.
    async fn photo_kept_original(
        &self,
        work: WorkId,
    ) -> StorageResult<Option<crate::PhotoKeptReason>>;
    /// Up to `limit` optimized assets whose grace period ended by `now` and
    /// that still keep an upload with an optimized copy; a locked one only
    /// from `open_locked`, as for
    /// [`photo_assets_to_optimize`](Self::photo_assets_to_optimize).
    async fn photo_originals_due(
        &self,
        now: OffsetDateTime,
        limit: u32,
        open_locked: &[LibraryId],
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// Discard `work`'s uploads that have a verified optimized copy, if it's
    /// still optimized and its grace period ended by `now`, returning the
    /// files gone for the caller to delete; they're queued for
    /// [`photo_file_removals`](Self::photo_file_removals) too. Copies made
    /// from them become what's kept, and count in their place.
    async fn discard_photo_originals(
        &self,
        work: WorkId,
        now: OffsetDateTime,
    ) -> StorageResult<Vec<PhotoFile>>;

    // ---- Photos: edits and memories ----------------------------------------
    /// Save `recipe` as `work`'s edit, replacing any, and return it. A
    /// still's waits for its picture to be made
    /// ([`PhotoEditState::Pending`](crate::PhotoEditState::Pending)), the
    /// one made before showing meanwhile; a video's applies as it plays. An
    /// unknown asset is [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn save_photo_edit(
        &self,
        work: WorkId,
        recipe: &PhotoEditRecipe,
        at: OffsetDateTime,
    ) -> StorageResult<PhotoEdit>;
    async fn get_photo_edit(&self, work: WorkId) -> StorageResult<Option<PhotoEdit>>;
    /// Drop `work`'s edit and its Edited edition, returning the edit; `None`
    /// when it had none. The edition's files and pictures are queued for
    /// removal with it.
    async fn revert_photo_edit(&self, work: WorkId) -> StorageResult<Option<PhotoEdit>>;
    /// Up to `limit` stills' edits waiting for their picture, oldest first:
    /// of photos outside any Locked Folder, or with `locked_in`, of the
    /// photos in that library's Locked Folder.
    async fn photo_edits_to_render(
        &self,
        limit: u32,
        locked_in: Option<LibraryId>,
    ) -> StorageResult<Vec<PhotoEdit>>;
    /// Record what rendering save `revision` of `work`'s edit, `sealed`
    /// under its key, came to, replacing the Edited edition it had, whose
    /// files and pictures are queued for removal. Returns `false`, writing
    /// nothing, when the edit has been saved again or reverted since, or
    /// the photo's files aren't under that key any more.
    async fn record_photo_edit_render(
        &self,
        work: WorkId,
        revision: i64,
        sealed: SealedUnder,
        render: &EditRender,
    ) -> StorageResult<bool>;
    /// `library`'s own timeline taken within any of `ranges` (UTC, start
    /// inclusive, end exclusive), oldest first: neither archived, trashed,
    /// locked nor a burst's frame behind its cover.
    async fn photo_timeline_between(
        &self,
        library: LibraryId,
        ranges: &[(OffsetDateTime, OffsetDateTime)],
    ) -> StorageResult<Vec<PhotoAsset>>;
    /// Hide memory `key` in `library`. Hidden memories older than `forget_before`
    /// are forgotten at the same time.
    async fn dismiss_photo_memory(
        &self,
        library: LibraryId,
        key: &str,
        at: OffsetDateTime,
        forget_before: OffsetDateTime,
    ) -> StorageResult<()>;
    /// The keys of the memories `library`'s owner has hidden.
    async fn dismissed_photo_memories(&self, library: LibraryId) -> StorageResult<Vec<String>>;

    // ---- Photos: location sharing and export ----------------------------
    // An album's members and a partner see where its owner's photos were
    // taken only when the owner turned that on; the owner always does.
    /// Whether `album`'s members see where its photos were taken; false for
    /// an album that doesn't exist.
    async fn photo_album_shares_location(&self, album: AlbumId) -> StorageResult<bool>;
    /// Set whether `album`'s members see where its photos were taken. An
    /// unknown album is [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn set_photo_album_shares_location(
        &self,
        album: AlbumId,
        share: bool,
    ) -> StorageResult<()>;
    /// Whether `owner`'s partner sees where their photos were taken; false
    /// when they share with no one.
    async fn partner_share_shows_location(&self, owner: UserId) -> StorageResult<bool>;
    /// Set whether `owner`'s partner sees where their photos were taken,
    /// returning the share as it now stands; `None`, changing nothing, unless
    /// `owner` shares with `partner`. Sharing with a new partner starts
    /// without it.
    async fn set_partner_share_location(
        &self,
        owner: UserId,
        partner: UserId,
        share: bool,
    ) -> StorageResult<Option<PartnerShare>>;
    /// Whether `viewer` may see where `work` was taken, in its details and in
    /// its files' bytes: its owner always, anyone else only through an album
    /// or a partner share that shows location and grants them the photo.
    async fn photo_location_shown(&self, viewer: UserId, work: WorkId) -> StorageResult<bool>;
    /// Every photo and video of `library` but trashed and locked ones, burst
    /// frames and archived ones included, oldest first.
    async fn photo_library_assets(&self, library: LibraryId) -> StorageResult<Vec<PhotoAsset>>;
    /// The albums `owner` owns, oldest first, each with the photos of
    /// `owner`'s own it holds, as they were added.
    async fn photo_own_album_items(
        &self,
        owner: UserId,
    ) -> StorageResult<Vec<(AlbumId, Vec<WorkId>)>>;

    // ---- Photos: analysis ------------------------------------------------
    // Everything here belongs to one library and is read through it.
    /// Up to `limit` stills with a preview that `slots` haven't all analysed
    /// with their current model, most recently uploaded first, from just
    /// after `after` when it's given, so a pass can step past those it's
    /// putting off. Trashed photos wait until they're restored.
    async fn photo_analysis_pending(
        &self,
        slots: &[AnalysisSlot],
        limit: u32,
        after: Option<WorkId>,
    ) -> StorageResult<Vec<PendingAnalysis>>;

    /// How far each of `slots` has got through `library`'s stills, in the
    /// order given, counting what [`photo_analysis_pending`] would pick up.
    ///
    /// [`photo_analysis_pending`]: Self::photo_analysis_pending
    async fn photo_analysis_progress(
        &self,
        library: LibraryId,
        slots: &[AnalysisSlot],
    ) -> StorageResult<Vec<SlotProgress>>;

    /// Write what a pass over `record.work_id` found, all at once. A photo
    /// that's gone is [`StorageError::NotFound`](crate::StorageError::NotFound).
    async fn record_photo_analysis(&self, record: &AnalysisRecord) -> StorageResult<()>;

    /// Drop vectors whose photo or detection is gone, returning how many.
    async fn prune_photo_vectors(&self) -> StorageResult<u64>;

    /// Photos in `library`, trashed ones aside, nearest `vector` under
    /// `namespace` first, with their cosine similarity.
    async fn photo_nearest(
        &self,
        library: LibraryId,
        namespace: &str,
        vector: &[f32],
        limit: u32,
    ) -> StorageResult<Vec<(WorkId, f32)>>;

    /// The ranked lists `query` finds in `library`, for fusing.
    async fn photo_search_lists(
        &self,
        library: LibraryId,
        query: &PhotoSearchQuery,
    ) -> StorageResult<PhotoSearchLists>;

    /// `ids` that are photos in `library`, in the order given; the others,
    /// and trashed and locked ones, are left out.
    async fn photo_assets_in(
        &self,
        library: LibraryId,
        ids: &[WorkId],
    ) -> StorageResult<Vec<PhotoAsset>>;

    /// Every detection of `kind` in `library` with its vector under
    /// `namespace`, for clustering. Trashed photos' are left out.
    async fn photo_detection_vectors(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<DetectionVector>>;

    /// Libraries with detections of `kind` no clustering pass has
    /// considered yet ([`DetectionPool::New`]).
    async fn photo_libraries_unclustered(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<LibraryId>>;

    /// Up to `limit` of `library`'s detections of `kind` in `pool`, with
    /// their vectors under `namespace`, in id order after `after`. Trashed
    /// and locked photos' are left out.
    async fn photo_detection_vector_page(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
        pool: DetectionPool,
        after: Option<PhotoDetectionId>,
        limit: u32,
    ) -> StorageResult<Vec<DetectionVector>>;

    /// Every cluster of `kind` in `library` with its centroid under
    /// `namespace`, worked out again first for those whose members changed
    /// by hand, or whose centroid was found by another model.
    async fn refresh_photo_cluster_centroids(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<ClusterCentroid>>;

    /// Every library with detections of `kind`, and how regrouping them
    /// from scratch stands.
    async fn photo_clustering_states(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<ClusteringState>>;

    /// Carry out a clustering pass's plan. Detections placed by their owner,
    /// and confirmed clusters, are left as they are whatever it says; an
    /// unconfirmed cluster left with nothing in it goes. A full pass marks
    /// every detection it read considered and records when it ran.
    async fn apply_photo_cluster_plan(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        plan: &ClusterPlan,
    ) -> StorageResult<()>;

    /// `library`'s people or pets with a photo, most photographed first.
    async fn photo_clusters(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        include_hidden: bool,
    ) -> StorageResult<Vec<PhotoCluster>>;

    async fn photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
    ) -> StorageResult<Option<PhotoCluster>>;

    /// The photos `cluster` is in, newest first, `offset` of them on.
    async fn photo_cluster_assets(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>>;

    /// The faces and pets found in one photo.
    async fn photo_detections_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<PhotoDetection>>;

    /// Name a cluster, or with `None` unname it; either confirms it.
    async fn rename_photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        name: Option<&str>,
    ) -> StorageResult<PhotoCluster>;

    /// Hide or show a cluster; either confirms it.
    async fn set_photo_cluster_hidden(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        hidden: bool,
    ) -> StorageResult<PhotoCluster>;

    /// Move every detection of `sources` into `target`, which is confirmed,
    /// and delete them. Every cluster must be in `library` and of one kind.
    async fn merge_photo_clusters(
        &self,
        library: LibraryId,
        target: PhotoClusterId,
        sources: &[PhotoClusterId],
    ) -> StorageResult<PhotoCluster>;

    /// Move `detections` into a new confirmed cluster, placed by their
    /// owner. They must be in `library` and of one kind.
    async fn split_photo_cluster(
        &self,
        library: LibraryId,
        detections: &[PhotoDetectionId],
    ) -> StorageResult<PhotoCluster>;

    /// Take a detection out of its cluster for good: it's never put back
    /// there, and its owner placed it, so only they move it again.
    async fn reject_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
    ) -> StorageResult<PhotoDetection>;

    /// Put a detection in `cluster`, placed by its owner.
    async fn assign_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
        cluster: PhotoClusterId,
    ) -> StorageResult<PhotoDetection>;

    /// Every place `library`'s photos were taken, outermost first.
    async fn photo_places(&self, library: LibraryId) -> StorageResult<Vec<PhotoPlace>>;

    /// The place names `work` is tagged with, as (level, name): 0 a
    /// country, 1 a region, 2 a city. Nothing for a locked photo.
    async fn photo_place_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<(u32, String)>>;

    /// Photos taken in `place` or anywhere within it, newest first,
    /// `offset` of them on.
    async fn photo_place_assets(
        &self,
        library: LibraryId,
        place: TagId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>>;

    /// Where `library`'s photos with a position were taken, newest first.
    async fn photo_map_points(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoMapPoint>>;

    /// `library`'s look-alike pairs: perceptual hashes at most
    /// [`DUPLICATE_HASH_BITS`](crate::photo_intelligence::DUPLICATE_HASH_BITS) apart, or semantic vectors at least
    /// [`DUPLICATE_COSINE`](crate::photo_intelligence::DUPLICATE_COSINE) alike taken within [`DUPLICATE_MOMENT`](crate::photo_intelligence::DUPLICATE_MOMENT) of each
    /// other. They're found as each photo's analysis is recorded, so this
    /// reads no vectors. Pairs with a photo that isn't listed (trashed,
    /// locked, or a burst's frame behind its cover) and pairs the owner
    /// dismissed are left out.
    async fn photo_duplicate_pairs(&self, library: LibraryId) -> StorageResult<Vec<DuplicatePair>>;

    /// Pairs the owner said aren't duplicates.
    async fn photo_duplicate_dismissals(
        &self,
        library: LibraryId,
    ) -> StorageResult<Vec<(WorkId, WorkId)>>;

    /// Record that none of `works` duplicate each other.
    async fn dismiss_photo_duplicates(
        &self,
        library: LibraryId,
        works: &[WorkId],
    ) -> StorageResult<()>;

    // ---- Restrictions / target access ----------------------------------
    async fn get_user_restrictions(&self, user: UserId) -> StorageResult<Option<UserRestrictions>>;
    async fn set_user_restrictions(&self, restrictions: &UserRestrictions) -> StorageResult<()>;
    async fn delete_user_restrictions(&self, user: UserId) -> StorageResult<bool>;
    async fn work_for_edition(&self, edition: EditionId) -> StorageResult<Option<Work>>;
    async fn work_for_media_file(&self, media: MediaFileId) -> StorageResult<Option<Work>>;
    async fn user_can_access_work(&self, user: UserId, work: WorkId) -> StorageResult<bool>;
    /// Returns the accessible, existing ids in input order.
    async fn accessible_work_ids(
        &self,
        user: UserId,
        works: &[WorkId],
    ) -> StorageResult<Vec<WorkId>> {
        let mut accessible = Vec::with_capacity(works.len());
        for work in works {
            if self.user_can_access_work(user, *work).await? {
                accessible.push(*work);
            }
        }
        Ok(accessible)
    }

    // ---- Watch rooms ----------------------------------------------------
    async fn create_watch_room(&self, room: &WatchRoom) -> StorageResult<()>;
    async fn get_watch_room(&self, id: WatchRoomId) -> StorageResult<Option<WatchRoom>>;
    async fn list_watch_rooms(&self, user: UserId) -> StorageResult<Vec<WatchRoom>>;
    async fn list_watch_room_members(
        &self,
        room: WatchRoomId,
    ) -> StorageResult<Vec<WatchRoomMember>>;
    /// Adds `member` to its room (idempotent for an existing member) and
    /// returns the room. `None`, writing nothing, when the room is missing
    /// or ended, its media file no longer resolves to a work, or the user
    /// cannot access that work.
    async fn join_watch_room(&self, member: &WatchRoomMember) -> StorageResult<Option<WatchRoom>>;
    /// Removes `user` from `room`. When the host leaves, the room is ended
    /// and emptied, and the ended room is returned. `None` for every other
    /// outcome: missing room, non-member, a non-host leaving (who is still
    /// removed), or a room that had already ended.
    async fn leave_watch_room(
        &self,
        room: WatchRoomId,
        user: UserId,
    ) -> StorageResult<Option<WatchRoom>>;
    async fn control_watch_room(
        &self,
        room: WatchRoomId,
        host: UserId,
        state: Option<WatchRoomState>,
        position_ms: Option<u64>,
        updated_at: OffsetDateTime,
    ) -> StorageResult<Option<WatchRoom>>;
    /// Lock (`Some(media_file_id)`) or unlock (`None`) a live watch room to a
    /// specific file of its edition. Host only; returns `None` when not host or
    /// already ended.
    async fn set_watch_room_media_file(
        &self,
        room: WatchRoomId,
        host: UserId,
        media_file_id: Option<MediaFileId>,
        updated_at: OffsetDateTime,
    ) -> StorageResult<Option<WatchRoom>>;

    async fn list_all_sessions(&self) -> StorageResult<Vec<Session>>;
    async fn count_user_sessions(&self, user: UserId) -> StorageResult<u32>;
    async fn revoke_user_sessions(&self, user: UserId) -> StorageResult<u32>;
    async fn prune_sessions_before(&self, before: time::OffsetDateTime) -> StorageResult<u32>;

    // ---- API keys -------------------------------------------------------
    /// Mint and persist an API key for `user_id`: the implementation
    /// assigns the id and `created_at`. `key_hash` is the SHA-256 hex of
    /// the presented key — the plaintext must never reach this layer.
    /// A duplicate `key_hash` is a `Constraint` error. Returns the
    /// stored row (active, `revoked_at == None`).
    async fn create_api_key(
        &self,
        user_id: UserId,
        name: &str,
        key_hash: &str,
        scope: crate::domain::ApiKeyScope,
    ) -> StorageResult<ApiKey>;

    /// Record that key `id` let something in at `at`. Writes at most once a
    /// minute per key, so a busy client costs no write per request.
    async fn touch_api_key(&self, id: ApiKeyId, at: OffsetDateTime) -> StorageResult<()>;

    /// Resolve a key by its SHA-256 hex hash. Revoked keys ARE returned
    /// — keeping the revocation check in exactly one place (the caller
    /// inspecting `revoked_at`) beats every lookup path reimplementing
    /// it. `None` only for an unknown hash.
    async fn api_key_by_hash(&self, key_hash: &str) -> StorageResult<Option<ApiKey>>;

    /// The key with this id, active or revoked. `None` for an unknown id.
    async fn get_api_key(&self, id: ApiKeyId) -> StorageResult<Option<ApiKey>>;

    /// Every key the user owns, active and revoked alike, newest
    /// `created_at` first. Callers filter on `revoked_at`.
    async fn list_api_keys(&self, user_id: UserId) -> StorageResult<Vec<ApiKey>>;

    /// Stamp `revoked_at` on the key. `true` if this call did the
    /// revoking; `false` when the id is unknown or the key was already
    /// revoked, so callers can tell a replayed revoke from a real one.
    async fn revoke_api_key(&self, id: ApiKeyId) -> StorageResult<bool>;

    // ---- Device codes ----------------------------------------------------
    /// Persist a freshly-minted code request: the caller assigns id, code,
    /// and expiry, and passes `user_id: None`. A duplicate `code`
    /// or `id` is a `Constraint` error.
    async fn create_device_code(&self, code: &DeviceCode) -> StorageResult<()>;

    /// Look a request up by its code. Expired rows count as absent
    /// (`None`); the implementation may delete them lazily on the way
    /// out. Authorized-but-unexpired rows are returned with `user_id`
    /// set — that's how the device learns it got linked.
    async fn device_code_by_code(&self, code: &str) -> StorageResult<Option<DeviceCode>>;

    /// Attach `user_id` to a pending code. `true` if this call did the
    /// authorizing; `false` when the code is unknown, expired, or
    /// already authorized — clients can't tell those apart, which is
    /// deliberate.
    async fn authorize_device_code(&self, code: &str, user_id: UserId) -> StorageResult<bool>;

    /// Consume a code request. Called by the device once it has traded
    /// the authorization for a token, and by cleanup for stale rows.
    /// `false` when the id was already gone.
    async fn delete_device_code(&self, id: DeviceCodeId) -> StorageResult<bool>;

    async fn user_data(&self, user: UserId, target: PlayTarget) -> StorageResult<UserData>;
    /// The user's state for the works themselves, not their editions.
    /// Omits works with no stored state for that user.
    async fn work_user_data(
        &self,
        user: UserId,
        works: &[WorkId],
    ) -> StorageResult<HashMap<WorkId, UserData>>;
    async fn record_playback_progress(
        &self,
        user: UserId,
        target: PlayTarget,
        position_ms: i64,
    ) -> StorageResult<()>;
    /// Count one more listen of `target` to its end: played, its play
    /// count up by one, and no place to resume, as a song is started over.
    /// Unlike [`Storage::mark_played`], every call counts, so a track's
    /// plays tally how often it was heard. A track's listen (a work, or an
    /// edition of one) is also logged as heard at `at` for `listened_ms`,
    /// in the same write; [`Storage::music_listens`] reads the log.
    async fn record_listen(
        &self,
        user: UserId,
        target: PlayTarget,
        at: OffsetDateTime,
        listened_ms: i64,
    ) -> StorageResult<()>;
    /// `user`'s logged listens from `from` (or their first) until before
    /// `to`, oldest first. Only tracks still in the library count.
    async fn music_listens(
        &self,
        user: UserId,
        from: Option<OffsetDateTime>,
        to: OffsetDateTime,
    ) -> StorageResult<Vec<crate::music::MusicListen>>;
    /// The `top` tracks, albums, artists and genres `user` listened to most
    /// from `from` (or their first listen) until before `to`, by the log.
    async fn listening_tops(
        &self,
        user: UserId,
        from: Option<OffsetDateTime>,
        to: OffsetDateTime,
        top: u32,
    ) -> StorageResult<crate::music::ListeningTops>;
    /// Where the reader left an ebook (`locator`, opaque) and how far through
    /// it that is (`progress`, 0 to 1), stamping `last_played` as progress on
    /// anything that plays does.
    async fn record_reading_progress(
        &self,
        user: UserId,
        target: PlayTarget,
        locator: &str,
        progress: f64,
    ) -> StorageResult<()>;
    /// The speed `user` plays `target` at, or `None` to follow their default.
    /// Leaves everything else as it is, `last_played` included: a change of
    /// speed isn't activity.
    async fn set_playback_speed(
        &self,
        user: UserId,
        target: PlayTarget,
        speed: Option<f64>,
    ) -> StorageResult<()>;
    /// How far `user` shifts each subtitle track of `media`, in ms, by
    /// [`SubtitleTrack::timing_key`](crate::domain::SubtitleTrack::timing_key).
    /// Tracks they never shifted are absent.
    async fn subtitle_offsets(
        &self,
        user: UserId,
        media: MediaFileId,
    ) -> StorageResult<HashMap<String, i64>>;
    /// Shift `user`'s subtitle track `track_key` of `media` by `offset_ms`,
    /// later when positive; `0` forgets it. Fails with
    /// [`StorageError::NotFound`](crate::error::StorageError::NotFound) when
    /// `media` isn't there.
    async fn set_subtitle_offset(
        &self,
        user: UserId,
        media: MediaFileId,
        track_key: &str,
        offset_ms: i64,
    ) -> StorageResult<()>;
    /// `played: false` also clears the resume position and the reading place:
    /// unwatched starts over.
    async fn mark_played(
        &self,
        user: UserId,
        target: PlayTarget,
        played: bool,
    ) -> StorageResult<()>;
    async fn set_favorite(
        &self,
        user: UserId,
        target: PlayTarget,
        favorite: bool,
    ) -> StorageResult<()>;
    /// Hide `track` from what's picked for `user` ("Don't play this"), or
    /// let it play again. Hiding again keeps when it was first hidden.
    async fn set_track_hidden(
        &self,
        user: UserId,
        track: WorkId,
        hidden: bool,
    ) -> StorageResult<()>;
    /// The tracks `user` hid, the latest first. Visibility isn't applied:
    /// callers filter.
    async fn hidden_tracks(&self, user: UserId) -> StorageResult<Vec<WorkId>>;
    /// Rate `target` 0–10 for `user`, or clear the rating with `None`. The
    /// rating counts as this server's from `now`, so an import's older one
    /// doesn't win it back.
    async fn set_rating(
        &self,
        user: UserId,
        target: PlayTarget,
        rating: Option<f32>,
        now: time::OffsetDateTime,
    ) -> StorageResult<()>;
    /// What `user` would pick back up, most recent activity first, at most
    /// `limit` entries: unfinished works with a saved position, plus the
    /// next episode of each series. Music tracks are left out: music picks up
    /// from its play queue.
    ///
    /// A series contributes one entry, decided by its latest episode
    /// activity: that episode when unfinished, otherwise the first unplayed
    /// episode after it. Episodes before it never resurface, and specials
    /// (season 0) are never a next episode. Entries whose activity predates
    /// `active_since` are dropped. A next episode's activity is the later of
    /// the series' latest activity and the episode's `added_at`, so a new
    /// season revives a dormant show.
    ///
    /// Library grants are not applied; callers filter the result.
    async fn continue_watching(
        &self,
        user: UserId,
        active_since: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<Work>>;

    /// Store an invite; `token_hash` is how redeeming finds it.
    async fn create_invite(&self, invite: &Invite, token_hash: &str) -> StorageResult<()>;
    async fn list_invites(&self) -> StorageResult<Vec<Invite>>;
    /// Atomically spend one use of the invite with `token_hash` and return it.
    /// `None` when it doesn't exist, was revoked, expired by `now`, or is used up.
    async fn consume_invite(
        &self,
        token_hash: &str,
        now: OffsetDateTime,
    ) -> StorageResult<Option<Invite>>;
    /// Give back a use that [`consume_invite`][Storage::consume_invite] spent.
    async fn release_invite_use(&self, id: InviteId) -> StorageResult<()>;
    /// Whether the invite existed and was still active.
    async fn revoke_invite(&self, id: InviteId, now: OffsetDateTime) -> StorageResult<bool>;

    /// Save a link, replacing the user's existing link to the same origin and
    /// keeping its id. Returns what's stored.
    async fn upsert_linked_server(&self, server: &LinkedServer) -> StorageResult<LinkedServer>;
    async fn linked_servers_for_user(&self, user: UserId) -> StorageResult<Vec<LinkedServer>>;
    /// Whether `user` had such a link to remove.
    async fn delete_linked_server(&self, user: UserId, id: LinkedServerId) -> StorageResult<bool>;
    /// Every origin any user has linked, for the web client's security policy.
    async fn linked_server_origins(&self) -> StorageResult<Vec<String>>;

    /// Record watch state that happened elsewhere, keeping its original time
    /// rather than stamping now, and leaving favorite and rating as they are.
    /// A first play counts toward the play count.
    async fn apply_watch_state(
        &self,
        user: UserId,
        target: PlayTarget,
        played: bool,
        position_ms: Option<i64>,
        last_played: OffsetDateTime,
    ) -> StorageResult<()>;

    /// Up to `limit` regular episodes of `series` after season `season` and
    /// episode `number`, in viewing order; pass `(0, 0)` for the first ones.
    /// Specials are never included.
    async fn episodes_after(
        &self,
        series: WorkId,
        season: i32,
        number: i32,
        limit: u32,
    ) -> StorageResult<Vec<Work>>;

    /// Add a mark. Marking again changes nothing, so it keeps its place in the
    /// queue. Returns what's stored.
    async fn add_smart_transcode_mark(
        &self,
        mark: &SmartTranscodeMark,
    ) -> StorageResult<SmartTranscodeMark>;
    /// Take a mark away. Returns whether there was one.
    async fn remove_smart_transcode_mark(
        &self,
        user: UserId,
        work: WorkId,
        device: Option<DeviceId>,
    ) -> StorageResult<bool>;
    /// A user's marks, oldest first.
    async fn smart_transcode_marks_for_user(
        &self,
        user: UserId,
    ) -> StorageResult<Vec<SmartTranscodeMark>>;
    /// Every user's marks, oldest first, which is the order they run in.
    async fn list_smart_transcode_marks(&self) -> StorageResult<Vec<SmartTranscodeMark>>;
    /// Record what the planner made of a mark. Does nothing if it's gone.
    async fn record_smart_transcode_plan(
        &self,
        mark: &SmartTranscodeMark,
        outcome: SmartTranscodeOutcome,
        media_file_ids: &[MediaFileId],
    ) -> StorageResult<()>;

    /// Register or refresh a device. A device id already registered to another
    /// user is [`StorageError::NotFound`][crate::error::StorageError::NotFound]
    /// and changes nothing; `created_at` of an existing device is kept.
    async fn upsert_device(&self, device: &Device) -> StorageResult<()>;
    async fn get_device(&self, id: DeviceId) -> StorageResult<Option<Device>>;
    async fn devices_for_user(&self, user: UserId) -> StorageResult<Vec<Device>>;
    /// Devices with smart transcoding, smart downloads, or at least one unpaused
    /// series subscription, across users.
    async fn devices_wanting_versions(&self) -> StorageResult<Vec<Device>>;
    /// Whether `user` had such a device to remove.
    async fn delete_device(&self, user: UserId, id: DeviceId) -> StorageResult<bool>;
    /// All subscriptions for a device, including paused ones. Callers exposing
    /// these to a user must check device ownership and ordinary work visibility.
    async fn device_series_subscriptions(
        &self,
        device: DeviceId,
    ) -> StorageResult<Vec<DeviceSeriesSubscription>>;
    /// Set the subscription for a series on a device the owner registered.
    /// An absent or foreign device, or a target that is not an existing series,
    /// is [`StorageError::NotFound`][crate::error::StorageError::NotFound].
    /// Exceeding 20 subscriptions (including paused ones) or setting an episode
    /// count outside 1 through 20 is [`StorageError::InvalidInput`][crate::error::StorageError::InvalidInput].
    async fn set_device_series_subscription(
        &self,
        owner: UserId,
        subscription: &DeviceSeriesSubscription,
    ) -> StorageResult<()>;
    /// Remove a subscription, returning false if it is absent or the device
    /// does not belong to the owner.
    async fn remove_device_series_subscription(
        &self,
        owner: UserId,
        device: DeviceId,
        series: WorkId,
    ) -> StorageResult<bool>;

    /// Queue a version, or re-prioritize one that's still waiting. A version
    /// of the same media file and key in any other state is left alone, except
    /// that being planned means it's wanted, clearing its
    /// [`OptimizedVersion::unwanted_since`].
    async fn enqueue_optimized_version(&self, version: &OptimizedVersion) -> StorageResult<()>;
    /// Record that a plan didn't want this. An earlier `at` stands, so it reads as
    /// the start of the stretch until the next enqueue clears it.
    async fn mark_optimized_version_unwanted(
        &self,
        id: OptimizedVersionId,
        at: OffsetDateTime,
    ) -> StorageResult<()>;
    async fn get_optimized_version(
        &self,
        id: OptimizedVersionId,
    ) -> StorageResult<Option<OptimizedVersion>>;
    async fn optimized_versions_for_media(
        &self,
        media: MediaFileId,
    ) -> StorageResult<Vec<OptimizedVersion>>;
    /// Every version with its full index and probe, so costly: for counts,
    /// read [`Self::optimized_version_stats`].
    async fn list_optimized_versions(&self) -> StorageResult<Vec<OptimizedVersion>>;
    /// One page for showing: what needs a look first (running, failed, queued,
    /// ready), then the newest. Rows change places
    /// as jobs finish, so a cursor is a position, not a keyset.
    async fn optimized_versions_page(
        &self,
        status: Option<OptimizedVersionStatus>,
        limit: u32,
        after: Option<PageCursor>,
    ) -> StorageResult<ItemPage<OptimizedVersion>>;
    async fn optimized_version_stats(&self) -> StorageResult<OptimizedVersionStats>;
    /// Move the most urgent queued version to running and return it, counting
    /// the attempt. `None` when nothing is queued.
    async fn claim_optimized_version(&self) -> StorageResult<Option<OptimizedVersion>>;
    /// Save a version's mutable fields.
    async fn update_optimized_version(&self, version: &OptimizedVersion) -> StorageResult<()>;
    async fn delete_optimized_version(&self, id: OptimizedVersionId) -> StorageResult<()>;
    /// Return running versions to the queue, for after a restart: nothing can
    /// still be working on them. Returns how many moved.
    async fn requeue_running_optimized_versions(&self) -> StorageResult<u64>;
    /// The tone-mapping curve an administrator chose; `None` until they do.
    async fn tonemap_curve(&self) -> StorageResult<Option<noflex_core::TonemapCurve>>;
    async fn set_tonemap_curve(
        &self,
        curve: Option<noflex_core::TonemapCurve>,
    ) -> StorageResult<()>;
    /// What an administrator has overridden; defaults until they do.
    async fn smart_transcoding_settings(&self) -> StorageResult<SmartTranscodingSettings>;
    async fn set_smart_transcoding_settings(
        &self,
        settings: &SmartTranscodingSettings,
    ) -> StorageResult<()>;

    /// Whether this server offers its media for keeping on a device. True until
    /// an administrator says otherwise.
    async fn downloads_allowed(&self) -> StorageResult<bool>;
    async fn set_downloads_allowed(&self, allowed: bool) -> StorageResult<()>;
    /// Where clients on the server's own network reach it, as an administrator
    /// listed them; `None` until they do, leaving it to the configuration.
    async fn local_urls(&self) -> StorageResult<Option<Vec<String>>>;
    async fn set_local_urls(&self, urls: Option<Vec<String>>) -> StorageResult<()>;
    /// How long background work waits for a busy host, as an administrator
    /// chose it; `None` until they do, leaving it to the configuration.
    async fn background_priority(&self) -> StorageResult<Option<crate::BackgroundPriority>>;
    async fn set_background_priority(
        &self,
        priority: Option<crate::BackgroundPriority>,
    ) -> StorageResult<()>;
    /// The pinned models an administrator allowed the server to download
    /// despite their terms, by dir; empty until one does.
    async fn enabled_models(&self) -> StorageResult<Vec<String>>;
    async fn set_enabled_models(&self, models: Vec<String>) -> StorageResult<()>;
    /// Plugin IDs an administrator disabled at runtime; empty until one does.
    async fn disabled_plugins(&self) -> StorageResult<Vec<String>>;
    async fn set_disabled_plugins(&self, plugins: Vec<String>) -> StorageResult<()>;
    /// What Photos libraries may make their video copies with; every
    /// encoding at balanced effort until an administrator says otherwise.
    async fn photo_video_policy(&self) -> StorageResult<crate::PhotoVideoPolicy>;
    /// Errors with `InvalidInput` when it allows nothing.
    async fn set_photo_video_policy(&self, policy: &crate::PhotoVideoPolicy) -> StorageResult<()>;

    /// The categories with at least one top-level work, in
    /// [`ContentCategory::ALL`][crate::domain::ContentCategory::ALL] order.
    /// `access_user_id` applies that user's library grants and parental
    /// restrictions; administrators leave it unset.
    async fn content_category_counts(
        &self,
        access_user_id: Option<UserId>,
    ) -> StorageResult<Vec<ContentCategoryCount>>;

    /// Every top-level work `user` has played or started, episodes and
    /// seasons rolled up to their series, newest `last_played` first. Works
    /// only favorited or rated, with no playback, are not included.
    ///
    /// Library grants are not applied; callers filter the result.
    async fn watched_top_level_works(&self, user: UserId) -> StorageResult<Vec<WatchedWork>>;

    /// Every top-level work of `kinds` with its comparison facts, in no
    /// particular order. `tags` holds assignments in `tag_namespaces` only.
    /// `access_user_id` applies that user's library grants and parental
    /// restrictions; administrators leave it unset.
    async fn work_features(
        &self,
        kinds: &[WorkKind],
        tag_namespaces: &[&str],
        access_user_id: Option<UserId>,
    ) -> StorageResult<Vec<WorkFeatures>>;

    /// The top-level works in `category` that `access_user_id` can reach, for
    /// narrowing a list made across categories; administrators leave it unset.
    async fn category_work_ids(
        &self,
        category: crate::domain::ContentCategory,
        access_user_id: Option<UserId>,
    ) -> StorageResult<Vec<WorkId>>;

    /// Remove `work`'s vectors in every namespace, so the next backfill sweep
    /// recomputes them. A work with none is not an error.
    async fn delete_work_embeddings(&self, work: WorkId) -> StorageResult<()>;

    /// The stored vectors of `works` in `namespace`, in no particular order.
    /// Works without one, or whose stored vector is corrupt, are omitted.
    async fn work_embeddings(
        &self,
        namespace: &str,
        works: &[WorkId],
    ) -> StorageResult<Vec<(WorkId, Vec<f32>)>>;

    // ---- Libraries / scans ---------------------------------------------
    async fn list_libraries(&self) -> StorageResult<Vec<Library>>;
    async fn upsert_library(&self, library: &Library) -> StorageResult<()>;
    async fn delete_library(&self, id: LibraryId) -> StorageResult<()>;
    async fn get_library(&self, id: LibraryId) -> StorageResult<Option<Library>> {
        Ok(self
            .list_libraries()
            .await?
            .into_iter()
            .find(|lib| lib.id == id))
    }
    /// The current library name for a public plugin event, or `None` if the
    /// library is missing or a Photos library, by subtype or by kind.
    async fn plugin_event_library_name(&self, library: LibraryId) -> StorageResult<Option<String>>;
    /// Record a finished scan and append its outbox event as `id`, returning
    /// `true` only when the event was appended: missing and Photos libraries
    /// get scan history alone.
    ///
    /// # Errors
    ///
    /// [`StorageError::InvalidInput`](crate::error::StorageError::InvalidInput)
    /// if `event` has no `finished_at`; an error if `id` is already in the
    /// outbox.
    async fn complete_scan(
        &self,
        id: crate::domain::PluginEventId,
        event: &ScanEvent,
        works: &crate::domain::ScanChanges,
    ) -> StorageResult<bool>;

    // ---- Durable plugin events -----------------------------------------
    /// The first event on `topic` after `plugin`'s cursor, in commit order,
    /// skipping expired events and Photos libraries'. `None` while a retry or
    /// deferral holds the cursor at that event. Claiming is a read, so asking
    /// again returns the same event; the caller is the pair's one consumer
    /// and checks the plugin's authorization before delivering.
    async fn claim_plugin_event(
        &self,
        plugin: &str,
        topic: crate::domain::DurableTopic,
        now: OffsetDateTime,
    ) -> StorageResult<Option<crate::domain::PluginEventDelivery>>;

    /// Record how delivering `delivery` went: past it, or held at it until a
    /// time. Returns `false`, changing nothing, if the cursor is already past
    /// it. A guest that acted before a lost acknowledgement can receive the
    /// same event ID again; consumers requiring exactly-once effects dedupe
    /// by ID.
    async fn settle_plugin_event(
        &self,
        plugin: &str,
        topic: crate::domain::DurableTopic,
        delivery: &crate::domain::PluginEventDelivery,
        disposition: crate::domain::PluginEventDisposition,
        now: OffsetDateTime,
    ) -> StorageResult<bool>;

    /// Remove events older than
    /// [`PLUGIN_EVENT_RETENTION`](crate::domain::PLUGIN_EVENT_RETENTION),
    /// events every one of `subscribers` (plugin, topic) has acknowledged, and
    /// cursors idle for 30 days. A topic none of `subscribers` names keeps its
    /// events for the full retention. Claims skip expired events even before
    /// this runs.
    async fn prune_plugin_events(
        &self,
        now: OffsetDateTime,
        subscribers: &[(&str, crate::domain::DurableTopic)],
    ) -> StorageResult<()>;

    // ---- Plugin overrides -----------------------------------------------
    /// Persist a per-(plugin, hook, work_kind) priority override,
    /// replacing any existing priority for that triple.
    async fn upsert_plugin_override(
        &self,
        plugin_id: &str,
        hook: &str,
        work_kind: &str,
        priority: i32,
    ) -> StorageResult<()>;
    /// Every persisted override, ordered by (plugin, hook, work_kind).
    /// The server applies these over manifest and config priorities at
    /// startup.
    async fn list_plugin_overrides(&self) -> StorageResult<Vec<PluginOverrideRow>>;
    /// Remove one override; `false` when there was none.
    async fn delete_plugin_override(
        &self,
        plugin_id: &str,
        hook: &str,
        work_kind: &str,
    ) -> StorageResult<bool>;

    // ---- Plugin settings ------------------------------------------------
    /// The values an administrator has set for `plugin_id`'s non-secret
    /// settings, by key. Keys are whatever was written, so a caller checks
    /// them against the plugin's current schema.
    async fn plugin_settings(
        &self,
        plugin_id: &str,
    ) -> StorageResult<std::collections::BTreeMap<String, String>>;

    /// The keys of `plugin_id`'s secret settings an administrator has set,
    /// ordered. Never the values: those are for
    /// [`plugin_secret_setting`][Storage::plugin_secret_setting] alone.
    async fn plugin_secret_setting_keys(&self, plugin_id: &str) -> StorageResult<Vec<String>>;

    /// One secret setting's value. Host-internal: the plugin host reads it
    /// on the plugin's behalf for `host-secrets.read`, and it must never
    /// reach the GraphQL surface.
    async fn plugin_secret_setting(
        &self,
        plugin_id: &str,
        key: &str,
    ) -> StorageResult<Option<String>>;

    /// Apply `writes` to `plugin_id`'s settings in one transaction: each
    /// sets or clears one key, plain or secret. Clearing a key that isn't
    /// set is a no-op.
    async fn update_plugin_settings(
        &self,
        plugin_id: &str,
        writes: &[PluginSettingWrite],
    ) -> StorageResult<()>;

    // ---- Plugin grants -------------------------------------------------
    /// Every plugin's grants, each kind (and topic or contract) once, in no
    /// particular order. Grants outlive their plugin's uninstall; a deleted
    /// user or library leaves every grant naming it.
    async fn plugin_grants(&self) -> StorageResult<Vec<(String, crate::PluginGrant)>>;

    /// Replace `plugin_id`'s grant of `grant`'s kind (and topic or contract)
    /// with `grant`; an empty one removes it. Duplicates collapse, and a
    /// provider route keeps its first occurrence's place. Public routes no
    /// longer granted lose their users' webhooks in the same write.
    ///
    /// # Errors
    ///
    /// [`StorageError::Constraint`](crate::StorageError::Constraint) if it
    /// names a user or library that doesn't exist, changing nothing.
    async fn set_plugin_grant(
        &self,
        plugin_id: &str,
        grant: &crate::PluginGrant,
    ) -> StorageResult<()>;

    // ---- Per-user plugin webhooks ----------------------------------------
    /// The webhook whose token has `selector`, if any. The caller still
    /// checks the whole token against its hash.
    async fn plugin_webhook(&self, selector: &str) -> StorageResult<Option<PluginWebhook>>;

    /// Every webhook `user` holds, in no particular order.
    async fn user_plugin_webhooks(&self, user: UserId) -> StorageResult<Vec<PluginWebhook>>;

    /// Keep `webhook`, replacing what its user had for its plugin and route,
    /// whose old token then finds nothing.
    ///
    /// # Errors
    ///
    /// [`StorageError::Constraint`](crate::StorageError::Constraint) if its
    /// user doesn't exist or its selector is taken, changing nothing.
    async fn put_plugin_webhook(&self, webhook: &PluginWebhook) -> StorageResult<()>;

    /// Remove `user`'s webhook for `plugin_id`'s `route_key`, answering what
    /// was removed.
    async fn delete_plugin_webhook(
        &self,
        user: UserId,
        plugin_id: &str,
        route_key: &str,
    ) -> StorageResult<Option<PluginWebhook>>;

    // ---- Plugin key-value storage --------------------------------------
    /// Fetches a live key. Expired keys are absent.
    async fn plugin_kv_get(
        &self,
        plugin: &str,
        scope: PluginKvScope,
        key: &str,
    ) -> StorageResult<Option<PluginKvEntry>>;

    /// Up to `limit` live entries matching the literal `prefix`, in ascending
    /// key order. Pass the last key in a page as the exclusive `after` cursor.
    async fn plugin_kv_list(
        &self,
        plugin: &str,
        scope: PluginKvScope,
        prefix: &str,
        after: Option<&str>,
        limit: u32,
    ) -> StorageResult<Vec<PluginKvEntry>>;

    /// Checks preconditions against the initial state, then applies writes in
    /// order. Expired keys are absent, and the final live usage across all scopes
    /// must fit both plugin-wide quotas. Nothing changes on conflict or quota.
    async fn plugin_kv_apply(
        &self,
        plugin: &str,
        scope: PluginKvScope,
        ops: &[PluginKvOp],
    ) -> StorageResult<PluginKvApply>;

    /// Reports live usage across all scopes belonging to `plugin`.
    async fn plugin_kv_usage(&self, plugin: &str) -> StorageResult<PluginKvUsage>;

    /// Removes every key belonging to `plugin` and returns the live usage removed.
    async fn clear_plugin_kv(&self, plugin: &str) -> StorageResult<PluginKvUsage>;

    // ---- Plugin media analysis --------------------------------------------

    /// Load one job for host-side authorization. Never expose this unfiltered.
    async fn analysis_job(
        &self,
        id: crate::plugin_analysis::AnalysisJobId,
    ) -> StorageResult<Option<crate::plugin_analysis::AnalysisJob>>;

    /// Pick the next due checkpoint or freshness check.
    async fn next_analysis_job(&self)
    -> StorageResult<Option<crate::plugin_analysis::AnalysisJob>>;

    /// Remove an expiry-ordered batch of analysis jobs, without touching active rows.
    async fn prune_analysis_jobs(&self, now: OffsetDateTime) -> StorageResult<u64>;

    /// Insert `job` when `expected` is `None`, or replace the stored job if
    /// it is still at revision `expected`. In the same transaction, checks
    /// that `job.target` still names one file of its work, scanned as
    /// `job.input.scan`, outside Photos and visible to the job's user.
    /// `job.revision` is ignored: returns the revision minted for the write,
    /// or `None` if the job changed meanwhile, its target or owner differs
    /// from the stored one's, or a check fails.
    ///
    /// # Errors
    ///
    /// [`StorageError::Constraint`](crate::error::StorageError::Constraint)
    /// if queueing the job would pass a quota.
    async fn put_analysis_job(
        &self,
        job: &crate::plugin_analysis::AnalysisJob,
        expected: Option<crate::plugin_analysis::AnalysisRevision>,
    ) -> StorageResult<Option<crate::plugin_analysis::AnalysisRevision>>;

    /// Replace the stored job at revision `expected` with `job` without
    /// checking its source, which only a schedule change allows: `job` may
    /// differ only in `due_at` and `attempts`, or end a queued job as
    /// cancelled or failed. Returns the minted revision, or `None` if the job
    /// changed meanwhile or `job` differs in anything else.
    async fn reschedule_analysis_job(
        &self,
        job: &crate::plugin_analysis::AnalysisJob,
        expected: crate::plugin_analysis::AnalysisRevision,
    ) -> StorageResult<Option<crate::plugin_analysis::AnalysisRevision>>;

    // ---- Music loudness ---------------------------------------------------

    /// Up to `limit` music tracks' files in `libraries`, in id order after
    /// `after`, with no current measurement by `provider`'s `model`: none
    /// kept, one kept for other bytes (size or modification time), by
    /// another provider or model, or found unmeasurable before
    /// `unmeasurable_since`. Server-internal and unfiltered.
    async fn music_files_missing_loudness(
        &self,
        libraries: &[LibraryId],
        provider: &str,
        model: &str,
        unmeasurable_since: OffsetDateTime,
        after: Option<MediaFileId>,
        limit: u32,
    ) -> StorageResult<Vec<crate::loudness::LoudnessCandidate>>;

    /// Keep `loudness` for its file in place of what was kept, if the file
    /// still has the size and modification time it records, and in the same
    /// transaction delete analysis job `job`, whose result it is, either way.
    /// Returns whether it was kept.
    async fn keep_media_loudness(
        &self,
        loudness: &crate::loudness::MediaLoudness,
        job: Option<crate::plugin_analysis::AnalysisJobId>,
    ) -> StorageResult<bool>;

    /// `file`'s kept measurement, if it was of the bytes the file has now.
    async fn media_loudness(
        &self,
        file: MediaFileId,
    ) -> StorageResult<Option<crate::loudness::MediaLoudness>>;

    /// One current measurement for each track on the album `file`'s track
    /// is on, and how many tracks are still waiting for one. A track whose
    /// files were all found unmeasurable counts as neither. `None` when
    /// `file` isn't a track's on an album. Unfiltered: check the caller
    /// may see `file`'s work first.
    async fn album_loudness(
        &self,
        file: MediaFileId,
    ) -> StorageResult<Option<crate::loudness::AlbumLoudness>>;

    // ---- Music waveforms ------------------------------------------------

    /// Music tracks' files with no current waveform: none kept, one kept for
    /// other bytes (size or modification time), or one found unreadable
    /// before `unreadable_since`. Every such file of each track, tracks in id
    /// order after `after`, until at least `limit` files are found. Server-
    /// internal and unfiltered.
    async fn music_files_missing_waveform(
        &self,
        unreadable_since: OffsetDateTime,
        after: Option<WorkId>,
        limit: u32,
    ) -> StorageResult<Vec<crate::waveform::WaveformCandidate>>;

    /// Keep `waveform` for its file in place of what was kept, if the file
    /// still has the size and modification time it records. Returns whether
    /// it was kept.
    async fn keep_media_waveform(
        &self,
        waveform: &crate::waveform::MediaWaveform,
    ) -> StorageResult<bool>;

    /// `file`'s kept waveform, if it was read from the bytes the file has
    /// now. Unfiltered: check the caller may see `file`'s work first.
    async fn media_waveform(
        &self,
        file: MediaFileId,
    ) -> StorageResult<Option<crate::waveform::MediaWaveform>>;

    // ---- Music sonic analysis ------------------------------------------

    /// Up to `limit` music tracks, in id order after `after`, whose sound has
    /// no current analysis by `model`: none recorded, one of other bytes (a
    /// size or modification time its file no longer has), by another model,
    /// or one that heard nothing before `failed_before`. A track is read from
    /// its first file. Server-internal and unfiltered.
    async fn music_tracks_missing_sonic(
        &self,
        model: &str,
        failed_before: OffsetDateTime,
        after: Option<WorkId>,
        limit: u32,
    ) -> StorageResult<Vec<crate::music_sonic::SonicCandidate>>;
    /// How many tracks and track files there are, and how many have a
    /// current loudness measurement, waveform and sonic analysis. A result
    /// of bytes a file no longer has, or one that found nothing, doesn't
    /// count. Server-internal and unfiltered.
    async fn music_analysis_counts(&self) -> StorageResult<crate::music::MusicAnalysisCounts>;
    /// How many tracks each of `libraries` holds and when a work in it last
    /// arrived or changed; a library with no works is absent. Unfiltered:
    /// pass only libraries the caller may see.
    async fn library_contents(
        &self,
        libraries: &[LibraryId],
    ) -> StorageResult<Vec<crate::music::LibraryContents>>;

    /// Record `record` for its track if its file still has the bytes it
    /// records: its vector in place of any other model's, and its tags in
    /// place of those the analysis gave it before. Returns whether it was
    /// recorded.
    async fn record_music_sonic(
        &self,
        record: &crate::music_sonic::SonicRecord,
    ) -> StorageResult<bool>;

    /// Up to `limit` tracks, in id order after `after`, that `model` heard
    /// but whose tags came from captions other than `tagged_with`'s, each
    /// with its vector. Server-internal and unfiltered.
    async fn music_sonic_to_retag(
        &self,
        model: &str,
        tagged_with: &str,
        after: Option<WorkId>,
        limit: u32,
    ) -> StorageResult<Vec<crate::music_sonic::SonicRetag>>;

    /// Replace the moods and styles the analysis gave `track` with `tags`,
    /// recording them as `tagged_with`'s. A tag another source gave it
    /// stays that source's.
    async fn retag_music_sonic(
        &self,
        track: WorkId,
        tags: &[crate::music_sonic::SonicTag],
        tagged_with: &str,
    ) -> StorageResult<()>;

    /// Work out again, under `model`, the albums `tracks` are on and those
    /// albums' artists: an album's vector is the
    /// [mean direction](crate::music_sonic::mean_direction) of its tracks',
    /// an artist's of their albums', and each carries the moods and styles
    /// at least half of what it averages carries. An album or artist left
    /// with nothing to average loses its vector and those tags.
    async fn roll_up_music_sonic(&self, model: &str, tracks: &[WorkId]) -> StorageResult<()>;

    /// Drop sonic vectors whose work is gone, returning how many.
    async fn prune_music_sonic(&self) -> StorageResult<u64>;

    /// Works of `work`'s kind in its library nearest it in sound, best
    /// first, that `user` can see: `work` aside, and for a track its other
    /// copies (the same ISRC, or the same title credited alike). Empty when
    /// `work` has no sonic vector.
    async fn sonically_similar(
        &self,
        work: WorkId,
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<Work>>;

    /// `work`'s sonic vector, with its library and the model's namespace;
    /// `None` until the analysis has heard it.
    async fn sonic_vector(
        &self,
        work: WorkId,
    ) -> StorageResult<Option<(LibraryId, String, Vec<f32>)>>;

    /// Tracks in `libraries` nearest `vector` under `namespace` (a sound
    /// model's), best first, with their cosine similarity, that `user` can
    /// see.
    async fn sonic_search(
        &self,
        libraries: &[LibraryId],
        namespace: &str,
        vector: &[f32],
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<(Work, f32)>>;

    // ---- Plugin background tasks ---------------------------------------
    /// Current cursor + health row for one plugin background task.
    /// `None` when the (plugin, task) pair has never checkpointed.
    /// Host-internal: the plugin-host scheduler is the only caller.
    async fn plugin_task_state(
        &self,
        plugin_id: &str,
        task: &str,
    ) -> StorageResult<Option<PluginTaskState>>;

    /// Upsert the cursor + health row keyed by (plugin, task): an
    /// existing row is overwritten wholesale, including
    /// `consecutive_failures`.
    async fn set_plugin_task_state(&self, state: &PluginTaskState) -> StorageResult<()>;

    /// Delete every state row belonging to `plugin_id`; returns the
    /// number of rows removed. Called when a plugin is uninstalled.
    /// Does NOT touch the plugin's task queue — call
    /// [`Storage::clear_plugin_task_queue`] for that.
    async fn delete_plugin_task_states(&self, plugin_id: &str) -> StorageResult<u64>;

    /// Append `payload` to the (plugin, task) FIFO, stamping
    /// `enqueued_at` host-side. Payloads for different (plugin, task)
    /// pairs never interleave at dequeue time.
    async fn enqueue_plugin_task(
        &self,
        plugin_id: &str,
        task: &str,
        payload: Option<&str>,
    ) -> StorageResult<()>;

    /// Take the oldest pending payload for (plugin, task). Destructive:
    /// the returned row is deleted by the call, so a crash after
    /// dequeue loses the payload. `None` when the queue is empty.
    async fn dequeue_plugin_task(
        &self,
        plugin_id: &str,
        task: &str,
    ) -> StorageResult<Option<PluginTaskPayload>>;

    /// Every state row for `plugin_id`, ordered by task name.
    async fn list_plugin_task_states(&self, plugin_id: &str)
    -> StorageResult<Vec<PluginTaskState>>;

    /// Delete every queued payload belonging to `plugin_id`, across all
    /// tasks; returns the number of rows removed. State rows are
    /// untouched — pair with [`Storage::delete_plugin_task_states`] on
    /// uninstall.
    async fn clear_plugin_task_queue(&self, plugin_id: &str) -> StorageResult<u64>;

    // ---- Per-user plugin secrets ----------------------------------------
    /// Store one credential for a (user, plugin, key) triple,
    /// overwriting any existing value. Timestamps are stamped
    /// host-side: `created_at` survives the overwrite, `updated_at`
    /// moves to the write time. Host-internal — plugins never see
    /// `Storage`; the host reads these on a plugin's behalf after a
    /// link flow. `value` is a secret and must never reach the
    /// GraphQL surface.
    async fn set_user_plugin_secret(
        &self,
        user: UserId,
        plugin_id: &str,
        key: &str,
        value: &str,
    ) -> StorageResult<()>;

    /// Single-secret lookup by exact (user, plugin, key). `None` when
    /// the user has never linked that plugin key.
    async fn user_plugin_secret(
        &self,
        user: UserId,
        plugin_id: &str,
        key: &str,
    ) -> StorageResult<Option<UserPluginSecret>>;

    /// Every secret the user holds for `plugin_id`, ordered by key.
    async fn list_user_plugin_secrets(
        &self,
        user: UserId,
        plugin_id: &str,
    ) -> StorageResult<Vec<UserPluginSecret>>;

    /// Delete every secret the user holds for `plugin_id`; returns
    /// the number of rows removed. Scoped to exactly one (user,
    /// plugin) pair — other users and other plugins are untouched.
    /// Called when a user unlinks a plugin; rows also cascade away
    /// with the user row itself.
    async fn delete_user_plugin_secrets(&self, user: UserId, plugin_id: &str)
    -> StorageResult<u64>;

    // ---- Activity log --------------------------------------------------
    /// Append a row to the activity log. Returns the assigned id, which
    /// increases monotonically.
    async fn append_activity(
        &self,
        kind: ActivityKind,
        actor: Option<&str>,
        subject: Option<&str>,
        detail: Option<&str>,
        occurred_at: time::OffsetDateTime,
    ) -> StorageResult<i64>;

    /// Keyset page of the activity log newest-first by
    /// `(occurred_at, id)`. `kinds` filters by kind (empty = all);
    /// `since` is an inclusive floor on `occurred_at`; `limit` is raised
    /// to at least one. A malformed cursor is
    /// [`StorageError::InvalidInput`](crate::StorageError::InvalidInput).
    async fn list_activity(
        &self,
        kinds: &[ActivityKind],
        since: Option<time::OffsetDateTime>,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<ActivityEntry>>;

    // ---- Play history ---------------------------------------------------
    /// Inserts the viewing, or replaces every field of the one with the
    /// same id. The user, both works and the library must exist; the row
    /// is deleted with any of them.
    async fn upsert_play_session(&self, session: &PlaySession) -> StorageResult<()>;
    /// `user`'s most recently seen viewing of `work` that hasn't ended
    /// and was last seen at or after `seen_since`.
    async fn open_play_session(
        &self,
        user: UserId,
        work: WorkId,
        seen_since: OffsetDateTime,
    ) -> StorageResult<Option<PlaySession>>;
    async fn get_play_session(&self, id: PlaySessionId) -> StorageResult<Option<PlaySession>>;
    /// Keyset page of viewings matching `query`, newest `started_at`
    /// first, ties by id descending; `limit` is raised to at least one.
    /// A malformed cursor is
    /// [`StorageError::InvalidInput`](crate::StorageError::InvalidInput).
    async fn list_play_sessions(
        &self,
        query: &PlaySessionQuery,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<PlaySession>>;
    /// Every viewing matching `query`, in `list_play_sessions` order.
    /// Unbounded: the input to whole-range rollups.
    async fn play_sessions_matching(
        &self,
        query: &PlaySessionQuery,
    ) -> StorageResult<Vec<PlaySession>>;

    // ---- Aggregations ---------------------------------------------------
    /// "Recently added": up to `limit` (at least one) works `user` can see,
    /// of `category` or, on Home, of every category except music, newest
    /// arrival first.
    ///
    /// A top-level work arrives at its `added_at`. So does a season added
    /// at least [`ARRIVED_APART`](crate::query::ARRIVED_APART) after its
    /// series, and an episode added that long after its season; an episode
    /// or season added sooner arrived with its parent. A season is listed once, at its newest arrival: as the
    /// episode when that arrival is a single episode of a season already
    /// there, and as the season otherwise, episodes arriving within
    /// `ARRIVED_APART` of each other counting as one arrival.
    async fn recently_added(
        &self,
        user: UserId,
        category: Option<crate::domain::ContentCategory>,
        limit: u32,
    ) -> StorageResult<Vec<Work>>;

    /// Top-N most-recently-played works for the given user, ordered
    /// by `last_played` desc. Empty list for users with no plays.
    /// `kinds` keeps only works of those kinds; empty keeps everything but
    /// music (tracks, albums and artists), which Music shows itself.
    async fn recently_played_for_user(
        &self,
        user: UserId,
        limit: u32,
        kinds: &[noflex_core::WorkKind],
    ) -> StorageResult<Vec<Work>>;

    /// Page the user's played targets newest `last_played` first, in a
    /// total order (ties broken by target), so consecutive pages never
    /// skip or repeat a row. `cursor` is a `HistoryPage::next_cursor` or
    /// `HistoryRow::cursor` from an earlier call; paging resumes just
    /// after that row even if it has since changed. `limit` is raised to
    /// at least one. A malformed cursor is [`StorageError::InvalidInput`].
    async fn list_play_history(
        &self,
        user: UserId,
        cursor: Option<PageCursor>,
        limit: u32,
    ) -> StorageResult<HistoryPage>;

    /// All media files belonging to a library (joined via edition → work).
    /// Scanners use this to detect removals on rescan.
    async fn list_media_files_for_library(
        &self,
        library: LibraryId,
    ) -> StorageResult<Vec<MediaFile>>;

    /// The first and last path, in byte order, of the files beneath `work`
    /// at any depth: whatever all its files share is a prefix of both.
    async fn media_path_span(&self, work: WorkId) -> StorageResult<Option<(String, String)>>;

    // ---- Provider attributions -----------------------------------------
    /// Inserts or replaces `attribution`, whose `logo_mime` and `logo_digest`
    /// describe `logo`. `None` clears a previous logo.
    async fn upsert_provider_attribution(
        &self,
        attribution: &crate::domain::ProviderAttribution,
        logo: Option<&[u8]>,
    ) -> StorageResult<()>;
    /// Removes `provider`'s attribution, if it has one.
    async fn delete_provider_attribution(&self, provider: &str) -> StorageResult<()>;
    /// Every attribution, ordered by provider id.
    async fn list_provider_attributions(
        &self,
    ) -> StorageResult<Vec<crate::domain::ProviderAttribution>>;
    /// `provider`'s logo; `None` when it has no attribution or no logo.
    async fn provider_attribution_logo(
        &self,
        provider: &str,
    ) -> StorageResult<Option<crate::domain::AttributionLogo>>;

    // ---- Ratings -------------------------------------------------------
    /// Makes `ratings` everything `provider` says about `work`'s ratings:
    /// the rows `provider` reported before go, each of `ratings` replaces
    /// any row for its source (whichever plugin reported it), and `work`
    /// counts as rated by `provider` for
    /// [`Storage::identified_works_unrated_by`]. The work's
    /// `community_rating` is taken again from its rows, unless
    /// [`noflex_core::WorkField::CommunityRating`] is locked. Callers pass
    /// only [`noflex_core::providers::Rating::is_valid`] ratings, one per
    /// source. A missing work is [`StorageError::NotFound`].
    async fn replace_work_ratings(
        &self,
        work: WorkId,
        provider: &str,
        ratings: &[noflex_core::providers::Rating],
    ) -> StorageResult<()>;
    // ---- Fills ---------------------------------------------------------
    /// What providers other than the matching one filled in on `work`
    /// ([`crate::domain::WorkFill`]), by field.
    async fn work_fills(&self, work: WorkId) -> StorageResult<Vec<crate::domain::WorkFill>>;
    /// Makes `fills` everything recorded as filled on `work`, one per field
    /// (a later duplicate wins). A missing work is [`StorageError::NotFound`].
    async fn replace_work_fills(
        &self,
        work: WorkId,
        fills: &[crate::domain::WorkFill],
    ) -> StorageResult<()>;
    /// Where `work`'s overview is quoted from, when the provider that wrote
    /// it said ([`noflex_core::providers::TextSource`]).
    async fn work_overview_source(
        &self,
        work: WorkId,
    ) -> StorageResult<Option<noflex_core::providers::TextSource>>;
    /// Records where `work`'s overview is from, or forgets it with `None`.
    /// Whoever writes an overview writes its source with it. A missing work
    /// is [`StorageError::NotFound`].
    async fn set_work_overview_source(
        &self,
        work: WorkId,
        source: Option<&noflex_core::providers::TextSource>,
    ) -> StorageResult<()>;
    /// Queues `work` for providers to fill in, with a new ticket if it's
    /// queued already. A missing work is [`StorageError::NotFound`].
    async fn queue_work_fill(&self, work: WorkId) -> StorageResult<()>;
    /// Up to `limit` queued works, longest waiting first.
    async fn queued_work_fills(&self, limit: u32) -> StorageResult<Vec<crate::domain::QueuedFill>>;
    /// Takes `fill` off the queue unless its work was queued again since it
    /// was read; `true` when it was.
    async fn finish_work_fill(&self, fill: crate::domain::QueuedFill) -> StorageResult<bool>;
    /// `work`'s ratings: [`Storage::set_rating_sources`]' sources in their
    /// order, then the rest by source.
    async fn work_ratings(&self, work: WorkId) -> StorageResult<Vec<crate::domain::WorkRating>>;
    /// Which sources a work's `community_rating` is taken from, first
    /// preferred: the normalized rating of the first it has, else none.
    /// Sources not listed never supply it. Every work whose
    /// [`noflex_core::WorkField::CommunityRating`] isn't locked is
    /// rederived. A fresh store has none until the server sets them.
    async fn set_rating_sources(&self, sources: &[String]) -> StorageResult<()>;
    /// Works carrying at least one external id that `provider` hasn't rated through
    /// [`Storage::replace_work_ratings`], keyset-paginated by work id.
    /// Malformed cursors are a [`StorageError::InvalidInput`].
    async fn identified_works_unrated_by(
        &self,
        provider: &str,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>>;

    // ---- Images --------------------------------------------------------
    /// Inserts or replaces the row keyed by (target, kind, source); rows
    /// of the same kind from other sources are untouched.
    async fn upsert_image(&self, image: &Image) -> StorageResult<()>;
    /// The `kind` image of `target` from the first source in `order`
    /// holding one. Sources absent from `order` are never returned, so an
    /// empty `order` always yields `None`.
    async fn image(
        &self,
        target: ImageTarget,
        kind: ImageKind,
        order: &[ImageSource],
    ) -> StorageResult<Option<Image>>;
    /// The effective image of every kind attached to `target`, each
    /// resolved as [`Storage::image`] does, ordered by kind.
    async fn list_images(
        &self,
        target: ImageTarget,
        order: &[ImageSource],
    ) -> StorageResult<Vec<Image>>;
    /// Effective images in kind order, under each work's library artwork
    /// preference. Omits works with no effective images.
    async fn work_images(&self, works: &[WorkId]) -> StorageResult<HashMap<WorkId, Vec<Image>>>;
    /// Every image row of every source whose target is a work in
    /// `library`, ordered by work id, kind, then source. Edition and tag
    /// images are never included.
    async fn list_work_images_for_library(&self, library: LibraryId) -> StorageResult<Vec<Image>>;
    /// Removes the (`kind`, `source`) image of `target`. Returns `false`
    /// when there was no such row.
    async fn delete_image(
        &self,
        target: ImageTarget,
        kind: ImageKind,
        source: ImageSource,
    ) -> StorageResult<bool>;
    /// Works of `kind` with no `image`-kind row from any of `sources`,
    /// keyset-paginated by work id; a work drops out once such a row is
    /// upserted. Malformed cursors are a [`StorageError::InvalidInput`].
    async fn works_missing_image(
        &self,
        kind: WorkKind,
        image: ImageKind,
        sources: &[ImageSource],
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>>;
    /// Works carrying at least one external id and no image row of any kind from `source`,
    /// keyset-paginated by work id. A page may hold fewer than `limit`
    /// items while `next_cursor` is still set. Malformed cursors are a
    /// [`StorageError::InvalidInput`].
    async fn identified_works_missing_image_source(
        &self,
        source: ImageSource,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>>;

    // ---- Search: lexical + vector + hybrid -----------------------------
    /// The model the vector index was last told it belongs to.
    async fn active_embedding_model(&self) -> StorageResult<Option<EmbeddingModel>>;

    /// Records `model` as the one the index belongs to and returns the model it
    /// replaces, or `None` when it was already active. Vectors already stored
    /// under `model`'s namespace by anything else are deleted, since they can't be
    /// compared with its; other namespaces are kept for
    /// [`Storage::prune_embeddings`], so a brief change of model costs nothing.
    async fn activate_embedding_model(
        &self,
        model: &EmbeddingModel,
    ) -> StorageResult<Option<EmbeddingModel>>;

    /// Deletes every text vector outside `namespace`, returning how many.
    /// Photos' vectors aren't text vectors.
    async fn prune_embeddings(&self, namespace: &str) -> StorageResult<u64>;

    /// The remote embeddings API in use, if one is configured.
    async fn embedding_endpoint(&self) -> StorageResult<Option<EmbeddingEndpoint>>;

    /// Sets or, with `None`, clears the remote embeddings API.
    async fn set_embedding_endpoint(
        &self,
        endpoint: Option<&EmbeddingEndpoint>,
    ) -> StorageResult<()>;

    /// The model an administrator chose over the local embedder's built-in one.
    async fn local_embedding_model(&self) -> StorageResult<Option<LocalEmbeddingModel>>;

    /// Sets or, with `None`, clears the local embedder's model.
    async fn set_local_embedding_model(
        &self,
        model: Option<&LocalEmbeddingModel>,
    ) -> StorageResult<()>;

    /// Where an administrator set each kind of model to run, by workload id
    /// (`search`, `photos.faces`), over its default.
    async fn workload_devices(&self) -> StorageResult<Vec<(String, InferenceDevice)>>;

    /// Sets or, with `None`, clears `workload`'s entry in
    /// [`Self::workload_devices`].
    async fn set_workload_device(
        &self,
        workload: &str,
        device: Option<InferenceDevice>,
    ) -> StorageResult<()>;

    async fn search_lexical(
        &self,
        query: &str,
        filters: &SearchFilters,
        access_user_id: Option<UserId>,
        limit: u32,
    ) -> StorageResult<Vec<SearchHit>>;

    async fn upsert_embedding(
        &self,
        target: EmbeddingTarget,
        namespace: &str,
        model_id: &str,
        vector: &[f32],
    ) -> StorageResult<()>;

    async fn search_vector(
        &self,
        namespace: &str,
        query_vector: &[f32],
        filters: &SearchFilters,
        access_user_id: Option<UserId>,
        limit: u32,
    ) -> StorageResult<Vec<VectorHit>>;

    /// Works that have no embedding row for `namespace`, keyset-paginated
    /// by work id. Backfill sweeps page through this to find vectors to
    /// compute; a work drops out of the results after its first
    /// `upsert_embedding` for the namespace. Malformed cursors are a
    /// [`StorageError::InvalidInput`].
    async fn works_missing_embedding(
        &self,
        namespace: &str,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>>;

    /// Default-impl fuses lexical + vector results with RRF. Backends MAY
    /// override with an engine-native hybrid query (e.g. Turso's planned
    /// native hybrid).
    async fn search_hybrid(&self, query: &HybridQuery) -> StorageResult<Vec<SearchHit>> {
        crate::search::default_hybrid(self, query).await
    }

    // ---- Export jobs ---------------------------------------------------
    async fn create_export_job(&self, job: &ExportJob) -> StorageResult<()>;

    async fn get_export_job(&self, id: ExportJobId) -> StorageResult<Option<ExportJob>>;

    /// Keyset page of a user's export jobs, newest `(created_at, id)`
    /// first. `limit` is clamped to `1..=ITEM_PAGE_MAX`; a malformed
    /// cursor is [`StorageError::InvalidInput`](crate::StorageError::InvalidInput).
    async fn list_export_jobs(
        &self,
        user: UserId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<ExportJob>>;

    /// Atomically claims the oldest queued job or an expired running job.
    /// Expired jobs at `max_attempts` are failed before selecting a candidate.
    async fn claim_export_job(
        &self,
        worker_id: &str,
        lease_token: &str,
        now: OffsetDateTime,
        lease_expires_at: OffsetDateTime,
        max_attempts: u32,
    ) -> StorageResult<Option<ExportJobLease>>;

    /// Renews a lease and writes progress. `None` means the lease was lost;
    /// otherwise the returned state tells the worker whether to stop.
    async fn update_export_job_progress(
        &self,
        id: ExportJobId,
        lease_token: &str,
        progress: f32,
        lease_expires_at: OffsetDateTime,
    ) -> StorageResult<Option<ExportJobStatus>>;

    async fn complete_export_job(
        &self,
        id: ExportJobId,
        lease_token: &str,
        output_path: &str,
    ) -> StorageResult<bool>;

    async fn fail_export_job(
        &self,
        id: ExportJobId,
        lease_token: &str,
        error: &str,
    ) -> StorageResult<bool>;

    async fn cancel_claimed_export_job(
        &self,
        id: ExportJobId,
        lease_token: &str,
    ) -> StorageResult<bool>;

    /// Cancels queued work immediately or requests cancellation from the
    /// worker holding a running lease. Ownership is checked in the same write.
    async fn request_export_job_cancellation(
        &self,
        id: ExportJobId,
        owner: UserId,
    ) -> StorageResult<Option<ExportJobCancellation>>;

    async fn delete_export_job(&self, id: ExportJobId) -> StorageResult<()>;

    /// The newest finished copy of `edition` in `format`, whoever asked for it.
    /// One stream copy is as good as another, so a later job can share its file.
    async fn finished_export_job(
        &self,
        edition: EditionId,
        format: ExportFormat,
    ) -> StorageResult<Option<ExportJob>>;

    /// `user`'s own job for this, unless it failed or was cancelled.
    async fn user_export_job(
        &self,
        user: UserId,
        edition: EditionId,
        format: ExportFormat,
    ) -> StorageResult<Option<ExportJob>>;

    /// Whether any job still points at `output_path`.
    async fn export_output_in_use(&self, output_path: &str) -> StorageResult<bool>;

    // ---- Collections ---------------------------------------------------
    /// Insert a new collection row.
    async fn create_collection(&self, collection: &Collection) -> StorageResult<()>;

    /// Full-row write keyed by id. `NotFound` when the row is absent —
    /// the GQL update path read-modify-writes, so a missing row here
    /// means it was deleted between the read and the write.
    async fn update_collection(&self, collection: &Collection) -> StorageResult<()>;

    /// `NotFound` when the row was absent, so the GQL delete mutation
    /// can report whether anything was actually removed.
    async fn delete_collection(&self, id: CollectionId) -> StorageResult<()>;

    async fn get_collection(&self, id: CollectionId) -> StorageResult<Option<Collection>>;

    /// Collections ordered by `(sort_title, id)`.
    async fn list_collections(
        &self,
        library_id: LibraryId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Collection>>;

    /// Full ordered replace of a collection's membership: duplicates
    /// are dropped keeping the first occurrence, positions rewrite to
    /// `0..n`. `NotFound` when the collection is absent.
    async fn set_collection_items(&self, id: CollectionId, items: &[WorkId]) -> StorageResult<()>;

    /// A keyset page of the collection's visible works in membership order.
    /// A collection in a library the principal cannot see returns no items,
    /// even if the principal can see some of its member works.
    async fn collection_items(
        &self,
        id: CollectionId,
        principal: crate::RequestUser,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Work>>;

    // ---- Plugin-owned library data --------------------------------------
    /// Replace the tags `source` assigned in `namespace` on `work` with
    /// `tags`, creating any tag the namespace doesn't have yet. Repeating a
    /// call changes nothing. Assignments from other sources stay. A slug
    /// listed twice keeps its first entry. `NotFound` when `work` is absent.
    async fn set_source_tags(
        &self,
        work: WorkId,
        namespace: &str,
        source: &str,
        tags: &[SourceTag],
    ) -> StorageResult<()>;

    /// Create or replace the collections `sync.plugin_id` owns under
    /// `sync.key`: one per library among `sync.works`, holding that
    /// library's works in list order, and none for a library where an
    /// administrator detached the key's collection. Collections the key
    /// owned in libraries the list no longer reaches are deleted, so an
    /// empty list deletes them all. Returns what the key owns now.
    async fn sync_plugin_collection(
        &self,
        sync: &PluginCollectionSync,
    ) -> StorageResult<Vec<Collection>>;

    /// Make a plugin-owned collection a manual one, and remember its key so
    /// the plugin never recreates it in that library. Returns the
    /// collection as it is now. `NotFound` when absent, `InvalidInput` when
    /// it isn't plugin-owned.
    async fn detach_collection(&self, id: CollectionId) -> StorageResult<Collection>;

    /// Delete what `plugin_id` wrote to the library: every tag assignment
    /// sourced `plugin:<plugin_id>`, then any of those tags left with none,
    /// and the collections it owns. Detached collections, their remembered
    /// keys and imported user state are kept.
    async fn remove_plugin_data(&self, plugin_id: &str) -> StorageResult<PluginDataRemoval>;

    /// Apply `items` to `user`'s state as `source` saw it, in one
    /// transaction. Imports only add: a play counts when it's newer than
    /// the one recorded (or none was), and one within an hour of it is the
    /// same viewing reported twice, so it becomes the import's; a rating
    /// when its time is newer than
    /// the recorded one's, and a favorite when `true`. A newer play clears
    /// a saved position, and the play count becomes the larger of the
    /// recorded one and the item's (at least one). Whatever an item changes
    /// is marked as `source`'s, until this server changes it again. Works
    /// that no longer exist are skipped. Returns the works that changed.
    async fn import_user_state(
        &self,
        user: UserId,
        source: &str,
        items: &[UserStateImport],
    ) -> StorageResult<Vec<WorkId>>;

    /// A keyset page, by work id, of `user`'s state on works: everything
    /// played, rated or favorited, or with `since`, only what was played or
    /// rated at or after it.
    async fn user_state_history(
        &self,
        user: UserId,
        since: Option<OffsetDateTime>,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<UserStateEntry>>;

    /// Episodes numbered `episode` in season `season` of `series`, a
    /// multi-episode file counting for every number it spans.
    async fn episodes_numbered(
        &self,
        series: WorkId,
        season: u32,
        episode: u32,
    ) -> StorageResult<Vec<Work>>;

    /// Users holding any per-user secret for `plugin_id`: everyone who has
    /// linked an account through it.
    async fn plugin_linked_users(&self, plugin_id: &str) -> StorageResult<Vec<UserId>>;

    // ---- Playlists ------------------------------------------------------
    async fn create_playlist(&self, playlist: &Playlist) -> StorageResult<()>;

    /// Full-row write keyed by id. `NotFound` when the row is absent.
    async fn update_playlist(&self, playlist: &Playlist) -> StorageResult<()>;

    /// `NotFound` when the row was absent, so the GQL delete mutation
    /// can report whether anything was actually removed.
    async fn delete_playlist(&self, id: PlaylistId) -> StorageResult<()>;

    async fn get_playlist(&self, id: PlaylistId) -> StorageResult<Option<Playlist>>;

    /// The user's playlists ordered by `(title, id)`.
    async fn list_playlists(
        &self,
        owner: UserId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Playlist>>;

    /// Full ordered replace of a playlist's entries; same semantics as
    /// [`Storage::set_collection_items`]. A playlist item IS a play
    /// target — no separate item type. Entries `editor` can't see stay,
    /// each after the entry it followed (or first), so a listener's edit
    /// never drops what's hidden from them; an administrator, or `None`,
    /// replaces everything. Returns the playlist's new version.
    /// [`StorageError::Conflict`] when `expected_version` is given and the
    /// playlist has moved past it.
    async fn set_playlist_items(
        &self,
        id: PlaylistId,
        items: &[PlayTarget],
        expected_version: Option<i64>,
        editor: Option<crate::RequestUser>,
    ) -> StorageResult<i64>;

    /// A keyset page of visible entries in playlist order. Non-administrators
    /// must own the playlist or have it shared with them; anonymous callers
    /// are not supported.
    async fn playlist_items(
        &self,
        id: PlaylistId,
        principal: crate::RequestUser,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<PlayTarget>>;

    /// Appends new, distinct targets without reading the existing list.
    async fn append_playlist_items(
        &self,
        id: PlaylistId,
        items: &[PlayTarget],
    ) -> StorageResult<()>;

    /// Every file of the music tracks `user` can see: all of them with
    /// `tracks` `None`, else only those of `tracks`. In no order; a track
    /// with several files (editions, parts) has a row for each.
    async fn track_files(
        &self,
        user: UserId,
        tracks: Option<&[WorkId]>,
    ) -> StorageResult<Vec<crate::playlists::TrackFile>>;

    /// What `user` may do with playlist `id`: own it, or edit or listen to
    /// it as shared with them. `None` for anyone else, administrators too.
    async fn playlist_access(
        &self,
        id: PlaylistId,
        user: UserId,
    ) -> StorageResult<Option<crate::domain::PlaylistAccess>>;

    /// Who playlist `id` is shared with, first shared first.
    async fn playlist_shares(
        &self,
        id: PlaylistId,
    ) -> StorageResult<Vec<crate::domain::PlaylistShare>>;

    /// Share playlist `id` with `user`, to edit or to listen, or change how;
    /// sharing again keeps when it was first shared. Its owner can't be
    /// given it. [`StorageError::NotFound`] for a missing playlist or user.
    async fn share_playlist(
        &self,
        id: PlaylistId,
        user: UserId,
        can_edit: bool,
    ) -> StorageResult<()>;

    /// Stop sharing playlist `id` with `user`; the share removed, if there
    /// was one.
    async fn unshare_playlist(
        &self,
        id: PlaylistId,
        user: UserId,
    ) -> StorageResult<Option<crate::domain::PlaylistShare>>;

    /// Playlists shared with `user`, ordered by `(title, id)`.
    async fn list_shared_playlists(
        &self,
        user: UserId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Playlist>>;

    /// The people `user` shares playlists with or has them shared by, each
    /// once, most recent first: who to offer when sharing again.
    async fn playlist_share_contacts(&self, user: UserId) -> StorageResult<Vec<UserId>>;
}

/// A transaction handle. Mirrors a subset of `Storage`'s mutation methods so
/// services that batch writes can do so atomically.
#[async_trait]
pub trait Transaction: Send {
    async fn commit(self: Box<Self>) -> StorageResult<()>;
    async fn rollback(self: Box<Self>) -> StorageResult<()>;

    async fn upsert_work(&mut self, work: &Work) -> StorageResult<()>;
    async fn upsert_edition(&mut self, edition: &Edition) -> StorageResult<EditionId>;
    async fn upsert_media_file(&mut self, media: &MediaFile) -> StorageResult<()>;
    /// Upsert a scanned file and append its public occurrence in this transaction.
    /// The file's work must belong to `library`. Returns `None` for a Photos
    /// source, where the file is written but no occurrence is published.
    async fn upsert_scanned_media_file(
        &mut self,
        library: LibraryId,
        media: &MediaFile,
        id: crate::domain::PluginEventId,
    ) -> StorageResult<Option<crate::domain::ScannedMediaFileChange>>;
    /// Remove a scanned file and prune as [`Storage::remove_media_file_and_prune`] does,
    /// recording its previous scope before it is lost. A missing file or one
    /// no longer in `library` is left alone. Photos removals have no occurrence.
    async fn remove_scanned_media_file(
        &mut self,
        library: LibraryId,
        media: MediaFileId,
        id: crate::domain::PluginEventId,
    ) -> StorageResult<
        Option<(
            crate::domain::MediaRemoval,
            Option<crate::domain::ScannedMediaFileChange>,
        )>,
    >;
    /// Deletes `edition` if no media file references it, then prunes its
    /// now-empty work ancestry as
    /// [`Storage::remove_media_file_and_prune`] does. An edition that still
    /// has media files, or doesn't exist, is left alone and yields an empty
    /// removal.
    async fn prune_edition(
        &mut self,
        edition: EditionId,
    ) -> StorageResult<crate::domain::MediaRemoval>;
    /// [`Storage::set_edition_book`], in this transaction.
    async fn set_edition_book(
        &mut self,
        edition: EditionId,
        book: &EditionBook,
    ) -> StorageResult<()>;
    /// Record `info` as `album`'s release, replacing what was. An unknown
    /// work is a [`StorageError::Constraint`](crate::StorageError::Constraint).
    async fn set_music_album(&mut self, album: WorkId, info: &MusicAlbum) -> StorageResult<()>;
    /// Record `track` and its performers in credit order, replacing what
    /// was. An artist it no longer credits that's left with no album, no
    /// track and no other credit is deleted; those deleted are returned.
    async fn set_music_track(
        &mut self,
        track: &MusicTrack,
        artists: &[TrackArtist],
    ) -> StorageResult<Vec<WorkId>>;
    /// Delete `work` if it has no editions, children or credits, then its
    /// ancestry left empty the same way, as
    /// [`Transaction::prune_edition`] does above an edition. A work still in
    /// use is left alone and yields an empty removal.
    async fn prune_work(&mut self, work: WorkId) -> StorageResult<crate::domain::MediaRemoval>;
    async fn upsert_tag(&mut self, tag: &Tag) -> StorageResult<TagId>;
    async fn assign_tag(
        &mut self,
        tag: TagId,
        target: TagTarget,
        weight: f32,
        source: &str,
    ) -> StorageResult<()>;
    /// [`Storage::replace_provider_tags`], in this transaction.
    async fn replace_provider_tags(
        &mut self,
        target: TagTarget,
        source: &str,
        tags: &[ProviderTag],
        merge: TagMetadataMerge,
    ) -> StorageResult<Vec<TagId>>;

    async fn upsert_user(&mut self, user: &User) -> StorageResult<()>;
    async fn create_session(&mut self, session: &Session) -> StorageResult<()>;
    async fn upsert_image(&mut self, image: &crate::domain::Image) -> StorageResult<()>;
}

/// Run `f` inside a transaction. Commits on `Ok`, rolls back on `Err`.
///
/// The closure returns a boxed future whose lifetime is tied to the
/// `&mut dyn Transaction` borrow. The `for<'a>` HRTB + `+ 'a` on the
/// boxed future is what makes the variance work — without it, the
/// `&mut` borrow's invariance would force the returned future to a
/// shorter lifetime than the borrow, which the borrow checker rejects.
/// The `+ Send` keeps the future spawnable on the tokio runtime (used
/// by the scanner's watcher, where the scan runs on a background task).
pub async fn atomic<S, F, T>(storage: &S, f: F) -> StorageResult<T>
where
    S: Storage + ?Sized,
    F: for<'a> FnOnce(
        &'a mut (dyn Transaction + 'a),
    ) -> std::pin::Pin<Box<dyn Future<Output = StorageResult<T>> + Send + 'a>>,
{
    let mut tx: Box<dyn Transaction> = storage.begin().await?;
    let outcome = {
        let mut fut = f(tx.as_mut());
        fut.as_mut().await
    };
    match outcome {
        Ok(value) => {
            tx.commit().await?;
            Ok(value)
        }
        Err(err) => {
            // Don't mask the original error with a rollback failure —
            // operators care about the first one; the rollback failure
            // is at most worth a warning.
            if let Err(rb_err) = tx.rollback().await {
                tracing::warn!(error = %rb_err, "rollback after error failed");
            }
            Err(err)
        }
    }
}
