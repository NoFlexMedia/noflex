// SPDX-License-Identifier: AGPL-3.0-only
//
// Turso backend — the default. Wraps `turso::Database` behind the
// canonical `Storage` trait. SQL stays inside the `repo` submodules; this
// file is wiring only.

use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Duration};

use async_trait::async_trait;
use noflex_core::{
    AlbumCommentId, AlbumId, ApiKeyId, CollectionId, DeviceCodeId, EditionId, EmbeddingTarget,
    ExportJobId, ExternalId, ImageKind, LibraryId, MediaFileId, MediaRequestId, NotificationId,
    PhotoClusterId, PhotoDetectionId, PhotoFolderId, PhotoImportId, PlayTarget, PlaylistId,
    ProblemReportId, Segment, SegmentSource, SessionId, ShareLinkId, TagId, TagTarget, UserId,
    WatchRoomId, WorkId, WorkKind,
};
use noflex_storage::{
    domain::{
        AccountPurge, ActivityKind, ApiKey, AudioPrints, Chapter, ChaptersSource, Collection,
        DeviceCode, DeviceSeriesSubscription, Edition, EditionBook, EpisodeAudioPrints, ExportJob,
        ExportJobStatus, ExternalIdentity, Image, ImageSource, ImageTarget, Library, MediaFile,
        MediaRemoval, Playlist, PluginCollectionSync, PluginDataRemoval, PluginKvApply,
        PluginKvEntry, PluginKvOp, PluginKvScope, PluginKvUsage, PluginOverrideRow,
        PluginSettingWrite, PluginTaskPayload, PluginTaskState, ProviderTag, RefreshTokenLookup,
        ScanEvent, SegmentFetch, SeriesEpisodeEdition, ServerReset, Session, SourceTag, Tag,
        TagAssignment, TagMetadataMerge, TagSummary, TrickplayAsset, User, UserData,
        UserPluginSecret, UserPreference, UserRestrictions, UserStateEntry, UserStateImport,
        VideoScan, WatchRoom, WatchRoomMember, WatchRoomState, Work,
    },
    error::{StorageError, StorageResult},
    photo_edits::{EditRender, PhotoEdit, PhotoEditRecipe},
    photo_encryption::PhotoConversion,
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
    query::{
        HybridQuery, ItemPage, ListTagsQuery, ListWorksQuery, Page, PageCursor, SearchFilters,
        SearchMode, TagQuery,
    },
    reports::{FiledReport, ProblemCategory, ProblemReport, ReportEntry, ReportFilter},
    requests::{
        MediaRequest, Notification, RequestEvent, RequestFilter, RequestPolicyOverride, TitleMatch,
        WatchlistItem,
    },
    search::{HealthReport, SearchHit, VectorHit},
    store::{ExportJobCancellation, ExportJobLease, Storage, Transaction},
};
use time::OffsetDateTime;
use tokio::{
    fs,
    io::AsyncWrite,
    sync::{OwnedRwLockReadGuard, RwLock},
};
use transaction::Lane;
use turso::Value;

mod connection;
mod convert;
mod copy;
mod error;
mod migrate;
mod pool;
mod repo;
mod transaction;

pub use copy::{copy_database, side_files};

const DEFAULT_BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Runs `$operation`, a future over `$conn`, in one write transaction on
/// `$lane`: committed if it returns `Ok` and, when given a commit pattern,
/// its value matches that pattern. Losing a conflict to another writer runs
/// it again from the start, until the busy timeout passes, so `$operation`
/// must touch nothing but the database.
macro_rules! transact {
    ($store:expr, $lane:expr, |$conn:ident| $operation:expr $(, commit $commit:pat)?) => {{
        let mut retry = transaction::Retry::new($store.busy_timeout);
        loop {
            let attempt = async {
                let tx = transaction::begin(&$store.writers, &$store.gates, $lane).await?;
                let outcome = {
                    let $conn = tx.connection();
                    $operation.await
                };
                transact!(@finish tx, outcome $(, $commit)?)
            }
            .await;
            match attempt {
                Err(StorageError::Transient(reason)) if retry.wait().await => {
                    tracing::debug!(%reason, "write transaction conflicted, retrying");
                }
                attempt => break attempt,
            }
        }
    }};
    (@finish $tx:ident, $outcome:ident) => {
        $tx.finish($outcome).await
    };
    (@finish $tx:ident, $outcome:ident, $commit:pat) => {
        match $outcome {
            Ok(value) if !matches!(&value, $commit) => {
                Box::new($tx).rollback().await?;
                Ok(value)
            }
            outcome => $tx.finish(outcome).await,
        }
    };
}

#[cfg(test)]
mod photo_scale_tests;
mod photo_vectors;
#[cfg(test)]
mod shelf_scale_tests;
mod sonic_vectors;
mod vector_index;

#[derive(Clone, Debug)]
pub struct TursoOptions {
    pub reader_connections: usize,
    /// Connections write transactions run on, and so how many can be open at
    /// once.
    pub writer_connections: usize,
    /// How long a write keeps retrying conflicts, and a statement waits on a
    /// lock, before failing with [`StorageError::Transient`].
    pub busy_timeout: Duration,
    /// Encrypts the database at rest. A database opens only with the key it's
    /// sealed under, or plain without one; [`copy_database`] changes which.
    pub encryption_key: Option<[u8; 32]>,
}

impl Default for TursoOptions {
    fn default() -> Self {
        let parallelism = std::thread::available_parallelism().map_or(4, usize::from);
        Self {
            reader_connections: parallelism.clamp(2, 8),
            writer_connections: parallelism.clamp(2, 8),
            busy_timeout: DEFAULT_BUSY_TIMEOUT,
            encryption_key: None,
        }
    }
}

/// Turso-backed implementation of [`Storage`].
pub struct TursoStore {
    path: PathBuf,
    writers: pool::Pool,
    readers: pool::Pool,
    gates: transaction::Gates,
    busy_timeout: Duration,
    /// Whether the database was opened with a key, which a backup keeps.
    encrypted: bool,
    photo_vectors: photo_vectors::PhotoVectors,
    sonic_vectors: sonic_vectors::SonicVectors,
}

impl TursoStore {
    pub async fn open(path: impl Into<PathBuf>) -> StorageResult<Self> {
        Self::open_with_options(path, TursoOptions::default()).await
    }

    pub async fn open_with_options(
        path: impl Into<PathBuf>,
        options: TursoOptions,
    ) -> StorageResult<Self> {
        let path = path.into();
        let path_str = path
            .to_str()
            .ok_or_else(|| error::backend_msg("db path is not valid UTF-8"))?
            .to_string();
        let db = connection::build_database(&path_str, options.encryption_key.as_ref()).await?;
        let readers =
            pool::Pool::new(db.clone(), options.reader_connections, options.busy_timeout)?;
        let writers = pool::Pool::new(db, options.writer_connections, options.busy_timeout)?;
        Ok(Self {
            path,
            writers,
            readers,
            gates: transaction::Gates {
                schema: Arc::new(RwLock::new(())),
                gate: Arc::new(RwLock::new(())),
            },
            busy_timeout: options.busy_timeout,
            encrypted: options.encryption_key.is_some(),
            photo_vectors: photo_vectors::PhotoVectors::default(),
            sonic_vectors: sonic_vectors::SonicVectors::default(),
        })
    }

    /// Open an in-memory store. Used by tests.
    pub async fn open_temp() -> StorageResult<Self> {
        Self::open(":memory:").await
    }

    pub fn path(&self) -> &std::path::Path {
        &self.path
    }

    async fn reader(&self) -> StorageResult<(OwnedRwLockReadGuard<()>, pool::Lease)> {
        let schema = self.gates.schema.clone().read_owned().await;
        let conn = self.readers.acquire().await?;
        Ok((schema, conn))
    }
}

fn map_turso(err: turso::Error) -> StorageError {
    crate::error::map_turso(err)
}

fn escape_sql_string(s: &str) -> String {
    s.replace('\'', "''")
}

#[async_trait]
impl Storage for TursoStore {
    // ---- Lifecycle ------------------------------------------------------
    async fn migrate(&self) -> StorageResult<()> {
        let _schema = self.gates.schema.write().await;
        let conn = self.writers.acquire().await?;
        migrate::apply_all(&conn).await?;
        Ok(())
    }

    async fn health(&self) -> StorageResult<HealthReport> {
        let (_schema, conn) = self.reader().await?;
        let schema_version = migrate::schema_version(&conn).await.unwrap_or(0);
        Ok(HealthReport {
            backend: "turso".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            schema_version,
            healthy: true,
            notes: vec![],
        })
    }

    async fn backup_to(&self, writer: &mut (dyn AsyncWrite + Send + Unpin)) -> StorageResult<()> {
        let tmp = std::env::temp_dir().join(format!(
            "noflex-backup-{}-{}.db",
            std::process::id(),
            OffsetDateTime::now_utc().unix_timestamp_nanos()
        ));
        {
            let _schema = self.gates.schema.write().await;
            let conn = self.writers.acquire().await?;
            if self.encrypted {
                // `VACUUM INTO` writes its copy unencrypted. With every write
                // held off, a checkpoint leaves the whole database in its
                // file, sealed, and a copy of that is the backup.
                let mut rows = conn
                    .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
                    .await
                    .map_err(map_turso)?;
                while rows.next().await.map_err(map_turso)?.is_some() {}
                fs::copy(&self.path, &tmp)
                    .await
                    .map_err(|e| StorageError::Backend(Box::new(e)))?;
            } else {
                let sql = format!(
                    "VACUUM INTO '{}'",
                    escape_sql_string(&tmp.display().to_string())
                );
                conn.execute(&sql, ()).await.map_err(map_turso)?;
            }
        }
        let result = async {
            let bytes = fs::read(&tmp)
                .await
                .map_err(|e| StorageError::Backend(Box::new(e)))?;
            tokio::io::copy(&mut bytes.as_slice(), writer)
                .await
                .map_err(|e| StorageError::Backend(Box::new(e)))?;
            Ok(())
        }
        .await;
        let _ = fs::remove_file(&tmp).await;
        result
    }

    async fn begin(&self) -> StorageResult<Box<dyn Transaction>> {
        // The scanner's transactions insert and prune works, editions and media
        // files, which a concurrent writer could be referencing.
        let tx = transaction::begin(&self.writers, &self.gates, Lane::Serial).await?;
        Ok(Box::new(tx))
    }

    // ---- Works ----------------------------------------------------------
    async fn get_work(&self, id: WorkId) -> StorageResult<Option<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::works::get(&conn, id).await
    }
    async fn get_works(&self, ids: &[WorkId]) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::works::get_many(&conn, ids).await
    }
    async fn list_works(&self, q: &ListWorksQuery) -> StorageResult<ItemPage<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::list_works::list(&conn, q).await
    }
    async fn work_sections(
        &self,
        q: &ListWorksQuery,
    ) -> StorageResult<Vec<noflex_storage::WorkSection>> {
        let (_schema, conn) = self.reader().await?;
        repo::list_works::sections(&conn, q).await
    }
    async fn list_book_groups(
        &self,
        q: &noflex_storage::BookGroupsQuery,
    ) -> StorageResult<ItemPage<noflex_storage::domain::BookGroup>> {
        let (_schema, conn) = self.reader().await?;
        repo::book_shelf::groups(&conn, q).await
    }
    async fn work_facets(
        &self,
        q: &noflex_storage::WorkFacetsQuery,
    ) -> StorageResult<Vec<noflex_storage::WorkFacetValues>> {
        let (_schema, conn) = self.reader().await?;
        repo::work_filters::facets(&conn, q).await
    }
    async fn upsert_work(&self, work: &Work) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::works::upsert(
            conn, work
        ))
    }
    async fn delete_work(&self, id: WorkId) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::works::delete(conn, id))
    }
    async fn works_by_external_id(&self, id: &ExternalId) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::works::by_external_id(&conn, id).await
    }
    async fn visible_library_works_for_titles(
        &self,
        user: UserId,
        titles: &[TitleMatch],
    ) -> StorageResult<Vec<Option<Work>>> {
        let (_schema, conn) = self.reader().await?;
        repo::works::visible_library_works_for_titles(&conn, user, titles).await
    }
    async fn work_by_scan_key(&self, key: &str) -> StorageResult<Option<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::works::by_scan_key(&conn, key).await
    }

    // ---- Editions / Media files ----------------------------------------
    async fn editions_for_work(&self, work: WorkId) -> StorageResult<Vec<Edition>> {
        let (_schema, conn) = self.reader().await?;
        repo::editions::for_work(&conn, work).await
    }
    async fn work_runtimes(&self, works: &[WorkId]) -> StorageResult<HashMap<WorkId, i64>> {
        let (_schema, conn) = self.reader().await?;
        repo::editions::work_runtimes(&conn, works).await
    }
    async fn get_edition(&self, id: EditionId) -> StorageResult<Option<Edition>> {
        let (_schema, conn) = self.reader().await?;
        repo::editions::get(&conn, id).await
    }
    async fn get_editions(&self, ids: &[EditionId]) -> StorageResult<Vec<Edition>> {
        let (_schema, conn) = self.reader().await?;
        repo::editions::get_many(&conn, ids).await
    }
    async fn upsert_edition(&self, ed: &Edition) -> StorageResult<EditionId> {
        transact!(self, Lane::Concurrent, |conn| repo::editions::upsert(
            conn, ed
        ))
    }
    async fn delete_edition(&self, id: EditionId) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::editions::delete(conn, id))
    }
    async fn edition_book(&self, edition: EditionId) -> StorageResult<Option<EditionBook>> {
        let (_schema, conn) = self.reader().await?;
        repo::editions::book(&conn, edition).await
    }
    async fn music_albums(
        &self,
        albums: &[WorkId],
    ) -> StorageResult<HashMap<WorkId, noflex_storage::MusicAlbum>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::albums(&conn, albums).await
    }
    async fn artist_appearances(
        &self,
        artist: WorkId,
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::appearances(&conn, artist, user, limit).await
    }
    async fn artist_top_tracks(
        &self,
        artist: WorkId,
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::top_tracks(&conn, artist, user, limit).await
    }
    async fn play_queue(
        &self,
        id: noflex_core::PlayQueueId,
        owner: UserId,
    ) -> StorageResult<Option<noflex_storage::play_queue::PlayQueue>> {
        let (_schema, conn) = self.reader().await?;
        repo::play_queues::get(&conn, id, owner).await
    }
    async fn play_queue_items(
        &self,
        id: noflex_core::PlayQueueId,
        offset: u32,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::play_queue::QueueItem>> {
        let (_schema, conn) = self.reader().await?;
        repo::play_queues::items(&conn, id, offset, limit).await
    }
    async fn save_play_queue(
        &self,
        queue: &noflex_storage::play_queue::PlayQueue,
        items: Option<&noflex_storage::play_queue::QueueItems>,
        expected: Option<i64>,
    ) -> StorageResult<Option<noflex_storage::play_queue::PlayQueue>> {
        transact!(self, Lane::Concurrent, |conn| repo::play_queues::save(
            conn, queue, items, expected
        ))
    }
    async fn set_play_queue_position(
        &self,
        id: noflex_core::PlayQueueId,
        owner: UserId,
        item: u32,
        position_ms: i64,
    ) -> StorageResult<Option<noflex_storage::play_queue::PlayQueue>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::play_queues::set_position(conn, id, owner, item, position_ms)
        })
    }
    async fn list_play_queues(
        &self,
        owner: UserId,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::play_queue::PlayQueue>> {
        let (_schema, conn) = self.reader().await?;
        repo::play_queues::list(&conn, owner, limit).await
    }
    async fn delete_play_queue(
        &self,
        id: noflex_core::PlayQueueId,
        owner: UserId,
    ) -> StorageResult<Option<noflex_storage::play_queue::PlayQueue>> {
        transact!(self, Lane::Serial, |conn| repo::play_queues::delete(
            conn, id, owner
        ))
    }
    async fn listened_tracks(
        &self,
        user: UserId,
        from: OffsetDateTime,
        to: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::music::Listened>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::listened(&conn, user, from, to, limit).await
    }
    async fn set_provider_album_type(
        &self,
        album: WorkId,
        album_type: noflex_storage::music::AlbumType,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::music::set_provider_album_type(conn, album, album_type)
        })
    }
    async fn play_counts(&self, works: &[WorkId]) -> StorageResult<HashMap<WorkId, u64>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::play_counts(&conn, works).await
    }
    async fn music_tracks(
        &self,
        tracks: &[WorkId],
    ) -> StorageResult<HashMap<WorkId, noflex_storage::MusicTrack>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::tracks(&conn, tracks).await
    }
    async fn online_lyrics(
        &self,
        track: WorkId,
    ) -> StorageResult<Option<noflex_storage::music::OnlineLyrics>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::online_lyrics(&conn, track).await
    }
    async fn record_online_lyrics(
        &self,
        lyrics: &noflex_storage::music::OnlineLyrics,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::music::record_online_lyrics(conn, lyrics)
        })
    }
    async fn track_artists(
        &self,
        tracks: &[WorkId],
    ) -> StorageResult<HashMap<WorkId, Vec<noflex_storage::TrackArtist>>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::track_artists(&conn, tracks).await
    }
    async fn set_edition_book(&self, edition: EditionId, book: &EditionBook) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::editions::set_book(
            conn, edition, book
        ))
    }
    async fn set_edition_chapters(
        &self,
        edition: EditionId,
        chapters: &[Chapter],
        source: ChaptersSource,
        replacing: &[ChaptersSource],
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::editions::set_chapters(conn, edition, chapters, source, replacing)
        })
    }
    async fn media_files_for_edition(&self, edition: EditionId) -> StorageResult<Vec<MediaFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::media_files::for_edition(&conn, edition).await
    }
    async fn upsert_media_file(&self, mf: &MediaFile) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::media_files::upsert(
            conn, mf
        ))
    }
    async fn delete_media_file(&self, id: MediaFileId) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::media_files::delete(
            conn, id
        ))
    }
    async fn remove_media_file_and_prune(&self, id: MediaFileId) -> StorageResult<MediaRemoval> {
        transact!(self, Lane::Serial, |conn| {
            repo::media_files::remove_and_prune(conn, id)
        })
    }
    async fn media_file_by_path(&self, path: &str) -> StorageResult<Option<MediaFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::media_files::by_path(&conn, path).await
    }
    async fn media_file_by_id(&self, id: MediaFileId) -> StorageResult<Option<MediaFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::media_files::by_id(&conn, id).await
    }

    // ---- Downloaded subtitles --------------------------------------------
    async fn insert_downloaded_subtitle(
        &self,
        subtitle: &noflex_storage::domain::DownloadedSubtitle,
    ) -> StorageResult<noflex_storage::domain::DownloadedSubtitle> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::downloaded_subtitles::insert(conn, subtitle)
        })
    }
    async fn get_downloaded_subtitle(
        &self,
        id: noflex_core::DownloadedSubtitleId,
    ) -> StorageResult<Option<noflex_storage::domain::DownloadedSubtitle>> {
        let (_schema, conn) = self.reader().await?;
        repo::downloaded_subtitles::get(&conn, id).await
    }
    async fn downloaded_subtitles_for_media(
        &self,
        media: MediaFileId,
    ) -> StorageResult<Vec<noflex_storage::domain::DownloadedSubtitle>> {
        let (_schema, conn) = self.reader().await?;
        repo::downloaded_subtitles::for_media(&conn, media).await
    }
    async fn delete_downloaded_subtitle(
        &self,
        id: noflex_core::DownloadedSubtitleId,
    ) -> StorageResult<Option<noflex_storage::domain::DownloadedSubtitle>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::downloaded_subtitles::delete(conn, id)
        })
    }
    async fn touch_downloaded_subtitle(
        &self,
        id: noflex_core::DownloadedSubtitleId,
        at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::downloaded_subtitles::touch(conn, id, at)
        })
    }
    async fn delete_downloaded_subtitles_unused_since(
        &self,
        cutoff: OffsetDateTime,
    ) -> StorageResult<Vec<noflex_storage::domain::DownloadedSubtitle>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::downloaded_subtitles::delete_unused_since(conn, cutoff)
        })
    }

    // ---- Trickplay ------------------------------------------------------
    async fn get_trickplay(&self, edition: EditionId) -> StorageResult<Option<TrickplayAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::trickplay::get(&conn, edition).await
    }
    async fn upsert_trickplay(&self, asset: &TrickplayAsset) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::trickplay::upsert(
            conn, asset
        ))
    }
    async fn delete_trickplay(&self, edition: EditionId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::trickplay::delete(
            conn, edition
        ))
    }
    async fn editions_missing_trickplay(
        &self,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Edition>> {
        let (_schema, conn) = self.reader().await?;
        repo::trickplay::missing(&conn, limit, cursor.as_ref()).await
    }

    // ---- Segments -------------------------------------------------------
    async fn edition_segments(&self, edition: EditionId) -> StorageResult<Vec<Segment>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::for_edition(&conn, edition).await
    }
    async fn replace_edition_segments(
        &self,
        edition: EditionId,
        source: SegmentSource,
        segments: &[Segment],
    ) -> StorageResult<()> {
        repo::segments::validate(source, segments)?;
        transact!(self, Lane::Concurrent, |conn| repo::segments::replace(
            conn, edition, source, segments
        ))
    }
    async fn upsert_audio_prints(&self, prints: &AudioPrints) -> StorageResult<()> {
        transact!(
            self,
            Lane::Concurrent,
            |conn| repo::segments::upsert_prints(conn, prints)
        )
    }
    async fn delete_audio_prints(&self, edition: EditionId) -> StorageResult<()> {
        transact!(
            self,
            Lane::Concurrent,
            |conn| repo::segments::delete_prints(conn, edition)
        )
    }
    async fn editions_missing_audio_prints(
        &self,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Edition>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::missing_prints(&conn, limit, cursor.as_ref()).await
    }
    async fn series_audio_prints(&self, series: WorkId) -> StorageResult<Vec<EpisodeAudioPrints>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::for_series(&conn, series).await
    }
    async fn series_episode_editions(
        &self,
        series: WorkId,
    ) -> StorageResult<Vec<SeriesEpisodeEdition>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::series_episodes(&conn, series).await
    }
    async fn upsert_video_scan(&self, scan: &VideoScan) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::segments::upsert_scan(
            conn, scan
        ))
    }
    async fn delete_video_scans(&self, edition: EditionId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::segments::delete_scans(
            conn, edition
        ))
    }
    async fn editions_missing_video_scans(
        &self,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Edition>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::missing_scans(&conn, limit, cursor.as_ref()).await
    }
    async fn segment_fetch(&self, edition: EditionId) -> StorageResult<Option<SegmentFetch>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::fetch(&conn, edition).await
    }
    async fn record_segment_fetch(
        &self,
        fetch: &SegmentFetch,
        segments: Option<&[Segment]>,
    ) -> StorageResult<()> {
        if let Some(segments) = segments {
            repo::segments::validate(SegmentSource::Remote, segments)?;
        }
        transact!(self, Lane::Concurrent, |conn| repo::segments::record_fetch(
            conn, fetch, segments
        ))
    }
    async fn editions_due_for_segment_fetch(
        &self,
        now: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<EditionId>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::due_fetches(&conn, now, limit).await
    }
    async fn reset_segment_fetches(&self) -> StorageResult<u64> {
        transact!(
            self,
            Lane::Concurrent,
            |conn| repo::segments::reset_fetches(conn)
        )
    }
    async fn upsert_media_request(&self, request: &MediaRequest) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::requests::upsert(
            conn, request
        ))
    }
    async fn get_media_request(&self, id: MediaRequestId) -> StorageResult<Option<MediaRequest>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::get(&conn, id).await
    }
    async fn list_media_requests(
        &self,
        filter: &RequestFilter,
    ) -> StorageResult<Page<MediaRequest>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::list(&conn, filter).await
    }
    async fn recently_fulfilled_movie_requests(
        &self,
        user: UserId,
        since: OffsetDateTime,
        now: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<WorkId>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::recently_fulfilled_movies(&conn, user, since, now, limit).await
    }
    async fn open_media_requests(
        &self,
        kind: WorkKind,
        ids: &[ExternalId],
    ) -> StorageResult<Vec<MediaRequest>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::open_for(&conn, kind, ids).await
    }
    async fn first_visible_open_requests_for_titles(
        &self,
        user: noflex_storage::RequestUser,
        titles: &[TitleMatch],
    ) -> StorageResult<Vec<Option<MediaRequest>>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::first_visible_open_requests_for_titles(&conn, user, titles).await
    }
    async fn media_requests_due(
        &self,
        now: OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<MediaRequest>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::due(&conn, now, limit).await
    }
    async fn media_request_by_upstream(
        &self,
        plugin: &str,
        connection: &str,
        upstream_ref: &str,
    ) -> StorageResult<Option<MediaRequest>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::by_upstream(&conn, plugin, connection, upstream_ref).await
    }
    async fn count_user_requests(
        &self,
        user: UserId,
        kind: WorkKind,
        since: OffsetDateTime,
    ) -> StorageResult<u32> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::count_user(&conn, user, kind, since).await
    }
    async fn add_request_watcher(
        &self,
        request: MediaRequestId,
        user: UserId,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| repo::requests::add_watcher(
            conn, request, user
        ))
    }
    async fn request_watchers(&self, request: MediaRequestId) -> StorageResult<Vec<UserId>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::watchers(&conn, request).await
    }
    async fn append_request_event(&self, event: &RequestEvent) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::requests::append_event(
            conn, event
        ))
    }
    async fn request_events(&self, request: MediaRequestId) -> StorageResult<Vec<RequestEvent>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::events(&conn, request).await
    }
    async fn user_request_policy(
        &self,
        user: UserId,
    ) -> StorageResult<Option<RequestPolicyOverride>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::policy(&conn, user).await
    }
    async fn set_user_request_policy(
        &self,
        user: UserId,
        policy: Option<&RequestPolicyOverride>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::requests::set_policy(
            conn, user, policy
        ))
    }
    async fn file_problem_report(&self, report: &ProblemReport) -> StorageResult<FiledReport> {
        transact!(self, Lane::Serial, |conn| repo::reports::file(conn, report))
    }
    async fn get_problem_report(
        &self,
        id: ProblemReportId,
    ) -> StorageResult<Option<ProblemReport>> {
        let (_schema, conn) = self.reader().await?;
        repo::reports::get(&conn, id).await
    }
    async fn list_problem_reports(
        &self,
        filter: &ReportFilter,
    ) -> StorageResult<Page<ProblemReport>> {
        let (_schema, conn) = self.reader().await?;
        repo::reports::list(&conn, filter).await
    }
    async fn open_problem_report(
        &self,
        work: WorkId,
        category: ProblemCategory,
    ) -> StorageResult<Option<ProblemReport>> {
        let (_schema, conn) = self.reader().await?;
        repo::reports::open_for(&conn, work, category, None).await
    }
    async fn count_open_problem_reports(&self, viewer: UserId) -> StorageResult<u32> {
        let (_schema, conn) = self.reader().await?;
        repo::reports::count_open(&conn, viewer).await
    }
    async fn update_problem_report(
        &self,
        report: &ProblemReport,
        entry: &ReportEntry,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::reports::update(
            conn, report, entry
        ))
    }
    async fn append_report_entry(&self, entry: &ReportEntry) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::reports::append_entry(conn, entry)
        })
    }
    async fn report_entries(&self, report: ProblemReportId) -> StorageResult<Vec<ReportEntry>> {
        let (_schema, conn) = self.reader().await?;
        repo::reports::entries(&conn, report).await
    }
    async fn report_watchers(&self, report: ProblemReportId) -> StorageResult<Vec<UserId>> {
        let (_schema, conn) = self.reader().await?;
        repo::reports::watchers(&conn, report).await
    }
    async fn insert_notification(&self, notification: &Notification) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::requests::insert_notification(conn, notification)
        })
    }
    async fn list_notifications(
        &self,
        user: UserId,
        unread_only: bool,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Notification>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::notifications(&conn, user, unread_only, limit, cursor.as_ref()).await
    }
    async fn unread_notification_count(&self, user: UserId) -> StorageResult<u32> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::unread_count(&conn, user).await
    }
    async fn mark_notifications_read(
        &self,
        user: UserId,
        ids: &[NotificationId],
    ) -> StorageResult<u64> {
        transact!(self, Lane::Concurrent, |conn| repo::requests::mark_read(
            conn, user, ids
        ))
    }
    async fn upsert_watchlist_item(&self, item: &WatchlistItem) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::requests::upsert_watchlist(
            conn, item
        ))
    }
    async fn watchlist_item_matching(
        &self,
        user: UserId,
        kind: WorkKind,
        ids: &[ExternalId],
    ) -> StorageResult<Option<WatchlistItem>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::watchlist_matching(&conn, user, kind, ids).await
    }
    async fn watchlisted_titles(
        &self,
        user: UserId,
        titles: &[TitleMatch],
    ) -> StorageResult<Vec<bool>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::watchlisted_titles(&conn, user, titles).await
    }
    async fn remove_watchlist_item(
        &self,
        user: UserId,
        key: &str,
    ) -> StorageResult<Option<WatchlistItem>> {
        transact!(self, Lane::Serial, |conn| {
            repo::requests::remove_watchlist(conn, user, key)
        })
    }
    async fn watchlist(&self, user: UserId) -> StorageResult<Vec<WatchlistItem>> {
        let (_schema, conn) = self.reader().await?;
        repo::requests::watchlist(&conn, user).await
    }
    async fn integration_setting(&self, key: &str) -> StorageResult<Option<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::segments::integration_setting(&conn, key).await
    }
    async fn set_integration_setting(&self, key: &str, value: &str) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::segments::set_integration_setting(conn, key, value)
        })
    }

    // ---- Tags -----------------------------------------------------------
    async fn upsert_tag(&self, tag: &Tag) -> StorageResult<TagId> {
        transact!(self, Lane::Concurrent, |conn| repo::tags::upsert(conn, tag))
    }
    async fn get_tag(&self, id: TagId) -> StorageResult<Option<Tag>> {
        let (_schema, conn) = self.reader().await?;
        repo::tags::get_by_id(&conn, id).await
    }
    async fn list_tags(&self, q: &ListTagsQuery) -> StorageResult<ItemPage<TagSummary>> {
        let (_schema, conn) = self.reader().await?;
        repo::tags::list(&conn, q).await
    }
    async fn tag_by_slug(&self, ns: &str, slug: &str) -> StorageResult<Option<Tag>> {
        let (_schema, conn) = self.reader().await?;
        repo::tags::get_by_slug(&conn, ns, slug).await
    }
    async fn assign_tag_with_metadata(
        &self,
        tag: TagId,
        target: TagTarget,
        weight: f32,
        source: &str,
        metadata: &serde_json::Value,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::tags::assign(
            conn, tag, target, weight, source, metadata
        ))
    }
    async fn unassign_tag(&self, tag: TagId, target: TagTarget) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::tags::unassign(
            conn, tag, target
        ))
    }
    async fn replace_provider_tags(
        &self,
        target: TagTarget,
        source: &str,
        tags: &[ProviderTag],
        merge: TagMetadataMerge,
    ) -> StorageResult<Vec<TagId>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::tags::replace_provider_tags(conn, target, source, tags, merge)
        })
    }
    async fn tags_for_target(&self, target: TagTarget) -> StorageResult<Vec<Tag>> {
        let (_schema, conn) = self.reader().await?;
        repo::tags::tags_for_target(&conn, target).await
    }
    async fn tag_assignments_for_target(
        &self,
        target: TagTarget,
    ) -> StorageResult<Vec<TagAssignment>> {
        let (_schema, conn) = self.reader().await?;
        repo::tags::assignments_for_target(&conn, target).await
    }
    async fn search_works_by_tags(&self, q: &TagQuery) -> StorageResult<Page<WorkId>> {
        let (_schema, conn) = self.reader().await?;
        let Some(first) = q.include_tags.first() else {
            return Ok(Page::empty());
        };
        let page = repo::tags::search_works(&conn, *first, q.limit).await?;
        Ok(Page {
            items: page.items.into_iter().map(WorkId::from_uuid).collect(),
            next_cursor: page.next_cursor,
        })
    }

    // ---- Users / sessions ----------------------------------------------
    async fn get_user(&self, id: UserId) -> StorageResult<Option<User>> {
        let (_schema, conn) = self.reader().await?;
        repo::users::get(&conn, id).await
    }
    async fn get_user_by_username(&self, username: &str) -> StorageResult<Option<User>> {
        let (_schema, conn) = self.reader().await?;
        repo::users::get_by_username(&conn, username).await
    }
    async fn upsert_user(&self, user: &User) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::users::upsert(
            conn, user
        ))
    }
    async fn create_initial_admin(&self, user: &User) -> StorageResult<bool> {
        transact!(
            self,
            Lane::Serial,
            |conn| repo::users::create_initial_admin(conn, user)
        )
    }
    async fn set_user_avatar(
        &self,
        user: UserId,
        image: &[u8],
        at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::users::set_avatar(
            conn, user, image, at
        ))
    }
    async fn set_user_pin(&self, user: UserId, pin_hash: Option<&str>) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::users::set_pin(
            conn, user, pin_hash
        ))
    }
    async fn set_user_browses_people(&self, user: UserId, allowed: bool) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::users::set_browses_people(conn, user, allowed)
        })
    }
    async fn user_pin_hash(&self, user: UserId) -> StorageResult<Option<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::users::pin_hash(&conn, user).await
    }
    async fn user_avatar(&self, user: UserId) -> StorageResult<Option<Vec<u8>>> {
        let (_schema, conn) = self.reader().await?;
        repo::users::avatar(&conn, user).await
    }
    async fn delete_user_avatar(&self, user: UserId) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::users::delete_avatar(
            conn, user
        ))
    }
    async fn delete_user(&self, id: UserId) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::users::delete(conn, id))
    }
    async fn list_users(&self) -> StorageResult<Vec<User>> {
        let (_schema, conn) = self.reader().await?;
        repo::users::list_all(&conn).await
    }

    async fn delete_account(
        &self,
        user: UserId,
        at: OffsetDateTime,
    ) -> StorageResult<Option<AccountPurge>> {
        transact!(self, Lane::Serial, |conn| repo::erasure::delete_account(
            conn, user, at
        ))
    }
    async fn pending_account_purges(&self) -> StorageResult<Vec<AccountPurge>> {
        let (_schema, conn) = self.reader().await?;
        repo::erasure::pending_purges(&conn).await
    }
    async fn forget_user_activity(&self, user: UserId) -> StorageResult<u64> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::erasure::forget_activity(conn, user)
        })
    }
    async fn finish_account_purge(&self, user: UserId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::erasure::finish_purge(
            conn, user
        ))
    }
    async fn request_server_reset(
        &self,
        admin: UserId,
        reset: &ServerReset,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| repo::erasure::request_reset(
            conn, admin, reset
        ))
    }
    async fn pending_server_reset(&self) -> StorageResult<Option<ServerReset>> {
        let (_schema, conn) = self.reader().await?;
        repo::erasure::pending_reset(&conn).await
    }
    async fn erase_all_data(&self) -> StorageResult<()> {
        // Held as a migration holds it, so no query sees a table half emptied.
        let _schema = self.gates.schema.write().await;
        let conn = self.writers.acquire().await?;
        self.photo_vectors.clear();
        self.sonic_vectors.clear();
        repo::erasure::erase_all(&conn).await
    }
    async fn finish_server_reset(&self) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::erasure::finish_reset(conn))
    }

    async fn external_identity(
        &self,
        plugin_id: &str,
        issuer: &str,
        subject: &str,
    ) -> StorageResult<Option<ExternalIdentity>> {
        let (_schema, conn) = self.reader().await?;
        repo::external_identities::get(&conn, plugin_id, issuer, subject).await
    }

    async fn list_external_identities(&self, user: UserId) -> StorageResult<Vec<ExternalIdentity>> {
        let (_schema, conn) = self.reader().await?;
        repo::external_identities::list(&conn, user).await
    }

    async fn link_external_identity(&self, identity: &ExternalIdentity) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::external_identities::link(conn, identity)
        })
    }

    async fn unlink_external_identity(&self, user: UserId, plugin_id: &str) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::external_identities::unlink(conn, user, plugin_id)
        })
    }

    async fn list_user_preferences(&self, user: UserId) -> StorageResult<Vec<UserPreference>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_preferences::list(&conn, user).await
    }
    async fn set_user_preference(&self, preference: &UserPreference) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::user_preferences::set(
            conn, preference
        ))
    }
    async fn delete_user_preference(&self, user: UserId, key: &str) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::user_preferences::delete(conn, user, key)
        })
    }

    async fn create_session(&self, session: &Session) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::sessions::create(
            conn, session
        ))
    }
    async fn get_session(&self, id: SessionId) -> StorageResult<Option<Session>> {
        let (_schema, conn) = self.reader().await?;
        repo::sessions::get(&conn, id).await
    }
    async fn list_sessions_for_user(&self, user: UserId) -> StorageResult<Vec<Session>> {
        let (_schema, conn) = self.reader().await?;
        repo::sessions::list_for_user(&conn, user).await
    }
    async fn touch_session(&self, id: SessionId, at: OffsetDateTime) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::sessions::touch(
            conn, id, at
        ))
    }
    async fn revoke_session(&self, id: SessionId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::sessions::revoke(
            conn, id
        ))
    }
    async fn session_by_refresh_token(&self, hash: &str) -> StorageResult<RefreshTokenLookup> {
        let (_schema, conn) = self.reader().await?;
        repo::sessions::get_by_refresh_token(&conn, hash).await
    }
    async fn rotate_refresh_token(
        &self,
        session_id: SessionId,
        expected_hash: &str,
        new_hash: &str,
        new_expires_at: OffsetDateTime,
        now: OffsetDateTime,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::sessions::rotate_refresh_token(
                conn,
                session_id,
                expected_hash,
                new_hash,
                new_expires_at,
                now,
            )
        })
    }

    async fn lock_session(&self, id: SessionId, at: OffsetDateTime) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::sessions::lock(
            conn, id, at
        ))
    }
    async fn unlock_session(&self, id: SessionId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::sessions::unlock(
            conn, id
        ))
    }
    async fn record_pin_failure(&self, id: SessionId) -> StorageResult<u32> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::sessions::record_pin_failure(conn, id)
        })
    }

    async fn grant_library_access(&self, user: UserId, library: LibraryId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::library_access::grant(
            conn, user, library
        ))
    }
    async fn revoke_library_access(&self, user: UserId, library: LibraryId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::library_access::revoke(
            conn, user, library
        ))
    }
    async fn list_user_libraries(&self, user: UserId) -> StorageResult<Vec<LibraryId>> {
        let (_schema, conn) = self.reader().await?;
        repo::library_access::list_for_user(&conn, user).await
    }
    async fn visible_library_ids(&self, user: UserId) -> StorageResult<Vec<LibraryId>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::visible_library_ids(&conn, user).await
    }

    async fn get_photo_policy(&self, user: UserId) -> StorageResult<Option<PhotoPolicy>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::get_policy(&conn, user).await
    }
    async fn set_photo_policy(&self, policy: &PhotoPolicy) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::photos::set_policy(
            conn, policy
        ))
    }
    async fn create_photo_library(
        &self,
        library: &Library,
        photos: &PhotoLibrary,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::photos::create_library(
            conn, library, photos
        ))
    }
    async fn photo_library_of(&self, owner: UserId) -> StorageResult<Option<PhotoLibrary>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::library_of(&conn, owner).await
    }
    async fn get_photo_library(&self, library: LibraryId) -> StorageResult<Option<PhotoLibrary>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::get_library(&conn, library).await
    }
    async fn update_photo_library(&self, photos: &PhotoLibrary) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::photos::update_library(
            conn, photos
        ))
    }
    async fn photo_library_key(&self, library: LibraryId) -> StorageResult<Option<Vec<u8>>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::library_key(&conn, library).await
    }
    async fn init_photo_library_key(
        &self,
        library: LibraryId,
        wrapped: &[u8],
        key_check: &[u8; 32],
    ) -> StorageResult<Vec<u8>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photos::init_library_key(conn, library, wrapped, key_check)
        })
    }
    async fn photos_key_in_use(&self) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::key_in_use(&conn).await
    }
    async fn photo_usage(&self, library: LibraryId) -> StorageResult<PhotoUsage> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::usage(&conn, library).await
    }
    async fn begin_photo_upload(
        &self,
        upload: &PhotoUpload,
        quota_bytes: Option<u64>,
    ) -> StorageResult<UploadStart> {
        transact!(self, Lane::Serial, |conn| repo::photos::begin_upload(
            conn,
            upload,
            quota_bytes
        ))
    }
    async fn get_photo_upload(&self, id: MediaFileId) -> StorageResult<Option<PhotoUpload>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::get_upload(&conn, id).await
    }
    async fn delete_photo_upload(&self, id: MediaFileId) -> StorageResult<Option<PhotoUpload>> {
        transact!(self, Lane::Concurrent, |conn| repo::photos::delete_upload(
            conn, id
        ))
    }
    async fn stale_photo_uploads(&self, before: OffsetDateTime) -> StorageResult<Vec<PhotoUpload>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::stale_uploads(&conn, before).await
    }
    async fn commit_photo_upload(
        &self,
        upload: MediaFileId,
        asset: &NewPhotoAsset,
    ) -> StorageResult<PhotoCommit> {
        transact!(self, Lane::Serial, |conn| repo::photos::commit_upload(
            conn, upload, asset
        ))
    }
    async fn restore_photo_original(
        &self,
        upload: MediaFileId,
        file: &PhotoFile,
    ) -> StorageResult<WorkId> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_saver::restore_original(conn, upload, file)
        })
    }
    async fn get_photo_asset(&self, work: WorkId) -> StorageResult<Option<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::get_asset(&conn, work).await
    }
    async fn photo_original_file(&self, work: WorkId) -> StorageResult<Option<MediaFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::original_file(&conn, work).await
    }
    async fn photo_assets_to_derive(&self, limit: u32) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::assets_to_derive(&conn, limit).await
    }
    async fn record_photo_derivation(
        &self,
        work: WorkId,
        sealed: SealedUnder,
        derivation: &Derivation,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_locked::record_derivation(conn, work, sealed, derivation)
        })
    }
    async fn photo_derivative(
        &self,
        work: WorkId,
        kind: PhotoDerivativeKind,
        format: PhotoImageFormat,
    ) -> StorageResult<Option<PhotoDerivative>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::derivative(&conn, work, kind, format).await
    }
    async fn photo_stored_paths(&self, works: &[WorkId]) -> StorageResult<Vec<(WorkId, String)>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_versions::stored_paths(&conn, works).await
    }
    async fn record_photo_derivative(
        &self,
        derivative: &PhotoDerivative,
        sealed: SealedUnder,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_locked::record_derivative(conn, derivative, sealed)
        })
    }
    async fn photo_months(
        &self,
        viewer: UserId,
        scope: PhotoScope,
    ) -> StorageResult<Vec<PhotoMonth>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::months(&conn, viewer, scope).await
    }
    async fn photo_month_assets(
        &self,
        viewer: UserId,
        scope: PhotoScope,
        month: &str,
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::month_assets(&conn, viewer, scope, month).await
    }

    async fn change_photo_assets(
        &self,
        owner: UserId,
        works: &[WorkId],
        change: &PhotoChange,
    ) -> StorageResult<Vec<PhotoAsset>> {
        // A new time pairs the photo with others, which a concurrent purge
        // could be deleting.
        let lane = match change {
            PhotoChange::Edit { .. } => Lane::Serial,
            _ => Lane::Concurrent,
        };
        transact!(self, lane, |conn| {
            repo::photo_sharing::change_assets(conn, owner, works, change)
        })
    }
    async fn purge_trashed_photos(&self, purge: &TrashPurge) -> StorageResult<Vec<WorkId>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::purge_trashed(conn, purge)
        })
    }
    async fn create_photo_album(&self, album: &PhotoAlbum) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_sharing::create_album(conn, album)
        })
    }
    async fn get_photo_album(&self, album: AlbumId) -> StorageResult<Option<PhotoAlbum>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::get_album(&conn, album).await
    }
    async fn photo_albums_for(&self, user: UserId) -> StorageResult<Vec<PhotoAlbum>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::albums_for(&conn, user).await
    }
    async fn update_photo_album(&self, album: &PhotoAlbum) -> StorageResult<PhotoAlbum> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::update_album(conn, album)
        })
    }
    async fn delete_photo_album(&self, album: AlbumId) -> StorageResult<Option<PhotoAlbum>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::delete_album(conn, album)
        })
    }
    async fn photo_album_access(
        &self,
        album: AlbumId,
        user: UserId,
    ) -> StorageResult<Option<AlbumAccess>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::album_access(&conn, album, user).await
    }
    async fn photo_album_cover(
        &self,
        album: AlbumId,
        viewer: UserId,
    ) -> StorageResult<Option<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::album_cover(&conn, album, viewer).await
    }
    async fn add_photo_album_items(
        &self,
        album: AlbumId,
        by: UserId,
        works: &[WorkId],
        at: OffsetDateTime,
    ) -> StorageResult<Vec<WorkId>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::add_album_items(conn, album, by, works, at)
        })
    }
    async fn remove_photo_album_items(
        &self,
        album: AlbumId,
        by: UserId,
        works: &[WorkId],
    ) -> StorageResult<Vec<WorkId>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::remove_album_items(conn, album, by, works)
        })
    }
    async fn photo_album_members(&self, album: AlbumId) -> StorageResult<Vec<AlbumMember>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::album_members(&conn, album).await
    }
    async fn set_photo_album_member(&self, member: &AlbumMember) -> StorageResult<AlbumMember> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::set_album_member(conn, member)
        })
    }
    async fn remove_photo_album_member(
        &self,
        album: AlbumId,
        user: UserId,
        at: OffsetDateTime,
    ) -> StorageResult<Option<AlbumMember>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::remove_album_member(conn, album, user, at)
        })
    }
    async fn photo_album_activity(
        &self,
        album: AlbumId,
        limit: u32,
    ) -> StorageResult<Vec<AlbumActivity>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_social::feed(&conn, album, limit).await
    }
    async fn set_photo_album_like(
        &self,
        album: AlbumId,
        work: Option<WorkId>,
        user: UserId,
        liked: bool,
        at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_social::set_like(conn, album, work, user, liked, at)
        })
    }
    async fn photo_album_likes(
        &self,
        album: AlbumId,
        work: Option<WorkId>,
        viewer: UserId,
    ) -> StorageResult<Vec<AlbumLike>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_social::likes(&conn, album, work, viewer).await
    }
    async fn add_photo_album_comment(&self, comment: &AlbumComment) -> StorageResult<AlbumComment> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_social::add_comment(conn, comment)
        })
    }
    async fn photo_album_comments(
        &self,
        album: AlbumId,
        work: Option<WorkId>,
        viewer: UserId,
        limit: u32,
    ) -> StorageResult<Vec<AlbumComment>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_social::comments(&conn, album, work, viewer, limit).await
    }
    async fn delete_photo_album_comment(
        &self,
        comment: AlbumCommentId,
        by: UserId,
    ) -> StorageResult<Option<AlbumComment>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_social::delete_comment(conn, comment, by)
        })
    }
    async fn mark_photo_album_seen(
        &self,
        album: AlbumId,
        user: UserId,
        at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_social::mark_seen(conn, album, user, at)
        })
    }
    async fn photo_albums_unread(
        &self,
        user: UserId,
        albums: &[AlbumId],
    ) -> StorageResult<HashMap<AlbumId, AlbumUnread>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_social::unread_many(&conn, user, albums).await
    }
    async fn set_share_link_comments(&self, link: ShareLinkId, show: bool) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_social::set_link_comments(conn, link, show)
        })
    }
    async fn share_link_shows_comments(&self, link: ShareLinkId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_social::link_shows_comments(&conn, link).await
    }
    async fn share_link_comments(
        &self,
        link: ShareLinkId,
        limit: u32,
    ) -> StorageResult<Vec<AlbumComment>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_social::link_comments(&conn, link, limit).await
    }
    async fn set_partner_share(&self, share: &PartnerShare) -> StorageResult<PartnerShare> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::set_partner_share(conn, share)
        })
    }
    async fn set_partner_share_people(
        &self,
        owner: UserId,
        partner: UserId,
        people: &[PhotoClusterId],
    ) -> StorageResult<Option<PartnerShare>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::set_partner_share_people(conn, owner, partner, people)
        })
    }
    async fn partner_share_of(&self, owner: UserId) -> StorageResult<Option<PartnerShare>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::partner_share_of(&conn, owner).await
    }
    async fn partner_shares_to(&self, partner: UserId) -> StorageResult<Vec<PartnerShare>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::partner_shares_to(&conn, partner).await
    }
    async fn delete_partner_share(
        &self,
        owner: UserId,
        partner: UserId,
    ) -> StorageResult<Option<PartnerShare>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::delete_partner_share(conn, owner, partner)
        })
    }
    async fn set_partner_share_in_timeline(
        &self,
        owner: UserId,
        partner: UserId,
        in_timeline: bool,
    ) -> StorageResult<Option<PartnerShare>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_sharing::set_partner_in_timeline(conn, owner, partner, in_timeline)
        })
    }
    async fn create_share_link(&self, link: &ShareLink, works: &[WorkId]) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::create_link(conn, link, works)
        })
    }
    async fn get_share_link(&self, link: ShareLinkId) -> StorageResult<Option<ShareLink>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::get_link(&conn, link).await
    }
    async fn share_links_of(&self, owner: UserId) -> StorageResult<Vec<ShareLink>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::links_of(&conn, owner).await
    }
    async fn update_share_link(&self, link: &ShareLink) -> StorageResult<ShareLink> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_sharing::update_link(conn, link)
        })
    }
    async fn delete_share_link(&self, link: ShareLinkId) -> StorageResult<Option<ShareLink>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_sharing::delete_link(conn, link)
        })
    }
    async fn share_link_assets(&self, link: ShareLinkId) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::link_assets(&conn, link).await
    }
    async fn share_link_asset(
        &self,
        link: ShareLinkId,
        work: WorkId,
    ) -> StorageResult<Option<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_sharing::link_asset(&conn, link, work).await
    }
    async fn photo_checksums_present(
        &self,
        library: LibraryId,
        checksums: &[String],
        locked: bool,
        restore: bool,
    ) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::photos::checksums_present(&conn, library, checksums, locked, restore).await
    }
    async fn photo_device_assets_present(
        &self,
        library: LibraryId,
        device_asset_ids: &[String],
    ) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_devices::present(&conn, library, device_asset_ids).await
    }
    async fn photo_originals_held(
        &self,
        library: LibraryId,
        checksums: &[String],
    ) -> StorageResult<Vec<noflex_storage::photo_saver::PhotoHeldOriginal>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_devices::originals_held(&conn, library, checksums).await
    }

    async fn photo_locked_key(&self, library: LibraryId) -> StorageResult<Option<Vec<u8>>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_locked::locked_key(&conn, library).await
    }
    async fn create_photo_locked_folder(
        &self,
        library: LibraryId,
        wrapped: &[u8],
        key_check: &[u8; 32],
        at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_locked::create_folder(conn, library, wrapped, key_check, at)
        })
    }
    async fn replace_photo_locked_key(
        &self,
        library: LibraryId,
        wrapped: &[u8],
        at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_locked::replace_key(conn, library, wrapped, at)
        })
    }
    async fn reset_photo_locked_folder(&self, library: LibraryId) -> StorageResult<u32> {
        transact!(self, Lane::Serial, |conn| repo::photo_locked::reset_folder(
            conn, library
        ))
    }
    async fn locked_photo_assets(&self, library: LibraryId) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_locked::locked_assets(&conn, library).await
    }
    async fn locked_photo_assets_to_derive(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_locked::locked_assets_to_derive(&conn, library, limit).await
    }
    async fn photo_asset_files(&self, work: WorkId) -> StorageResult<PhotoAssetFiles> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_locked::asset_files(&conn, work).await
    }
    async fn move_photo_asset(
        &self,
        work: WorkId,
        to: SealedUnder,
        files: &[ResealedFile],
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::photo_locked::move_asset(
            conn, work, to, files
        ))
    }
    async fn photo_libraries_to_convert(&self) -> StorageResult<Vec<LibraryId>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_encryption::libraries_to_convert(&conn).await
    }
    async fn photo_assets_to_convert(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_encryption::assets_to_convert(&conn, library, limit).await
    }
    async fn photo_conversion(&self, library: LibraryId) -> StorageResult<PhotoConversion> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_encryption::conversion(&conn, library).await
    }
    async fn convert_photo_asset(
        &self,
        work: WorkId,
        to: SealedUnder,
        files: &[ResealedFile],
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_encryption::convert_asset(conn, work, to, files)
        })
    }
    async fn release_photo_library_key(&self, library: LibraryId) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_encryption::release_key(conn, library)
        })
    }
    async fn queue_photo_file_removals(&self, paths: &[String]) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_locked::queue_file_removals(conn, paths)
        })
    }
    async fn photo_file_removals(&self, limit: u32) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_locked::file_removals(&conn, limit).await
    }
    async fn forget_photo_file_removals(&self, paths: &[String]) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_locked::forget_file_removals(conn, paths)
        })
    }
    async fn photo_download_file(&self, work: WorkId) -> StorageResult<Option<MediaFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_locked::download_file(&conn, work).await
    }
    async fn create_photo_import(
        &self,
        import: &PhotoImport,
        archives: &[PhotoImportArchive],
        quota_bytes: Option<u64>,
    ) -> StorageResult<()> {
        // Serial: the quota and the one-receiving check read every import.
        transact!(self, Lane::Serial, |conn| {
            repo::photo_imports::create_import(conn, import, archives, quota_bytes)
        })
    }
    async fn stale_photo_imports(&self, before: OffsetDateTime) -> StorageResult<Vec<PhotoImport>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_imports::stale_imports(&conn, before).await
    }
    async fn get_photo_import(&self, import: PhotoImportId) -> StorageResult<Option<PhotoImport>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_imports::get_import(&conn, import).await
    }
    async fn photo_imports(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoImport>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_imports::imports(&conn, library, limit).await
    }
    async fn update_photo_import(&self, import: &PhotoImport) -> StorageResult<PhotoImportState> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_imports::update_import(conn, import)
        })
    }
    async fn next_queued_photo_import(&self) -> StorageResult<Option<PhotoImport>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_imports::next_queued(&conn).await
    }
    async fn requeue_running_photo_imports(&self) -> StorageResult<u32> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_imports::requeue_running(conn)
        })
    }
    async fn photo_import_archives(
        &self,
        import: PhotoImportId,
    ) -> StorageResult<Vec<PhotoImportArchive>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_imports::archives(&conn, import).await
    }
    async fn record_imported_photo_details(
        &self,
        work: WorkId,
        details: &ImportedPhotoDetails,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_imports::record_details(conn, work, details)
        })
    }
    async fn attach_photo_folder(&self, folder: &AttachedPhotoFolder) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_imports::attach_folder(conn, folder)
        })
    }
    async fn detach_photo_folder(
        &self,
        folder: PhotoFolderId,
    ) -> StorageResult<Option<AttachedPhotoFolder>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_imports::detach_folder(conn, folder)
        })
    }
    async fn get_attached_photo_folder(
        &self,
        folder: PhotoFolderId,
    ) -> StorageResult<Option<AttachedPhotoFolder>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_imports::get_folder(&conn, folder).await
    }
    async fn attached_photo_folders(
        &self,
        library: Option<LibraryId>,
    ) -> StorageResult<Vec<AttachedPhotoFolder>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_imports::folders(&conn, library).await
    }

    async fn photo_files(&self, work: WorkId) -> StorageResult<Vec<PhotoFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_saver::files(&conn, work).await
    }
    async fn add_photo_file(&self, file: &PhotoFile) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::photo_saver::add_file(
            conn, file
        ))
    }
    async fn photo_burst(&self, cover: WorkId) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_saver::burst(&conn, cover).await
    }
    async fn set_photo_fidelity(
        &self,
        library: LibraryId,
        works: &[WorkId],
        fidelity: Option<PhotoFidelity>,
        discard_at: OffsetDateTime,
    ) -> StorageResult<Vec<PhotoAsset>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_saver::set_fidelity(conn, library, works, fidelity, discard_at)
        })
    }
    async fn refresh_photo_fidelity(
        &self,
        library: LibraryId,
        discard_at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_saver::refresh_fidelity(conn, library, None, Some(discard_at))
        })
    }
    async fn photo_assets_to_optimize(
        &self,
        limit: u32,
        open_locked: &[LibraryId],
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_saver::assets_to_optimize(&conn, limit, open_locked).await
    }
    async fn record_photo_optimization(
        &self,
        work: WorkId,
        sealed: SealedUnder,
        optimization: &Optimization,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_locked::record_optimization(conn, work, sealed, optimization)
        })
    }
    async fn mark_photo_file_verified(&self, file: MediaFileId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_saver::mark_verified(conn, file)
        })
    }
    async fn record_photo_file_probe(
        &self,
        file: MediaFileId,
        probe: &serde_json::Value,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_video::record_probe(conn, file, probe)
        })
    }
    async fn photo_kept_original(
        &self,
        work: WorkId,
    ) -> StorageResult<Option<noflex_storage::PhotoKeptReason>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_saver::kept_original(&conn, work).await
    }
    async fn photo_originals_due(
        &self,
        now: OffsetDateTime,
        limit: u32,
        open_locked: &[LibraryId],
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_saver::originals_due(&conn, now, limit, open_locked).await
    }
    async fn discard_photo_originals(
        &self,
        work: WorkId,
        now: OffsetDateTime,
    ) -> StorageResult<Vec<PhotoFile>> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_saver::discard_originals(conn, work, now)
        })
    }

    async fn save_photo_edit(
        &self,
        work: WorkId,
        recipe: &PhotoEditRecipe,
        at: OffsetDateTime,
    ) -> StorageResult<PhotoEdit> {
        transact!(self, Lane::Concurrent, |conn| repo::photo_edits::save(
            conn, work, recipe, at
        ))
    }
    async fn get_photo_edit(&self, work: WorkId) -> StorageResult<Option<PhotoEdit>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_edits::get(&conn, work).await
    }
    async fn revert_photo_edit(&self, work: WorkId) -> StorageResult<Option<PhotoEdit>> {
        transact!(self, Lane::Serial, |conn| repo::photo_edits::revert(
            conn, work
        ))
    }
    async fn photo_edits_to_render(
        &self,
        limit: u32,
        locked_in: Option<LibraryId>,
    ) -> StorageResult<Vec<PhotoEdit>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_edits::to_render(&conn, limit, locked_in).await
    }
    async fn record_photo_edit_render(
        &self,
        work: WorkId,
        revision: i64,
        sealed: SealedUnder,
        render: &EditRender,
    ) -> StorageResult<bool> {
        transact!(
            self,
            Lane::Serial,
            |conn| repo::photo_locked::record_render(conn, work, revision, sealed, render)
        )
    }
    async fn photo_timeline_between(
        &self,
        library: LibraryId,
        ranges: &[(OffsetDateTime, OffsetDateTime)],
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_edits::timeline_between(&conn, library, ranges).await
    }
    async fn dismiss_photo_memory(
        &self,
        library: LibraryId,
        key: &str,
        at: OffsetDateTime,
        forget_before: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_edits::dismiss_memory(conn, library, key, at, forget_before)
        })
    }
    async fn dismissed_photo_memories(&self, library: LibraryId) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_edits::dismissed_memories(&conn, library).await
    }

    async fn photo_album_shares_location(&self, album: AlbumId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_privacy::album_shares_location(&conn, album).await
    }

    async fn set_photo_album_shares_location(
        &self,
        album: AlbumId,
        share: bool,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_privacy::set_album_location(conn, album, share)
        })
    }

    async fn partner_share_shows_location(&self, owner: UserId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_privacy::partner_shares_location(&conn, owner).await
    }

    async fn set_partner_share_location(
        &self,
        owner: UserId,
        partner: UserId,
        share: bool,
    ) -> StorageResult<Option<PartnerShare>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_privacy::set_partner_location(conn, owner, partner, share)
        })
    }

    async fn photo_location_shown(&self, viewer: UserId, work: WorkId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_privacy::location_shown(&conn, viewer, work).await
    }

    async fn photo_library_assets(&self, library: LibraryId) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_privacy::library_assets(&conn, library).await
    }

    async fn photo_own_album_items(
        &self,
        owner: UserId,
    ) -> StorageResult<Vec<(AlbumId, Vec<WorkId>)>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_privacy::own_album_items(&conn, owner).await
    }

    async fn photo_analysis_pending(
        &self,
        slots: &[AnalysisSlot],
        limit: u32,
        after: Option<WorkId>,
    ) -> StorageResult<Vec<PendingAnalysis>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::pending(&conn, slots, limit, after).await
    }

    async fn photo_analysis_progress(
        &self,
        library: LibraryId,
        slots: &[AnalysisSlot],
    ) -> StorageResult<Vec<SlotProgress>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::progress(&conn, library, slots).await
    }

    async fn record_photo_analysis(&self, record: &AnalysisRecord) -> StorageResult<()> {
        // Serial: it replaces detections other writes may be pointing at.
        let library = transact!(self, Lane::Serial, |conn| repo::photo_intelligence::record(
            conn, record
        ))?;
        if let Some((slot, vector)) = &record.semantic {
            self.photo_vectors
                .recorded(library, &slot.model, record.work_id, vector)
                .await;
        }
        Ok(())
    }

    async fn prune_photo_vectors(&self) -> StorageResult<u64> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::prune_vectors(conn)
        })
    }

    async fn photo_nearest(
        &self,
        library: LibraryId,
        namespace: &str,
        vector: &[f32],
        limit: u32,
    ) -> StorageResult<Vec<(WorkId, f32)>> {
        let (_schema, conn) = self.reader().await?;
        self.photo_vectors
            .nearest(&conn, library, namespace, vector, limit)
            .await
    }

    async fn photo_search_lists(
        &self,
        library: LibraryId,
        query: &PhotoSearchQuery,
    ) -> StorageResult<PhotoSearchLists> {
        let (_schema, conn) = self.reader().await?;
        let mut lists = repo::photo_intelligence::search_lists(&conn, library, query).await?;
        if let Some((namespace, vector)) = &query.vector {
            lists.semantic = self
                .photo_vectors
                .nearest(&conn, library, namespace, vector, query.limit)
                .await?;
        }
        Ok(lists)
    }

    async fn photo_assets_in(
        &self,
        library: LibraryId,
        ids: &[WorkId],
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::assets_in(&conn, library, ids).await
    }

    async fn photo_detection_vectors(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<DetectionVector>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::detection_vectors(&conn, library, kind, namespace).await
    }

    async fn photo_libraries_unclustered(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<LibraryId>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::libraries_unclustered(&conn, kind).await
    }

    async fn photo_detection_vector_page(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
        pool: DetectionPool,
        after: Option<PhotoDetectionId>,
        limit: u32,
    ) -> StorageResult<Vec<DetectionVector>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_clustering::page(&conn, library, kind, namespace, pool, after, limit).await
    }

    async fn refresh_photo_cluster_centroids(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        namespace: &str,
    ) -> StorageResult<Vec<ClusterCentroid>> {
        // Every change to a cluster's members writes its row, so one made
        // while this reads them conflicts with its write and it runs again.
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_clustering::refresh_centroids(conn, library, kind, namespace)
        })
    }

    async fn photo_clustering_states(
        &self,
        kind: DetectionKind,
    ) -> StorageResult<Vec<ClusteringState>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_clustering::states(&conn, kind).await
    }

    async fn apply_photo_cluster_plan(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        plan: &ClusterPlan,
    ) -> StorageResult<()> {
        // Serial: a correction made meanwhile must not be overwritten by a
        // plan read before it.
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::apply_plan(conn, library, kind, plan)
        })
    }

    async fn photo_clusters(
        &self,
        library: LibraryId,
        kind: DetectionKind,
        include_hidden: bool,
    ) -> StorageResult<Vec<PhotoCluster>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::clusters(&conn, library, Some(kind), None, include_hidden).await
    }

    async fn photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
    ) -> StorageResult<Option<PhotoCluster>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::cluster(&conn, library, cluster).await
    }

    async fn photo_cluster_assets(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::cluster_assets(&conn, library, cluster, limit, offset).await
    }

    async fn photo_detections_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<PhotoDetection>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::detections_of(&conn, library, work).await
    }

    async fn rename_photo_cluster(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        name: Option<&str>,
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::rename_cluster(conn, library, cluster, name)
        })
    }

    async fn set_photo_cluster_hidden(
        &self,
        library: LibraryId,
        cluster: PhotoClusterId,
        hidden: bool,
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::set_cluster_hidden(conn, library, cluster, hidden)
        })
    }

    async fn merge_photo_clusters(
        &self,
        library: LibraryId,
        target: PhotoClusterId,
        sources: &[PhotoClusterId],
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::merge_clusters(conn, library, target, sources)
        })
    }

    async fn split_photo_cluster(
        &self,
        library: LibraryId,
        detections: &[PhotoDetectionId],
    ) -> StorageResult<PhotoCluster> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::split_cluster(conn, library, detections)
        })
    }

    async fn reject_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
    ) -> StorageResult<PhotoDetection> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::reject_detection(conn, library, detection)
        })
    }

    async fn assign_photo_detection(
        &self,
        library: LibraryId,
        detection: PhotoDetectionId,
        cluster: PhotoClusterId,
    ) -> StorageResult<PhotoDetection> {
        transact!(self, Lane::Serial, |conn| {
            repo::photo_intelligence::assign_detection(conn, library, detection, cluster)
        })
    }

    async fn photo_places(&self, library: LibraryId) -> StorageResult<Vec<PhotoPlace>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::places(&conn, library).await
    }

    async fn photo_place_of(
        &self,
        library: LibraryId,
        work: WorkId,
    ) -> StorageResult<Vec<(u32, String)>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::place_of(&conn, library, work).await
    }

    async fn photo_place_assets(
        &self,
        library: LibraryId,
        place: TagId,
        limit: u32,
        offset: u32,
    ) -> StorageResult<Vec<PhotoAsset>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::place_assets(&conn, library, place, limit, offset).await
    }

    async fn photo_map_points(
        &self,
        library: LibraryId,
        limit: u32,
    ) -> StorageResult<Vec<PhotoMapPoint>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::map_points(&conn, library, limit).await
    }

    async fn photo_duplicate_pairs(&self, library: LibraryId) -> StorageResult<Vec<DuplicatePair>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_duplicates::pairs(&conn, library).await
    }

    async fn photo_duplicate_dismissals(
        &self,
        library: LibraryId,
    ) -> StorageResult<Vec<(WorkId, WorkId)>> {
        let (_schema, conn) = self.reader().await?;
        repo::photo_intelligence::dismissals(&conn, library).await
    }

    async fn dismiss_photo_duplicates(
        &self,
        library: LibraryId,
        works: &[WorkId],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::photo_intelligence::dismiss(conn, library, works)
        })
    }

    async fn get_user_restrictions(&self, user: UserId) -> StorageResult<Option<UserRestrictions>> {
        let (_schema, conn) = self.reader().await?;
        repo::restrictions::get(&conn, user).await
    }
    async fn set_user_restrictions(&self, restrictions: &UserRestrictions) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::restrictions::set(
            conn,
            restrictions
        ))
    }
    async fn delete_user_restrictions(&self, user: UserId) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::restrictions::delete(
            conn, user
        ))
    }
    async fn work_for_edition(&self, edition: EditionId) -> StorageResult<Option<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::restrictions::work_for_edition(&conn, edition).await
    }
    async fn work_for_media_file(&self, media: MediaFileId) -> StorageResult<Option<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::restrictions::work_for_media(&conn, media).await
    }
    async fn user_can_access_work(&self, user: UserId, work: WorkId) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::restrictions::can_access(&conn, user, work).await
    }
    async fn accessible_work_ids(
        &self,
        user: UserId,
        works: &[WorkId],
    ) -> StorageResult<Vec<WorkId>> {
        let (_schema, conn) = self.reader().await?;
        repo::restrictions::accessible_work_ids(&conn, user, works).await
    }

    async fn create_watch_room(&self, room: &WatchRoom) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::watch_rooms::create(
            conn, room
        ))
    }
    async fn get_watch_room(&self, id: WatchRoomId) -> StorageResult<Option<WatchRoom>> {
        let (_schema, conn) = self.reader().await?;
        repo::watch_rooms::get(&conn, id).await
    }
    async fn list_watch_rooms(&self, user: UserId) -> StorageResult<Vec<WatchRoom>> {
        let (_schema, conn) = self.reader().await?;
        repo::watch_rooms::list(&conn, user).await
    }
    async fn list_watch_room_members(
        &self,
        room: WatchRoomId,
    ) -> StorageResult<Vec<WatchRoomMember>> {
        let (_schema, conn) = self.reader().await?;
        repo::watch_rooms::members(&conn, room).await
    }
    async fn join_watch_room(&self, member: &WatchRoomMember) -> StorageResult<Option<WatchRoom>> {
        transact!(self, Lane::Serial, |conn| repo::watch_rooms::join(
            conn, member
        ))
    }
    async fn leave_watch_room(
        &self,
        room: WatchRoomId,
        user: UserId,
    ) -> StorageResult<Option<WatchRoom>> {
        transact!(self, Lane::Serial, |conn| repo::watch_rooms::leave(
            conn, room, user
        ))
    }
    async fn control_watch_room(
        &self,
        room: WatchRoomId,
        host: UserId,
        state: Option<WatchRoomState>,
        position_ms: Option<u64>,
        updated_at: OffsetDateTime,
    ) -> StorageResult<Option<WatchRoom>> {
        transact!(self, Lane::Concurrent, |conn| repo::watch_rooms::control(
            conn,
            room,
            host,
            state,
            position_ms,
            updated_at
        ))
    }
    async fn set_watch_room_media_file(
        &self,
        room: WatchRoomId,
        host: UserId,
        media_file_id: Option<MediaFileId>,
        updated_at: OffsetDateTime,
    ) -> StorageResult<Option<WatchRoom>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::watch_rooms::set_media_file(conn, room, host, media_file_id, updated_at)
        })
    }

    async fn list_all_sessions(&self) -> StorageResult<Vec<Session>> {
        let (_schema, conn) = self.reader().await?;
        repo::sessions::list_all(&conn).await
    }
    async fn count_user_sessions(&self, user: UserId) -> StorageResult<u32> {
        let (_schema, conn) = self.reader().await?;
        repo::sessions::count_user(&conn, user).await
    }
    async fn revoke_user_sessions(&self, user: UserId) -> StorageResult<u32> {
        transact!(self, Lane::Concurrent, |conn| repo::sessions::revoke_user(
            conn, user
        ))
    }
    async fn prune_sessions_before(&self, before: OffsetDateTime) -> StorageResult<u32> {
        transact!(self, Lane::Concurrent, |conn| repo::sessions::prune_before(
            conn, before
        ))
    }

    async fn create_api_key(
        &self,
        user_id: UserId,
        name: &str,
        key_hash: &str,
        scope: noflex_storage::domain::ApiKeyScope,
    ) -> StorageResult<ApiKey> {
        transact!(self, Lane::Concurrent, |conn| repo::api_keys::create(
            conn, user_id, name, key_hash, scope
        ))
    }
    async fn touch_api_key(&self, id: ApiKeyId, at: OffsetDateTime) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::api_keys::touch(
            conn, id, at
        ))
    }
    async fn api_key_by_hash(&self, key_hash: &str) -> StorageResult<Option<ApiKey>> {
        let (_schema, conn) = self.reader().await?;
        repo::api_keys::get_by_hash(&conn, key_hash).await
    }
    async fn get_api_key(&self, id: ApiKeyId) -> StorageResult<Option<ApiKey>> {
        let (_schema, conn) = self.reader().await?;
        repo::api_keys::get(&conn, id).await
    }
    async fn list_api_keys(&self, user_id: UserId) -> StorageResult<Vec<ApiKey>> {
        let (_schema, conn) = self.reader().await?;
        repo::api_keys::list_for_user(&conn, user_id).await
    }
    async fn revoke_api_key(&self, id: ApiKeyId) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::api_keys::revoke(
            conn, id
        ))
    }

    async fn create_device_code(&self, code: &DeviceCode) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::device_codes::create(
            conn, code
        ))
    }
    async fn device_code_by_code(&self, code: &str) -> StorageResult<Option<DeviceCode>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::device_codes::get_by_code(conn, code)
        })
    }
    async fn authorize_device_code(&self, code: &str, user_id: UserId) -> StorageResult<bool> {
        transact!(
            self,
            Lane::Concurrent,
            |conn| repo::device_codes::authorize(conn, code, user_id)
        )
    }
    async fn delete_device_code(&self, id: DeviceCodeId) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::device_codes::delete(
            conn, id
        ))
    }

    async fn user_data(&self, user: UserId, target: PlayTarget) -> StorageResult<UserData> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::get(&conn, user, target).await
    }
    async fn work_user_data(
        &self,
        user: UserId,
        works: &[WorkId],
    ) -> StorageResult<HashMap<WorkId, UserData>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::for_works(&conn, user, works).await
    }
    async fn record_playback_progress(
        &self,
        user: UserId,
        target: PlayTarget,
        position_ms: i64,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            data.position_ms = Some(position_ms);
            data.last_played = Some(time::OffsetDateTime::now_utc());
            repo::user_data::write(conn, user, target, &data).await
        })
    }
    async fn record_reading_progress(
        &self,
        user: UserId,
        target: PlayTarget,
        locator: &str,
        progress: f64,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            data.book_locator = Some(locator.to_string());
            data.book_progress = Some(progress);
            data.last_played = Some(time::OffsetDateTime::now_utc());
            repo::user_data::write(conn, user, target, &data).await
        })
    }
    async fn set_playback_speed(
        &self,
        user: UserId,
        target: PlayTarget,
        speed: Option<f64>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            data.playback_speed = speed;
            repo::user_data::write(conn, user, target, &data).await
        })
    }
    async fn subtitle_offsets(
        &self,
        user: UserId,
        media: MediaFileId,
    ) -> StorageResult<HashMap<String, i64>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::subtitle_offsets(&conn, user, media).await
    }
    async fn set_subtitle_offset(
        &self,
        user: UserId,
        media: MediaFileId,
        track_key: &str,
        offset_ms: i64,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::user_data::set_subtitle_offset(conn, user, media, track_key, offset_ms)
        })
    }
    async fn record_listen(
        &self,
        user: UserId,
        target: PlayTarget,
        at: time::OffsetDateTime,
        listened_ms: i64,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            let now = time::OffsetDateTime::now_utc();
            data.played = true;
            data.play_count = data.play_count.saturating_add(1);
            data.position_ms = None;
            data.last_played = Some(now);
            data.played_at = Some(now);
            repo::user_data::write(conn, user, target, &data).await?;
            repo::music::log_listen(conn, user, target, at, listened_ms).await
        })
    }
    async fn music_listens(
        &self,
        user: UserId,
        from: Option<time::OffsetDateTime>,
        to: time::OffsetDateTime,
    ) -> StorageResult<Vec<noflex_storage::music::MusicListen>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::listens(&conn, user, from, to).await
    }
    async fn listening_tops(
        &self,
        user: UserId,
        from: Option<time::OffsetDateTime>,
        to: time::OffsetDateTime,
        top: u32,
    ) -> StorageResult<noflex_storage::music::ListeningTops> {
        let (_schema, conn) = self.reader().await?;
        repo::music::listening_tops(&conn, user, from, to, top).await
    }
    async fn mark_played(
        &self,
        user: UserId,
        target: PlayTarget,
        played: bool,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            data.played = played;
            // Unwatched means starting over, not resuming.
            if !played {
                data.position_ms = None;
                data.book_locator = None;
                data.book_progress = None;
            }
            // Bumps on the 0 -> 1 transition only; re-marking after an
            // unmark, or repeat calls, leave play_count alone. A
            // watched-then-unwatched-then-watched-again sequence counts
            // as one play.
            if played && data.play_count == 0 {
                data.play_count = 1;
            }
            let now = time::OffsetDateTime::now_utc();
            data.last_played = Some(now);
            data.played_at = played.then_some(now);
            repo::user_data::write(conn, user, target, &data).await
        })
    }
    async fn set_favorite(
        &self,
        user: UserId,
        target: PlayTarget,
        favorite: bool,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            if favorite && !data.favorite {
                data.favorited_at = Some(time::OffsetDateTime::now_utc());
            }
            data.favorite = favorite;
            repo::user_data::write(conn, user, target, &data).await
        })
    }
    async fn set_track_hidden(
        &self,
        user: UserId,
        track: WorkId,
        hidden: bool,
    ) -> StorageResult<()> {
        let target = PlayTarget::Work(track);
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            data.hidden = hidden;
            repo::user_data::write(conn, user, target, &data).await
        })
    }
    async fn hidden_tracks(&self, user: UserId) -> StorageResult<Vec<WorkId>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::hidden_tracks(&conn, user).await
    }
    async fn set_rating(
        &self,
        user: UserId,
        target: PlayTarget,
        rating: Option<f32>,
        now: time::OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            data.rating = rating;
            repo::user_data::write(conn, user, target, &data).await?;
            repo::user_data::stamp_rated(conn, user, target, rating.map(|_| now)).await
        })
    }
    async fn continue_watching(
        &self,
        user: UserId,
        active_since: time::OffsetDateTime,
        limit: u32,
    ) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        let ids = repo::user_data::continue_watching(&conn, user, active_since, limit).await?;
        let mut out = Vec::with_capacity(ids.len());
        for chunk in ids.chunks(1_000) {
            out.extend(repo::works::get_many(&conn, chunk).await?);
        }
        Ok(out)
    }
    async fn create_invite(
        &self,
        invite: &noflex_storage::domain::Invite,
        token_hash: &str,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::multi_server::create_invite(conn, invite, token_hash)
        })
    }
    async fn list_invites(&self) -> StorageResult<Vec<noflex_storage::domain::Invite>> {
        let (_schema, conn) = self.reader().await?;
        repo::multi_server::list_invites(&conn).await
    }
    async fn consume_invite(
        &self,
        token_hash: &str,
        now: time::OffsetDateTime,
    ) -> StorageResult<Option<noflex_storage::domain::Invite>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::multi_server::consume_invite(conn, token_hash, now)
        })
    }
    async fn release_invite_use(&self, id: noflex_core::InviteId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::multi_server::release_invite_use(conn, id)
        })
    }
    async fn revoke_invite(
        &self,
        id: noflex_core::InviteId,
        now: time::OffsetDateTime,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::multi_server::revoke_invite(conn, id, now)
        })
    }
    async fn upsert_linked_server(
        &self,
        server: &noflex_storage::domain::LinkedServer,
    ) -> StorageResult<noflex_storage::domain::LinkedServer> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::multi_server::upsert_linked_server(conn, server)
        })
    }
    async fn linked_servers_for_user(
        &self,
        user: UserId,
    ) -> StorageResult<Vec<noflex_storage::domain::LinkedServer>> {
        let (_schema, conn) = self.reader().await?;
        repo::multi_server::linked_servers_for_user(&conn, user).await
    }
    async fn delete_linked_server(
        &self,
        user: UserId,
        id: noflex_core::LinkedServerId,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::multi_server::delete_linked_server(conn, user, id)
        })
    }
    async fn linked_server_origins(&self) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::multi_server::linked_origins(&conn).await
    }
    async fn apply_watch_state(
        &self,
        user: UserId,
        target: PlayTarget,
        played: bool,
        position_ms: Option<i64>,
        last_played: time::OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| async {
            let mut data = repo::user_data::get(conn, user, target).await?;
            if played && data.play_count == 0 {
                data.play_count = 1;
            }
            data.played = played;
            data.position_ms = position_ms;
            data.last_played = Some(last_played);
            data.played_at = if played {
                Some(data.played_at.map_or(last_played, |at| at.max(last_played)))
            } else {
                None
            };
            repo::user_data::write(conn, user, target, &data).await
        })
    }
    async fn episodes_after(
        &self,
        series: WorkId,
        season: i32,
        number: i32,
        limit: u32,
    ) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        let ids = repo::user_data::episodes_after(&conn, series, season, number, limit).await?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(work) = repo::works::get(&conn, id).await? {
                out.push(work);
            }
        }
        Ok(out)
    }
    async fn upsert_device(&self, device: &noflex_storage::domain::Device) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::devices::upsert(
            conn, device
        ))
    }
    async fn get_device(
        &self,
        id: noflex_core::DeviceId,
    ) -> StorageResult<Option<noflex_storage::domain::Device>> {
        let (_schema, conn) = self.reader().await?;
        repo::devices::get(&conn, id).await
    }
    async fn devices_for_user(
        &self,
        user: UserId,
    ) -> StorageResult<Vec<noflex_storage::domain::Device>> {
        let (_schema, conn) = self.reader().await?;
        repo::devices::for_user(&conn, user).await
    }
    async fn add_smart_transcode_mark(
        &self,
        mark: &noflex_storage::domain::SmartTranscodeMark,
    ) -> StorageResult<noflex_storage::domain::SmartTranscodeMark> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::smart_transcode_marks::add(conn, mark)
        })
    }
    async fn remove_smart_transcode_mark(
        &self,
        user: UserId,
        work: WorkId,
        device: Option<noflex_core::DeviceId>,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::smart_transcode_marks::remove(conn, user, work, device)
        })
    }
    async fn smart_transcode_marks_for_user(
        &self,
        user: UserId,
    ) -> StorageResult<Vec<noflex_storage::domain::SmartTranscodeMark>> {
        let (_schema, conn) = self.reader().await?;
        repo::smart_transcode_marks::for_user(&conn, user).await
    }
    async fn list_smart_transcode_marks(
        &self,
    ) -> StorageResult<Vec<noflex_storage::domain::SmartTranscodeMark>> {
        let (_schema, conn) = self.reader().await?;
        repo::smart_transcode_marks::list(&conn).await
    }
    async fn record_smart_transcode_plan(
        &self,
        mark: &noflex_storage::domain::SmartTranscodeMark,
        outcome: noflex_storage::domain::SmartTranscodeOutcome,
        media_file_ids: &[noflex_core::MediaFileId],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::smart_transcode_marks::record_plan(conn, mark, outcome, media_file_ids)
        })
    }
    async fn devices_wanting_versions(&self) -> StorageResult<Vec<noflex_storage::domain::Device>> {
        let (_schema, conn) = self.reader().await?;
        repo::devices::wanting_versions(&conn).await
    }
    async fn delete_device(&self, user: UserId, id: noflex_core::DeviceId) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| repo::devices::delete(
            conn, user, id
        ))
    }
    async fn device_series_subscriptions(
        &self,
        device: noflex_core::DeviceId,
    ) -> StorageResult<Vec<DeviceSeriesSubscription>> {
        let (_schema, conn) = self.reader().await?;
        repo::devices::subscriptions(&conn, device).await
    }
    async fn set_device_series_subscription(
        &self,
        owner: UserId,
        subscription: &DeviceSeriesSubscription,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| {
            repo::devices::set_subscription(conn, owner, subscription)
        })
    }
    async fn remove_device_series_subscription(
        &self,
        owner: UserId,
        device: noflex_core::DeviceId,
        series: WorkId,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| {
            repo::devices::remove_subscription(conn, owner, device, series)
        })
    }
    async fn enqueue_optimized_version(
        &self,
        version: &noflex_storage::domain::OptimizedVersion,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::enqueue(conn, version)
        })
    }
    async fn mark_optimized_version_unwanted(
        &self,
        id: noflex_core::OptimizedVersionId,
        at: OffsetDateTime,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::mark_unwanted(conn, id, at)
        })
    }
    async fn get_optimized_version(
        &self,
        id: noflex_core::OptimizedVersionId,
    ) -> StorageResult<Option<noflex_storage::domain::OptimizedVersion>> {
        let (_schema, conn) = self.reader().await?;
        repo::optimized_versions::get(&conn, id).await
    }
    async fn optimized_versions_for_media(
        &self,
        media: MediaFileId,
    ) -> StorageResult<Vec<noflex_storage::domain::OptimizedVersion>> {
        let (_schema, conn) = self.reader().await?;
        repo::optimized_versions::for_media(&conn, media).await
    }
    async fn list_optimized_versions(
        &self,
    ) -> StorageResult<Vec<noflex_storage::domain::OptimizedVersion>> {
        let (_schema, conn) = self.reader().await?;
        repo::optimized_versions::list(&conn).await
    }
    async fn optimized_versions_page(
        &self,
        status: Option<noflex_storage::domain::OptimizedVersionStatus>,
        limit: u32,
        after: Option<noflex_storage::PageCursor>,
    ) -> StorageResult<noflex_storage::ItemPage<noflex_storage::domain::OptimizedVersion>> {
        let (_schema, conn) = self.reader().await?;
        repo::optimized_versions::page(&conn, status, limit, after).await
    }
    async fn optimized_version_stats(
        &self,
    ) -> StorageResult<noflex_storage::domain::OptimizedVersionStats> {
        let (_schema, conn) = self.reader().await?;
        repo::optimized_versions::stats(&conn).await
    }
    async fn claim_optimized_version(
        &self,
    ) -> StorageResult<Option<noflex_storage::domain::OptimizedVersion>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::claim(conn)
        })
    }
    async fn update_optimized_version(
        &self,
        version: &noflex_storage::domain::OptimizedVersion,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::update(conn, version)
        })
    }
    async fn delete_optimized_version(
        &self,
        id: noflex_core::OptimizedVersionId,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::delete(conn, id)
        })
    }
    async fn requeue_running_optimized_versions(&self) -> StorageResult<u64> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::requeue_running(conn)
        })
    }
    async fn tonemap_curve(&self) -> StorageResult<Option<noflex_core::TonemapCurve>> {
        let (_schema, conn) = self.reader().await?;
        repo::optimized_versions::tonemap_curve(&conn).await
    }
    async fn set_tonemap_curve(
        &self,
        curve: Option<noflex_core::TonemapCurve>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::set_tonemap_curve(conn, curve)
        })
    }
    async fn smart_transcoding_settings(
        &self,
    ) -> StorageResult<noflex_storage::domain::SmartTranscodingSettings> {
        let (_schema, conn) = self.reader().await?;
        repo::optimized_versions::settings(&conn).await
    }
    async fn set_smart_transcoding_settings(
        &self,
        settings: &noflex_storage::domain::SmartTranscodingSettings,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::optimized_versions::set_settings(conn, settings)
        })
    }
    async fn downloads_allowed(&self) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::server_settings::downloads_allowed(&conn).await
    }
    async fn set_downloads_allowed(&self, allowed: bool) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::server_settings::set_downloads_allowed(conn, allowed)
        })
    }
    async fn local_urls(&self) -> StorageResult<Option<Vec<String>>> {
        let (_schema, conn) = self.reader().await?;
        repo::server_settings::local_urls(&conn).await
    }
    async fn set_local_urls(&self, urls: Option<Vec<String>>) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::server_settings::set_local_urls(conn, urls.as_deref())
        })
    }
    async fn background_priority(
        &self,
    ) -> StorageResult<Option<noflex_storage::BackgroundPriority>> {
        let (_schema, conn) = self.reader().await?;
        repo::server_settings::background_priority(&conn).await
    }
    async fn set_background_priority(
        &self,
        priority: Option<noflex_storage::BackgroundPriority>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::server_settings::set_background_priority(conn, priority)
        })
    }
    async fn enabled_models(&self) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::server_settings::enabled_models(&conn).await
    }
    async fn set_enabled_models(&self, models: Vec<String>) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::server_settings::set_enabled_models(conn, &models)
        })
    }
    async fn disabled_plugins(&self) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::server_settings::disabled_plugins(&conn).await
    }
    async fn set_disabled_plugins(&self, plugins: Vec<String>) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::server_settings::set_disabled_plugins(conn, &plugins)
        })
    }
    async fn photo_video_policy(&self) -> StorageResult<noflex_storage::PhotoVideoPolicy> {
        let (_schema, conn) = self.reader().await?;
        repo::server_settings::photo_video_policy(&conn).await
    }
    async fn set_photo_video_policy(
        &self,
        policy: &noflex_storage::PhotoVideoPolicy,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::server_settings::set_photo_video_policy(conn, policy)
        })
    }
    async fn content_category_counts(
        &self,
        access_user_id: Option<UserId>,
    ) -> StorageResult<Vec<noflex_storage::domain::ContentCategoryCount>> {
        let (_schema, conn) = self.reader().await?;
        repo::list_works::content_category_counts(&conn, access_user_id).await
    }
    async fn watched_top_level_works(
        &self,
        user: UserId,
    ) -> StorageResult<Vec<noflex_storage::domain::WatchedWork>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::watched_top_level_works(&conn, user).await
    }
    async fn work_features(
        &self,
        kinds: &[WorkKind],
        tag_namespaces: &[&str],
        access_user_id: Option<UserId>,
    ) -> StorageResult<Vec<noflex_storage::domain::WorkFeatures>> {
        let (_schema, conn) = self.reader().await?;
        repo::list_works::work_features(&conn, kinds, tag_namespaces, access_user_id).await
    }
    async fn category_work_ids(
        &self,
        category: noflex_storage::domain::ContentCategory,
        access_user_id: Option<UserId>,
    ) -> StorageResult<Vec<WorkId>> {
        let (_schema, conn) = self.reader().await?;
        repo::list_works::category_work_ids(&conn, category, access_user_id).await
    }
    async fn active_embedding_model(
        &self,
    ) -> StorageResult<Option<noflex_storage::domain::EmbeddingModel>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::active_embedding_model(&conn).await
    }
    async fn activate_embedding_model(
        &self,
        model: &noflex_storage::domain::EmbeddingModel,
    ) -> StorageResult<Option<noflex_storage::domain::EmbeddingModel>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::search::activate_embedding_model(conn, model)
        })
    }
    async fn prune_embeddings(&self, namespace: &str) -> StorageResult<u64> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::search::prune_embeddings(conn, namespace)
        })
    }
    async fn embedding_endpoint(
        &self,
    ) -> StorageResult<Option<noflex_storage::domain::EmbeddingEndpoint>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::embedding_endpoint(&conn).await
    }
    async fn set_embedding_endpoint(
        &self,
        endpoint: Option<&noflex_storage::domain::EmbeddingEndpoint>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::search::set_embedding_endpoint(conn, endpoint)
        })
    }
    async fn local_embedding_model(
        &self,
    ) -> StorageResult<Option<noflex_storage::domain::LocalEmbeddingModel>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::local_embedding_model(&conn).await
    }
    async fn set_local_embedding_model(
        &self,
        model: Option<&noflex_storage::domain::LocalEmbeddingModel>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::search::set_local_embedding_model(conn, model)
        })
    }
    async fn workload_devices(
        &self,
    ) -> StorageResult<Vec<(String, noflex_storage::domain::InferenceDevice)>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::workload_devices(&conn).await
    }
    async fn set_workload_device(
        &self,
        workload: &str,
        device: Option<noflex_storage::domain::InferenceDevice>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::search::set_workload_device(conn, workload, device)
        })
    }
    async fn delete_work_embeddings(&self, work: WorkId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::search::delete_work_embeddings(conn, work)
        })
    }
    async fn work_embeddings(
        &self,
        namespace: &str,
        works: &[WorkId],
    ) -> StorageResult<Vec<(WorkId, Vec<f32>)>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::work_embeddings(&conn, namespace, works).await
    }

    // ---- Libraries / scans ---------------------------------------------
    async fn list_libraries(&self) -> StorageResult<Vec<Library>> {
        let (_schema, conn) = self.reader().await?;
        repo::libraries::list_all(&conn).await
    }
    async fn upsert_library(&self, library: &Library) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::libraries::upsert(
            conn, library
        ))
    }
    async fn delete_library(&self, id: LibraryId) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::libraries::delete(conn, id))
    }
    async fn plugin_event_library_name(&self, library: LibraryId) -> StorageResult<Option<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_events::library_name(&conn, library).await
    }
    async fn complete_scan(
        &self,
        id: noflex_storage::domain::PluginEventId,
        event: &ScanEvent,
        works: &noflex_storage::domain::ScanChanges,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| repo::scan_events::complete(
            conn, id, event, works
        ))
    }

    async fn claim_plugin_event(
        &self,
        plugin: &str,
        topic: noflex_storage::domain::DurableTopic,
        now: OffsetDateTime,
    ) -> StorageResult<Option<noflex_storage::domain::PluginEventDelivery>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_events::claim(&conn, plugin, topic, now).await
    }

    async fn settle_plugin_event(
        &self,
        plugin: &str,
        topic: noflex_storage::domain::DurableTopic,
        delivery: &noflex_storage::domain::PluginEventDelivery,
        disposition: noflex_storage::domain::PluginEventDisposition,
        now: OffsetDateTime,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::plugin_events::settle(
            conn,
            plugin,
            topic,
            delivery,
            disposition,
            now
        ))
    }

    async fn prune_plugin_events(
        &self,
        now: OffsetDateTime,
        subscribers: &[(&str, noflex_storage::domain::DurableTopic)],
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::plugin_events::prune(
            conn,
            now,
            subscribers
        ))
    }

    async fn upsert_plugin_override(
        &self,
        plugin_id: &str,
        hook: &str,
        work_kind: &str,
        priority: i32,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::plugin_overrides::upsert(conn, plugin_id, hook, work_kind, priority)
        })
    }

    async fn list_plugin_overrides(&self) -> StorageResult<Vec<PluginOverrideRow>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_overrides::list(&conn).await
    }

    async fn delete_plugin_override(
        &self,
        plugin_id: &str,
        hook: &str,
        work_kind: &str,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::plugin_overrides::delete(conn, plugin_id, hook, work_kind)
        })
    }

    async fn plugin_grants(&self) -> StorageResult<Vec<(String, noflex_storage::PluginGrant)>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_grants::list(&conn).await
    }

    async fn set_plugin_grant(
        &self,
        plugin_id: &str,
        grant: &noflex_storage::PluginGrant,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::plugin_grants::set(
            conn, plugin_id, grant
        ))
    }

    async fn plugin_webhook(
        &self,
        selector: &str,
    ) -> StorageResult<Option<noflex_storage::domain::PluginWebhook>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_webhooks::by_selector(&conn, selector).await
    }

    async fn user_plugin_webhooks(
        &self,
        user: UserId,
    ) -> StorageResult<Vec<noflex_storage::domain::PluginWebhook>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_webhooks::for_user(&conn, user).await
    }

    async fn put_plugin_webhook(
        &self,
        webhook: &noflex_storage::domain::PluginWebhook,
    ) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::plugin_webhooks::put(
            conn, webhook
        ))
    }

    async fn delete_plugin_webhook(
        &self,
        user: UserId,
        plugin_id: &str,
        route_key: &str,
    ) -> StorageResult<Option<noflex_storage::domain::PluginWebhook>> {
        transact!(
            self,
            Lane::Concurrent,
            |conn| repo::plugin_webhooks::delete(conn, user, plugin_id, route_key)
        )
    }

    async fn plugin_settings(
        &self,
        plugin_id: &str,
    ) -> StorageResult<std::collections::BTreeMap<String, String>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_settings::list(&conn, plugin_id).await
    }

    async fn plugin_secret_setting_keys(&self, plugin_id: &str) -> StorageResult<Vec<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_settings::secret_keys(&conn, plugin_id).await
    }

    async fn plugin_secret_setting(
        &self,
        plugin_id: &str,
        key: &str,
    ) -> StorageResult<Option<String>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_settings::secret(&conn, plugin_id, key).await
    }

    async fn update_plugin_settings(
        &self,
        plugin_id: &str,
        writes: &[PluginSettingWrite],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::plugin_settings::update(conn, plugin_id, writes)
        })
    }

    async fn plugin_kv_get(
        &self,
        plugin: &str,
        scope: PluginKvScope,
        key: &str,
    ) -> StorageResult<Option<PluginKvEntry>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_kv::get(&conn, plugin, scope, key).await
    }

    async fn plugin_kv_list(
        &self,
        plugin: &str,
        scope: PluginKvScope,
        prefix: &str,
        after: Option<&str>,
        limit: u32,
    ) -> StorageResult<Vec<PluginKvEntry>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_kv::list(&conn, plugin, scope, prefix, after, limit).await
    }

    async fn plugin_kv_apply(
        &self,
        plugin: &str,
        scope: PluginKvScope,
        ops: &[PluginKvOp],
    ) -> StorageResult<PluginKvApply> {
        transact!(
            self,
            Lane::Serial,
            |conn| repo::plugin_kv::apply(conn, plugin, scope, ops),
            commit PluginKvApply::Applied
        )
    }

    async fn plugin_kv_usage(&self, plugin: &str) -> StorageResult<PluginKvUsage> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_kv::usage(&conn, plugin).await
    }

    async fn clear_plugin_kv(&self, plugin: &str) -> StorageResult<PluginKvUsage> {
        transact!(self, Lane::Serial, |conn| repo::plugin_kv::clear(
            conn, plugin
        ))
    }

    async fn analysis_job(
        &self,
        id: noflex_storage::plugin_analysis::AnalysisJobId,
    ) -> StorageResult<Option<noflex_storage::plugin_analysis::AnalysisJob>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_analysis::get(&conn, id).await
    }

    async fn next_analysis_job(
        &self,
    ) -> StorageResult<Option<noflex_storage::plugin_analysis::AnalysisJob>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_analysis::next(&conn).await
    }

    async fn prune_analysis_jobs(&self, now: OffsetDateTime) -> StorageResult<u64> {
        transact!(self, Lane::Serial, |conn| {
            repo::plugin_analysis::prune(conn, now)
        })
    }

    async fn put_analysis_job(
        &self,
        job: &noflex_storage::plugin_analysis::AnalysisJob,
        expected: Option<noflex_storage::plugin_analysis::AnalysisRevision>,
    ) -> StorageResult<Option<noflex_storage::plugin_analysis::AnalysisRevision>> {
        transact!(self, Lane::Serial, |conn| {
            repo::plugin_analysis::put(conn, job, expected, true)
        })
    }

    async fn reschedule_analysis_job(
        &self,
        job: &noflex_storage::plugin_analysis::AnalysisJob,
        expected: noflex_storage::plugin_analysis::AnalysisRevision,
    ) -> StorageResult<Option<noflex_storage::plugin_analysis::AnalysisRevision>> {
        transact!(self, Lane::Serial, |conn| {
            repo::plugin_analysis::put(conn, job, Some(expected), false)
        })
    }

    async fn music_files_missing_loudness(
        &self,
        libraries: &[LibraryId],
        provider: &str,
        model: &str,
        unmeasurable_since: OffsetDateTime,
        after: Option<MediaFileId>,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::loudness::LoudnessCandidate>> {
        let (_schema, conn) = self.reader().await?;
        repo::loudness::missing(
            &conn,
            libraries,
            (provider, model),
            unmeasurable_since,
            after,
            limit,
        )
        .await
    }

    async fn keep_media_loudness(
        &self,
        loudness: &noflex_storage::loudness::MediaLoudness,
        job: Option<noflex_storage::plugin_analysis::AnalysisJobId>,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| repo::loudness::keep(
            conn, loudness, job
        ))
    }

    async fn media_loudness(
        &self,
        file: MediaFileId,
    ) -> StorageResult<Option<noflex_storage::loudness::MediaLoudness>> {
        let (_schema, conn) = self.reader().await?;
        repo::loudness::get(&conn, file).await
    }

    async fn album_loudness(
        &self,
        file: MediaFileId,
    ) -> StorageResult<Option<noflex_storage::loudness::AlbumLoudness>> {
        let (_schema, conn) = self.reader().await?;
        repo::loudness::album(&conn, file).await
    }

    async fn music_files_missing_waveform(
        &self,
        unreadable_since: OffsetDateTime,
        after: Option<WorkId>,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::waveform::WaveformCandidate>> {
        let (_schema, conn) = self.reader().await?;
        repo::waveforms::missing(&conn, unreadable_since, after, limit).await
    }

    async fn keep_media_waveform(
        &self,
        waveform: &noflex_storage::waveform::MediaWaveform,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Serial, |conn| repo::waveforms::keep(
            conn, waveform
        ))
    }

    async fn media_waveform(
        &self,
        file: MediaFileId,
    ) -> StorageResult<Option<noflex_storage::waveform::MediaWaveform>> {
        let (_schema, conn) = self.reader().await?;
        repo::waveforms::get(&conn, file).await
    }

    async fn music_tracks_missing_sonic(
        &self,
        model: &str,
        failed_before: OffsetDateTime,
        after: Option<WorkId>,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::music_sonic::SonicCandidate>> {
        let (_schema, conn) = self.reader().await?;
        repo::music_sonic::missing(&conn, model, failed_before, after, limit).await
    }

    async fn music_sonic_to_retag(
        &self,
        model: &str,
        tagged_with: &str,
        after: Option<WorkId>,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::music_sonic::SonicRetag>> {
        let (_schema, conn) = self.reader().await?;
        repo::music_sonic::to_retag(&conn, model, tagged_with, after, limit).await
    }

    async fn retag_music_sonic(
        &self,
        track: WorkId,
        tags: &[noflex_storage::music_sonic::SonicTag],
        tagged_with: &str,
    ) -> StorageResult<()> {
        // Serial, as recording is: it may make a tag another write makes too.
        transact!(self, Lane::Serial, |conn| {
            repo::music_sonic::retag(conn, track, tags, tagged_with)
        })
    }

    async fn library_contents(
        &self,
        libraries: &[LibraryId],
    ) -> StorageResult<Vec<noflex_storage::music::LibraryContents>> {
        let (_schema, conn) = self.reader().await?;
        repo::music::library_contents(&conn, libraries).await
    }

    async fn music_analysis_counts(
        &self,
    ) -> StorageResult<noflex_storage::music::MusicAnalysisCounts> {
        let (_schema, conn) = self.reader().await?;
        repo::music::analysis_counts(&conn).await
    }

    async fn record_music_sonic(
        &self,
        record: &noflex_storage::music_sonic::SonicRecord,
    ) -> StorageResult<bool> {
        let changed = transact!(self, Lane::Serial, |conn| repo::music_sonic::record(
            conn, record
        ))?;
        let Some(changed) = changed else {
            return Ok(false);
        };
        self.sonic_vectors
            .recorded(&record.model, std::slice::from_ref(&changed))
            .await;
        Ok(true)
    }

    async fn roll_up_music_sonic(&self, model: &str, tracks: &[WorkId]) -> StorageResult<()> {
        if tracks.is_empty() {
            return Ok(());
        }
        let changed = transact!(self, Lane::Serial, |conn| repo::music_sonic::roll_up(
            conn, model, tracks
        ))?;
        self.sonic_vectors.recorded(model, &changed).await;
        Ok(())
    }

    async fn prune_music_sonic(&self) -> StorageResult<u64> {
        transact!(self, Lane::Serial, |conn| repo::music_sonic::prune(conn))
    }

    async fn sonically_similar(
        &self,
        work: WorkId,
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        let Some((library, kind, namespace, vector)) =
            repo::music_sonic::vector_of(&conn, work).await?
        else {
            return Ok(Vec::new());
        };
        // Room for a track's other copies, which are left out once scored.
        let slack = if kind == "track" { 8 } else { 0 };
        let scored = self
            .sonic_vectors
            .nearest(
                &conn,
                (library, kind, &namespace),
                &vector,
                user,
                (limit + slack, Some(work)),
            )
            .await?;
        let mut ids: Vec<WorkId> = scored.into_iter().map(|(work, _)| work).collect();
        if kind == "track" {
            let mut asked = ids.clone();
            asked.push(work);
            let recordings = repo::music_sonic::recordings(&conn, &asked).await?;
            if let Some((isrc, title)) = recordings.get(&work) {
                ids.retain(|other| {
                    recordings
                        .get(other)
                        .is_none_or(|(other_isrc, other_title)| {
                            other_title != title && (isrc.is_none() || other_isrc != isrc)
                        })
                });
            }
        }
        ids.truncate(limit as usize);
        repo::music_sonic::works_in_order(&conn, &ids).await
    }

    async fn sonic_vector(
        &self,
        work: WorkId,
    ) -> StorageResult<Option<(LibraryId, String, Vec<f32>)>> {
        let (_schema, conn) = self.reader().await?;
        Ok(repo::music_sonic::vector_of(&conn, work)
            .await?
            .map(|(library, _, namespace, vector)| (library, namespace, vector)))
    }
    async fn sonic_search(
        &self,
        libraries: &[LibraryId],
        namespace: &str,
        vector: &[f32],
        user: UserId,
        limit: u32,
    ) -> StorageResult<Vec<(Work, f32)>> {
        let (_schema, conn) = self.reader().await?;
        let mut scored = Vec::new();
        for library in libraries {
            scored.extend(
                self.sonic_vectors
                    .nearest(
                        &conn,
                        (*library, "track", namespace),
                        vector,
                        user,
                        (limit, None),
                    )
                    .await?,
            );
        }
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        scored.truncate(limit as usize);
        let ids: Vec<WorkId> = scored.iter().map(|(work, _)| *work).collect();
        let works = repo::music_sonic::works_in_order(&conn, &ids).await?;
        Ok(works
            .into_iter()
            .zip(scored)
            .map(|(work, (_, score))| (work, score))
            .collect())
    }

    async fn plugin_task_state(
        &self,
        plugin_id: &str,
        task: &str,
    ) -> StorageResult<Option<PluginTaskState>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_tasks::get_state(&conn, plugin_id, task).await
    }
    async fn set_plugin_task_state(&self, state: &PluginTaskState) -> StorageResult<()> {
        transact!(
            self,
            Lane::Concurrent,
            |conn| repo::plugin_tasks::set_state(conn, state)
        )
    }
    async fn delete_plugin_task_states(&self, plugin_id: &str) -> StorageResult<u64> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::plugin_tasks::delete_states(conn, plugin_id)
        })
    }
    async fn enqueue_plugin_task(
        &self,
        plugin_id: &str,
        task: &str,
        payload: Option<&str>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::plugin_tasks::enqueue(
            conn, plugin_id, task, payload
        ))
    }
    async fn dequeue_plugin_task(
        &self,
        plugin_id: &str,
        task: &str,
    ) -> StorageResult<Option<PluginTaskPayload>> {
        transact!(self, Lane::Concurrent, |conn| repo::plugin_tasks::dequeue(
            conn, plugin_id, task
        ))
    }
    async fn list_plugin_task_states(
        &self,
        plugin_id: &str,
    ) -> StorageResult<Vec<PluginTaskState>> {
        let (_schema, conn) = self.reader().await?;
        repo::plugin_tasks::list_states(&conn, plugin_id).await
    }
    async fn clear_plugin_task_queue(&self, plugin_id: &str) -> StorageResult<u64> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::plugin_tasks::clear_queue(conn, plugin_id)
        })
    }

    async fn set_user_plugin_secret(
        &self,
        user: UserId,
        plugin_id: &str,
        key: &str,
        value: &str,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::user_plugin_secrets::set(conn, user, plugin_id, key, value)
        })
    }
    async fn user_plugin_secret(
        &self,
        user: UserId,
        plugin_id: &str,
        key: &str,
    ) -> StorageResult<Option<UserPluginSecret>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_plugin_secrets::get(&conn, user, plugin_id, key).await
    }
    async fn list_user_plugin_secrets(
        &self,
        user: UserId,
        plugin_id: &str,
    ) -> StorageResult<Vec<UserPluginSecret>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_plugin_secrets::list(&conn, user, plugin_id).await
    }
    async fn delete_user_plugin_secrets(
        &self,
        user: UserId,
        plugin_id: &str,
    ) -> StorageResult<u64> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::user_plugin_secrets::delete(conn, user, plugin_id)
        })
    }

    async fn append_activity(
        &self,
        kind: ActivityKind,
        actor: Option<&str>,
        subject: Option<&str>,
        detail: Option<&str>,
        occurred_at: time::OffsetDateTime,
    ) -> StorageResult<i64> {
        transact!(self, Lane::Concurrent, |conn| repo::activity::append(
            conn,
            kind.as_str(),
            actor,
            subject,
            detail,
            occurred_at
        ))
    }

    async fn list_activity(
        &self,
        kinds: &[ActivityKind],
        since: Option<time::OffsetDateTime>,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<noflex_storage::domain::ActivityEntry>> {
        let (_schema, conn) = self.reader().await?;
        let kind_strs: Vec<&str> = kinds.iter().map(|k| k.as_str()).collect();
        repo::activity::list(&conn, &kind_strs, since, limit, cursor).await
    }

    async fn upsert_play_session(
        &self,
        session: &noflex_storage::domain::PlaySession,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::play_sessions::upsert(
            conn, session
        ))
    }

    async fn open_play_session(
        &self,
        user: UserId,
        work: WorkId,
        seen_since: OffsetDateTime,
    ) -> StorageResult<Option<noflex_storage::domain::PlaySession>> {
        let (_schema, conn) = self.reader().await?;
        repo::play_sessions::open(&conn, user, work, seen_since).await
    }

    async fn get_play_session(
        &self,
        id: noflex_core::PlaySessionId,
    ) -> StorageResult<Option<noflex_storage::domain::PlaySession>> {
        let (_schema, conn) = self.reader().await?;
        repo::play_sessions::get(&conn, id).await
    }

    async fn list_play_sessions(
        &self,
        query: &noflex_storage::query::PlaySessionQuery,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<noflex_storage::domain::PlaySession>> {
        let (_schema, conn) = self.reader().await?;
        repo::play_sessions::page(&conn, query, limit, cursor).await
    }

    async fn play_sessions_matching(
        &self,
        query: &noflex_storage::query::PlaySessionQuery,
    ) -> StorageResult<Vec<noflex_storage::domain::PlaySession>> {
        let (_schema, conn) = self.reader().await?;
        repo::play_sessions::list(&conn, query, None, None).await
    }

    async fn recently_added(
        &self,
        user: UserId,
        category: Option<noflex_storage::domain::ContentCategory>,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::domain::Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::recently_added::list(&conn, user, category, limit).await
    }

    async fn recently_played_for_user(
        &self,
        user: UserId,
        limit: u32,
        kinds: &[noflex_core::WorkKind],
    ) -> StorageResult<Vec<noflex_storage::domain::Work>> {
        let cap = limit.max(1) as i64;
        let user_blob = crate::convert::uuid_to_blob(user.into_uuid());
        // Kinds are a closed enum's own names, so they're safe inline.
        let kind_filter = if kinds.is_empty() {
            "w.kind NOT IN ('track', 'album', 'artist')".to_string()
        } else {
            let list: Vec<String> = kinds
                .iter()
                .map(|k| format!("'{}'", crate::convert::work_kind_to_text(*k)))
                .collect();
            format!("w.kind IN ({})", list.join(", "))
        };
        let (_schema, conn) = self.reader().await?;
        let mut rows = conn
            .query(
                &format!(
                    "SELECT w.id, w.kind, w.parent_id, w.library_id, w.title, w.sort_title, \
                        w.year, w.release_date, w.overview, w.external_ids_json, \
                        w.index_number, w.index_end, w.parent_index, w.metadata_status, \
                        w.added_at, w.updated_at, w.tagline, w.original_title, \
                        w.community_rating, w.locked_fields_json, w.metadata_provider, w.scan_key \
                 FROM user_data ud \
                 JOIN works w ON w.id = ud.target_id \
                 WHERE ud.user_id = ?1 AND ud.target_kind = 'work' AND ud.last_played IS NOT NULL \
                     AND {kind_filter} \
                 ORDER BY ud.last_played DESC \
                 LIMIT ?2"
                ),
                [Value::Blob(user_blob), Value::Integer(cap)],
            )
            .await
            .map_err(map_turso)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(map_turso)? {
            out.push(repo::works::row_to_work(&row)?);
        }
        Ok(out)
    }

    async fn list_play_history(
        &self,
        user: UserId,
        cursor: Option<PageCursor>,
        limit: u32,
    ) -> StorageResult<noflex_storage::domain::HistoryPage> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::play_history(&conn, user, cursor, limit).await
    }

    async fn list_media_files_for_library(
        &self,
        library: LibraryId,
    ) -> StorageResult<Vec<MediaFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::media_files::for_library(&conn, library).await
    }

    async fn media_path_span(&self, work: WorkId) -> StorageResult<Option<(String, String)>> {
        let (_schema, conn) = self.reader().await?;
        repo::media_files::path_span(&conn, work).await
    }

    async fn upsert_provider_attribution(
        &self,
        attribution: &noflex_storage::domain::ProviderAttribution,
        logo: Option<&[u8]>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::provider_attributions::upsert(conn, attribution, logo)
        })
    }

    async fn delete_provider_attribution(&self, provider: &str) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::provider_attributions::delete(conn, provider)
        })
    }

    async fn list_provider_attributions(
        &self,
    ) -> StorageResult<Vec<noflex_storage::domain::ProviderAttribution>> {
        let (_schema, conn) = self.reader().await?;
        repo::provider_attributions::list(&conn).await
    }

    async fn provider_attribution_logo(
        &self,
        provider: &str,
    ) -> StorageResult<Option<noflex_storage::domain::AttributionLogo>> {
        let (_schema, conn) = self.reader().await?;
        repo::provider_attributions::logo(&conn, provider).await
    }

    // ---- Ratings -------------------------------------------------------
    async fn replace_work_ratings(
        &self,
        work: WorkId,
        provider: &str,
        ratings: &[noflex_core::providers::Rating],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::ratings::replace(
            conn, work, provider, ratings
        ))
    }

    async fn work_ratings(
        &self,
        work: WorkId,
    ) -> StorageResult<Vec<noflex_storage::domain::WorkRating>> {
        let (_schema, conn) = self.reader().await?;
        repo::ratings::list(&conn, work).await
    }

    // ---- Fills ---------------------------------------------------------
    async fn work_fills(
        &self,
        work: WorkId,
    ) -> StorageResult<Vec<noflex_storage::domain::WorkFill>> {
        let (_schema, conn) = self.reader().await?;
        repo::work_fills::list(&conn, work).await
    }

    async fn replace_work_fills(
        &self,
        work: WorkId,
        fills: &[noflex_storage::domain::WorkFill],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::work_fills::replace(
            conn, work, fills
        ))
    }

    async fn work_overview_source(
        &self,
        work: WorkId,
    ) -> StorageResult<Option<noflex_core::providers::TextSource>> {
        let (_schema, conn) = self.reader().await?;
        repo::work_fills::overview_source(&conn, work).await
    }

    async fn set_work_overview_source(
        &self,
        work: WorkId,
        source: Option<&noflex_core::providers::TextSource>,
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::work_fills::set_overview_source(conn, work, source)
        })
    }

    async fn queue_work_fill(&self, work: WorkId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::work_fills::queue(
            conn, work
        ))
    }

    async fn queued_work_fills(
        &self,
        limit: u32,
    ) -> StorageResult<Vec<noflex_storage::domain::QueuedFill>> {
        let (_schema, conn) = self.reader().await?;
        repo::work_fills::queued(&conn, limit).await
    }

    async fn finish_work_fill(
        &self,
        fill: noflex_storage::domain::QueuedFill,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::work_fills::finish(
            conn, fill
        ))
    }

    async fn set_rating_sources(&self, sources: &[String]) -> StorageResult<()> {
        // Rewrites every work's rating, so nothing else writes meanwhile.
        transact!(self, Lane::Serial, |conn| repo::ratings::set_sources(
            conn, sources
        ))
    }

    async fn identified_works_unrated_by(
        &self,
        provider: &str,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::ratings::identified_unrated_by(&conn, provider, limit, cursor.as_ref()).await
    }

    // ---- Images --------------------------------------------------------
    async fn upsert_image(&self, image: &Image) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::images::upsert(
            conn, image
        ))
    }
    async fn image(
        &self,
        target: ImageTarget,
        kind: ImageKind,
        order: &[ImageSource],
    ) -> StorageResult<Option<Image>> {
        let (_schema, conn) = self.reader().await?;
        repo::images::get(&conn, target, kind, order).await
    }
    async fn list_images(
        &self,
        target: ImageTarget,
        order: &[ImageSource],
    ) -> StorageResult<Vec<Image>> {
        let (_schema, conn) = self.reader().await?;
        repo::images::list(&conn, target, order).await
    }
    async fn work_images(&self, works: &[WorkId]) -> StorageResult<HashMap<WorkId, Vec<Image>>> {
        let (_schema, conn) = self.reader().await?;
        repo::images::for_works(&conn, works).await
    }
    async fn list_work_images_for_library(&self, library: LibraryId) -> StorageResult<Vec<Image>> {
        let (_schema, conn) = self.reader().await?;
        repo::images::list_for_library_works(&conn, library).await
    }
    async fn delete_image(
        &self,
        target: ImageTarget,
        kind: ImageKind,
        source: ImageSource,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::images::delete(
            conn, target, kind, source
        ))
    }
    async fn works_missing_image(
        &self,
        kind: WorkKind,
        image: ImageKind,
        sources: &[ImageSource],
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::images::works_missing(&conn, kind, image, sources, limit, cursor.as_ref()).await
    }
    async fn identified_works_missing_image_source(
        &self,
        source: ImageSource,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::images::identified_works_missing_source(&conn, source, limit, cursor.as_ref()).await
    }

    // ---- Search --------------------------------------------------------
    async fn search_lexical(
        &self,
        query: &str,
        filters: &SearchFilters,
        access_user_id: Option<UserId>,
        limit: u32,
    ) -> StorageResult<Vec<SearchHit>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::search_lexical(&conn, query, filters, access_user_id, limit).await
    }

    async fn upsert_embedding(
        &self,
        target: EmbeddingTarget,
        namespace: &str,
        model_id: &str,
        vector: &[f32],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::search::upsert_embedding(conn, target, namespace, model_id, vector)
        })
    }

    async fn search_vector(
        &self,
        namespace: &str,
        query_vector: &[f32],
        filters: &SearchFilters,
        access_user_id: Option<UserId>,
        limit: u32,
    ) -> StorageResult<Vec<VectorHit>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::search_vector(
            &conn,
            namespace,
            query_vector,
            filters,
            access_user_id,
            limit,
        )
        .await
    }

    async fn works_missing_embedding(
        &self,
        namespace: &str,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::search::works_missing_embedding(&conn, namespace, limit, cursor.as_ref()).await
    }

    async fn search_hybrid(&self, query: &HybridQuery) -> StorageResult<Vec<SearchHit>> {
        let (_schema, conn) = self.reader().await?;
        let lexical = if matches!(query.mode, SearchMode::Lexical | SearchMode::Hybrid) {
            repo::search::search_lexical(
                &conn,
                &query.text,
                &query.filters,
                query.access_user_id,
                query.limit * 2,
            )
            .await?
        } else {
            Vec::new()
        };
        let vector = if matches!(query.mode, SearchMode::Vector | SearchMode::Hybrid) {
            if let Some(vector) = &query.query_vector {
                repo::search::search_vector(
                    &conn,
                    &query.vector_namespace,
                    vector,
                    &query.filters,
                    query.access_user_id,
                    query.limit * 2,
                )
                .await?
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        Ok(noflex_storage::search::fuse_hybrid(
            lexical,
            vector,
            query.access_user_id.is_some(),
            query.limit,
        ))
    }

    // ---- Export jobs ---------------------------------------------------
    async fn create_export_job(&self, job: &ExportJob) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::export_jobs::create(
            conn, job
        ))
    }
    async fn get_export_job(&self, id: ExportJobId) -> StorageResult<Option<ExportJob>> {
        let (_schema, conn) = self.reader().await?;
        repo::export_jobs::get(&conn, id).await
    }
    async fn list_export_jobs(
        &self,
        user: UserId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<ExportJob>> {
        let (_schema, conn) = self.reader().await?;
        repo::export_jobs::list_for_user(&conn, user, limit, cursor).await
    }
    async fn claim_export_job(
        &self,
        worker_id: &str,
        lease_token: &str,
        now: OffsetDateTime,
        lease_expires_at: OffsetDateTime,
        max_attempts: u32,
    ) -> StorageResult<Option<ExportJobLease>> {
        transact!(self, Lane::Concurrent, |conn| repo::export_jobs::claim(
            conn,
            worker_id,
            lease_token,
            now,
            lease_expires_at,
            max_attempts,
        ))
    }
    async fn update_export_job_progress(
        &self,
        id: ExportJobId,
        lease_token: &str,
        progress: f32,
        lease_expires_at: OffsetDateTime,
    ) -> StorageResult<Option<ExportJobStatus>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::export_jobs::update_progress(conn, id, lease_token, progress, lease_expires_at)
        })
    }
    async fn complete_export_job(
        &self,
        id: ExportJobId,
        lease_token: &str,
        output_path: &str,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::export_jobs::complete(
            conn,
            id,
            lease_token,
            output_path
        ))
    }
    async fn fail_export_job(
        &self,
        id: ExportJobId,
        lease_token: &str,
        error: &str,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| repo::export_jobs::fail(
            conn,
            id,
            lease_token,
            error
        ))
    }
    async fn cancel_claimed_export_job(
        &self,
        id: ExportJobId,
        lease_token: &str,
    ) -> StorageResult<bool> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::export_jobs::cancel_claimed(conn, id, lease_token)
        })
    }
    async fn request_export_job_cancellation(
        &self,
        id: ExportJobId,
        owner: UserId,
    ) -> StorageResult<Option<ExportJobCancellation>> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::export_jobs::request_cancellation(conn, id, owner)
        })
    }
    async fn delete_export_job(&self, id: ExportJobId) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::export_jobs::delete(
            conn, id
        ))
    }
    async fn finished_export_job(
        &self,
        edition: noflex_core::EditionId,
        format: noflex_storage::domain::ExportFormat,
    ) -> StorageResult<Option<ExportJob>> {
        let (_schema, conn) = self.reader().await?;
        repo::export_jobs::finished(&conn, edition, format).await
    }
    async fn user_export_job(
        &self,
        user: UserId,
        edition: noflex_core::EditionId,
        format: noflex_storage::domain::ExportFormat,
    ) -> StorageResult<Option<ExportJob>> {
        let (_schema, conn) = self.reader().await?;
        repo::export_jobs::for_user(&conn, user, edition, format).await
    }
    async fn export_output_in_use(&self, output_path: &str) -> StorageResult<bool> {
        let (_schema, conn) = self.reader().await?;
        repo::export_jobs::output_in_use(&conn, output_path).await
    }

    // ---- Collections ---------------------------------------------------
    async fn create_collection(&self, collection: &Collection) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::collections::create(
            conn, collection
        ))
    }
    async fn update_collection(&self, collection: &Collection) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::collections::update(
            conn, collection
        ))
    }
    async fn delete_collection(&self, id: CollectionId) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::collections::delete(
            conn, id
        ))
    }
    async fn get_collection(&self, id: CollectionId) -> StorageResult<Option<Collection>> {
        let (_schema, conn) = self.reader().await?;
        repo::collections::get(&conn, id).await
    }
    async fn list_collections(
        &self,
        library_id: LibraryId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Collection>> {
        let (_schema, conn) = self.reader().await?;
        repo::collections::list_for_library(&conn, library_id, limit, cursor).await
    }
    async fn set_collection_items(&self, id: CollectionId, items: &[WorkId]) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::collections::set_items(
            conn, id, items
        ))
    }
    async fn collection_items(
        &self,
        id: CollectionId,
        principal: noflex_storage::RequestUser,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::collections::items(&conn, id, principal, limit, cursor).await
    }

    // ---- Plugin-owned library data --------------------------------------
    async fn set_source_tags(
        &self,
        work: WorkId,
        namespace: &str,
        source: &str,
        tags: &[SourceTag],
    ) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| {
            repo::tags::set_source_tags(conn, work, namespace, source, tags)
        })
    }
    async fn sync_plugin_collection(
        &self,
        sync: &PluginCollectionSync,
    ) -> StorageResult<Vec<Collection>> {
        let now = time::OffsetDateTime::now_utc();
        // Deletes the key's collections a list stopped reaching.
        transact!(self, Lane::Serial, |conn| {
            repo::collections::sync_plugin(conn, sync, now)
        })
    }
    async fn detach_collection(&self, id: CollectionId) -> StorageResult<Collection> {
        let now = time::OffsetDateTime::now_utc();
        // Serial so a sync running alongside can't recreate what this detaches.
        transact!(self, Lane::Serial, |conn| repo::collections::detach(
            conn, id, now
        ))
    }
    async fn remove_plugin_data(&self, plugin_id: &str) -> StorageResult<PluginDataRemoval> {
        let source = format!("plugin:{plugin_id}");
        transact!(self, Lane::Serial, |conn| async {
            Ok(PluginDataRemoval {
                tag_assignments: repo::tags::remove_source(conn, &source).await?,
                collections: repo::collections::remove_plugin(conn, plugin_id).await?,
            })
        })
    }
    async fn import_user_state(
        &self,
        user: UserId,
        source: &str,
        items: &[UserStateImport],
    ) -> StorageResult<Vec<WorkId>> {
        transact!(self, Lane::Concurrent, |conn| repo::user_data::import(
            conn, user, source, items
        ))
    }
    async fn user_state_history(
        &self,
        user: UserId,
        since: Option<time::OffsetDateTime>,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<Page<UserStateEntry>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::state_history(&conn, user, since, limit, cursor.as_ref()).await
    }
    async fn episodes_numbered(
        &self,
        series: WorkId,
        season: u32,
        episode: u32,
    ) -> StorageResult<Vec<Work>> {
        let (_schema, conn) = self.reader().await?;
        repo::works::episodes_numbered(&conn, series, season, episode).await
    }
    async fn plugin_linked_users(&self, plugin_id: &str) -> StorageResult<Vec<UserId>> {
        let (_schema, conn) = self.reader().await?;
        repo::user_data::linked_users(&conn, plugin_id).await
    }

    // ---- Playlists ------------------------------------------------------
    async fn create_playlist(&self, playlist: &Playlist) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::playlists::create(
            conn, playlist
        ))
    }
    async fn update_playlist(&self, playlist: &Playlist) -> StorageResult<()> {
        transact!(self, Lane::Concurrent, |conn| repo::playlists::update(
            conn, playlist
        ))
    }
    async fn delete_playlist(&self, id: PlaylistId) -> StorageResult<()> {
        transact!(self, Lane::Serial, |conn| repo::playlists::delete(conn, id))
    }
    async fn get_playlist(&self, id: PlaylistId) -> StorageResult<Option<Playlist>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::get(&conn, id).await
    }
    async fn list_playlists(
        &self,
        owner: UserId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Playlist>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::list_for_owner(&conn, owner, limit, cursor).await
    }
    async fn set_playlist_items(
        &self,
        id: PlaylistId,
        items: &[PlayTarget],
        expected_version: Option<i64>,
        editor: Option<noflex_storage::RequestUser>,
    ) -> StorageResult<i64> {
        // Each write bumps the playlist's row, so two edits racing conflict
        // and the rerun sees the other's version.
        transact!(self, Lane::Concurrent, |conn| repo::playlists::set_items(
            conn,
            id,
            items,
            expected_version,
            editor
        ))
    }
    async fn playlist_items(
        &self,
        id: PlaylistId,
        principal: noflex_storage::RequestUser,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<PlayTarget>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::items(&conn, id, principal, limit, cursor).await
    }
    async fn track_files(
        &self,
        user: UserId,
        tracks: Option<&[WorkId]>,
    ) -> StorageResult<Vec<noflex_storage::playlists::TrackFile>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::track_files(&conn, user, tracks).await
    }
    async fn append_playlist_items(
        &self,
        id: PlaylistId,
        items: &[PlayTarget],
    ) -> StorageResult<()> {
        transact!(
            self,
            Lane::Concurrent,
            |conn| repo::playlists::append_items(conn, id, items)
        )
    }
    async fn playlist_access(
        &self,
        id: PlaylistId,
        user: UserId,
    ) -> StorageResult<Option<noflex_storage::domain::PlaylistAccess>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::access(&conn, id, user).await
    }
    async fn playlist_shares(
        &self,
        id: PlaylistId,
    ) -> StorageResult<Vec<noflex_storage::domain::PlaylistShare>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::shares(&conn, id).await
    }
    async fn share_playlist(
        &self,
        id: PlaylistId,
        user: UserId,
        can_edit: bool,
    ) -> StorageResult<()> {
        // It checks the playlist and the person exist.
        transact!(self, Lane::Serial, |conn| repo::playlists::share(
            conn, id, user, can_edit
        ))
    }
    async fn unshare_playlist(
        &self,
        id: PlaylistId,
        user: UserId,
    ) -> StorageResult<Option<noflex_storage::domain::PlaylistShare>> {
        transact!(self, Lane::Concurrent, |conn| repo::playlists::unshare(
            conn, id, user
        ))
    }
    async fn list_shared_playlists(
        &self,
        user: UserId,
        limit: u32,
        cursor: Option<PageCursor>,
    ) -> StorageResult<ItemPage<Playlist>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::list_shared(&conn, user, limit, cursor).await
    }
    async fn playlist_share_contacts(&self, user: UserId) -> StorageResult<Vec<UserId>> {
        let (_schema, conn) = self.reader().await?;
        repo::playlists::share_contacts(&conn, user).await
    }
}

#[cfg(test)]
mod concurrency_tests {
    use std::{sync::Arc, time::Duration};

    use noflex_core::{InviteId, LibraryId, UserId, UserRole};
    use noflex_storage::{
        Storage,
        domain::{Invite, User},
    };
    use time::OffsetDateTime;
    use tokio::time::timeout;
    use turso::Value;

    use super::{TursoOptions, TursoStore, transaction::Lane};

    async fn store() -> TursoStore {
        TursoStore::open_with_options(
            ":memory:",
            TursoOptions {
                reader_connections: 2,
                writer_connections: 4,
                busy_timeout: Duration::from_secs(5),
                encryption_key: None,
            },
        )
        .await
        .unwrap()
    }

    async fn scalar(conn: &turso::Connection, sql: &str) -> i64 {
        let mut rows = conn.query(sql, ()).await.unwrap();
        let row = rows.next().await.unwrap().unwrap();
        match row.get_value(0).unwrap() {
            Value::Integer(value) => value,
            value => panic!("expected integer, got {value:?}"),
        }
    }

    async fn execute(store: &TursoStore, sql: &str) {
        let conn = store.writers.acquire().await.unwrap();
        conn.execute(sql, ()).await.unwrap();
    }

    #[tokio::test]
    async fn readers_are_distinct_connections_and_share_memory_database() {
        let store = store().await;
        execute(&store, "CREATE TABLE shared(value INTEGER)").await;
        execute(&store, "INSERT INTO shared VALUES (7)").await;
        let (_schema, first) = store.reader().await.unwrap();
        first
            .execute("CREATE TEMP TABLE connection_marker(value INTEGER)", ())
            .await
            .unwrap();

        let (_schema, second) = store.reader().await.unwrap();
        assert_eq!(
            scalar(
                &second,
                "SELECT count(*) FROM sqlite_temp_master WHERE name = 'connection_marker'"
            )
            .await,
            0
        );
        assert_eq!(scalar(&second, "SELECT value FROM shared").await, 7);
    }

    #[tokio::test]
    async fn readers_never_observe_an_uncommitted_write() {
        let store = store().await;
        execute(&store, "CREATE TABLE values_under_test(value INTEGER)").await;
        execute(&store, "INSERT INTO values_under_test VALUES (0)").await;

        let tx = super::transaction::begin(&store.writers, &store.gates, Lane::Concurrent)
            .await
            .unwrap();
        tx.connection()
            .execute("UPDATE values_under_test SET value = 1", ())
            .await
            .unwrap();
        let (_schema, reader) = store.reader().await.unwrap();
        assert_eq!(
            scalar(&reader, "SELECT value FROM values_under_test").await,
            0
        );
        drop(reader);
        tx.finish(Ok(())).await.unwrap();

        let (_schema, reader) = store.reader().await.unwrap();
        assert_eq!(
            scalar(&reader, "SELECT value FROM values_under_test").await,
            1
        );
    }

    #[tokio::test]
    async fn concurrent_transactions_are_open_and_commit_together() {
        let store = store().await;
        execute(&store, "CREATE TABLE lanes(id INTEGER PRIMARY KEY)").await;
        let begin = || super::transaction::begin(&store.writers, &store.gates, Lane::Concurrent);
        let first = timeout(Duration::from_secs(1), begin())
            .await
            .unwrap()
            .unwrap();
        let second = timeout(Duration::from_secs(1), begin())
            .await
            .expect("a second concurrent writer waited on the first")
            .unwrap();
        for (tx, id) in [(&first, 1), (&second, 2)] {
            tx.connection()
                .execute("INSERT INTO lanes VALUES (?1)", [id])
                .await
                .unwrap();
        }
        first.finish(Ok(())).await.unwrap();
        second.finish(Ok(())).await.unwrap();
        let (_schema, reader) = store.reader().await.unwrap();
        assert_eq!(scalar(&reader, "SELECT count(*) FROM lanes").await, 2);
    }

    /// Every use counted means no conflicting increment was lost: each one
    /// that lost a conflict ran again on the winner's count.
    #[tokio::test]
    async fn conflicting_writes_are_retried_until_every_one_lands() {
        let store = Arc::new(store().await);
        store.migrate().await.unwrap();
        let now = OffsetDateTime::now_utc();
        let admin = User {
            id: UserId::new(),
            username: "admin".to_string(),
            display_name: None,
            password_hash: "argon2id$placeholder".to_string(),
            is_admin: true,
            role: UserRole::Admin,
            created_at: now,
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        };
        store.upsert_user(&admin).await.unwrap();
        let invite = Invite {
            id: InviteId::new(),
            created_by: admin.id,
            library_ids: vec![LibraryId::new()],
            max_uses: 100,
            uses: 0,
            expires_at: now + time::Duration::days(1),
            revoked_at: None,
            created_at: now,
        };
        store.create_invite(&invite, "contended").await.unwrap();

        let spends = (0..32).map(|_| {
            let store = store.clone();
            tokio::spawn(async move { store.consume_invite("contended", now).await })
        });
        for spend in spends {
            spend.await.unwrap().unwrap().expect("invite has uses left");
        }
        let invites = store.list_invites().await.unwrap();
        assert_eq!(invites[0].uses, 32);
    }

    #[tokio::test]
    async fn dropped_transaction_rolls_back_before_releasing_writer() {
        let store = store().await;
        let transaction = store.begin().await.unwrap();
        drop(transaction);

        let recovered = timeout(Duration::from_secs(1), store.begin())
            .await
            .expect("writer lease was not recovered")
            .unwrap();
        recovered.rollback().await.unwrap();
    }

    /// An abandoned exclusive transaction would leave every later one busy.
    #[tokio::test]
    async fn connection_left_mid_transaction_is_rolled_back_before_reuse() {
        let store = store().await;
        execute(&store, "CREATE TABLE leaked(value INTEGER)").await;
        {
            let conn = store.writers.acquire().await.unwrap();
            conn.execute("BEGIN IMMEDIATE", ()).await.unwrap();
            conn.execute("INSERT INTO leaked VALUES (1)", ())
                .await
                .unwrap();
        }
        let transaction = timeout(
            Duration::from_secs(1),
            super::transaction::begin(&store.writers, &store.gates, Lane::Serial),
        )
        .await
        .expect("transaction after recovery")
        .unwrap();
        assert_eq!(
            scalar(transaction.connection(), "SELECT count(*) FROM leaked").await,
            0
        );
        transaction.finish(Ok(())).await.unwrap();
    }

    #[tokio::test]
    async fn serial_transactions_exclude_every_other_writer() {
        let store = store().await;
        let first = store.begin().await.unwrap();
        assert!(
            timeout(Duration::from_millis(25), store.begin())
                .await
                .is_err()
        );
        assert!(
            timeout(
                Duration::from_millis(25),
                super::transaction::begin(&store.writers, &store.gates, Lane::Concurrent)
            )
            .await
            .is_err()
        );
        first.rollback().await.unwrap();
        let second = timeout(Duration::from_secs(1), store.begin())
            .await
            .unwrap()
            .unwrap();
        second.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn cancelled_transaction_releases_the_writer() {
        let store = Arc::new(store().await);
        let (started, wait) = tokio::sync::oneshot::channel();
        let task = tokio::spawn({
            let store = store.clone();
            async move {
                let transaction = store.begin().await.unwrap();
                let _ = started.send(());
                std::future::pending::<()>().await;
                drop(transaction);
            }
        });
        wait.await.unwrap();
        task.abort();
        let _ = task.await;

        let transaction = timeout(Duration::from_secs(1), store.begin())
            .await
            .expect("cancelled transaction did not release writer")
            .unwrap();
        transaction.rollback().await.unwrap();
    }

    #[tokio::test]
    async fn concurrent_dequeues_are_unique_and_migrations_are_idempotent() {
        let store = Arc::new(store().await);
        store.migrate().await.unwrap();
        store.migrate().await.unwrap();
        store
            .enqueue_plugin_task("plugin", "task", Some("first"))
            .await
            .unwrap();
        store
            .enqueue_plugin_task("plugin", "task", Some("second"))
            .await
            .unwrap();

        let (first, second) = tokio::join!(
            store.dequeue_plugin_task("plugin", "task"),
            store.dequeue_plugin_task("plugin", "task")
        );
        let first = first.unwrap().unwrap();
        let second = second.unwrap().unwrap();
        assert_ne!(first.id, second.id);
        assert!(
            store
                .dequeue_plugin_task("plugin", "task")
                .await
                .unwrap()
                .is_none()
        );
    }
}
