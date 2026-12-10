// SPDX-License-Identifier: AGPL-3.0-only
//
// `noflex-storage` defines the backend-agnostic `Storage` trait, the
// storage-shape domain types it returns, and a conformance test suite that
// every backend must pass.
//
// **Zero SQL lives here.** SQL is the concern of backend crates
// (`noflex-storage-turso`, community-shipped
// `noflex-storage-{postgres,mysql,...}`).

pub mod access;
pub mod canonical;
pub mod connection;
pub mod domain;
pub mod error;
pub mod indexing;
pub mod loudness;
pub mod music;
pub mod music_sonic;
pub mod photo_edits;
pub mod photo_encryption;
pub mod photo_imports;
pub mod photo_intelligence;
pub mod photo_locked;
pub mod photo_saver;
pub mod photo_sharing;
pub mod photo_social;
pub mod photo_versions;
pub mod photos;
pub mod play_queue;
pub mod playlists;
pub mod plugin_analysis;
pub mod plugin_grants;
pub mod query;
pub mod reports;
pub mod requests;
pub mod search;
pub mod store;
pub mod sweet_fade;
pub mod test_suite;
pub mod waveform;
pub mod work_cards;

pub use access::{CallerSession, RequestUser};
pub use domain::{
    ActivityEntry, ActivityKind, ArtworkPreference, BackgroundPriority, BookGroup, Chapter,
    Collection, Edition, ExportFormat, ExportJob, ExportJobStatus, HistoryPage, HistoryRow, Image,
    ImageSource, ImageTarget, Library, LibraryConfig, LibraryKind, LibraryScanStatus, MediaFile,
    MediaUrlSigner, PLUGIN_KV_MAX_BYTES, PLUGIN_KV_MAX_RECORDS, Playlist, PluginKvApply,
    PluginKvEntry, PluginKvOp, PluginKvScope, PluginKvUsage, PluginTaskPayload, PluginTaskState,
    ScanEvent, ScanState, ScanSummary, Session, Tag, TagSummary, TrickplayAsset,
    TrickplayChapterCue, TrickplaySheet, User, UserData, Work,
};
pub use error::{StorageError, StorageResult};
pub use indexing::{IndexingProgress, IndexingStage};
pub use music::{
    AlbumType, ArtistCredit, CreditRole, Listened, MusicAlbum, MusicLoader, MusicTrack,
    ReplayGainTags, TrackArtist,
};
pub use photo_edits::{
    EditRender, PhotoAdjustments, PhotoCrop, PhotoEdit, PhotoEditRecipe, PhotoEditState,
    PhotoRendition, PhotoTrim, rendition_file,
};
pub use photo_encryption::{FileForm, PhotoConversion};
pub use photo_imports::{
    AttachedPhotoFolder, ImportedPhotoDetails, PhotoImport, PhotoImportArchive, PhotoImportSource,
    PhotoImportState,
};
pub use photo_locked::{PhotoAssetFiles, ResealedFile, SealedUnder};
pub use photo_saver::{
    Optimization, PhotoCommit, PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoImageFormat,
    PhotoKeptReason, PhotoVideoChoices, PhotoVideoEffort, PhotoVideoEncoders, PhotoVideoEncoding,
    PhotoVideoEncodingStatus, PhotoVideoOption, PhotoVideoPolicy, PhotoVideoSettings,
};
pub use photo_sharing::{
    AlbumAccess, AlbumActivity, AlbumActivityKind, AlbumMember, AlbumRole, LinkTokens,
    PartnerShare, PhotoAlbum, PhotoChange, PhotoPerson, PhotoScope, ShareLink, TakenEdit,
    TrashPurge,
};
pub use photo_social::{AlbumComment, AlbumLike, AlbumLikes, AlbumUnread, MAX_COMMENT_CHARS};
pub use photos::{
    DEFAULT_SAVER_MEGAPIXELS, Derivation, NewPhotoAsset, PhotoAsset, PhotoCopySize,
    PhotoDerivative, PhotoDerivativeKind, PhotoFidelity, PhotoLibrary, PhotoLocation, PhotoMedia,
    PhotoMonth, PhotoPolicy, PhotoServerSettings, PhotoUpload, PhotoUsage, UploadStart,
};
pub use plugin_grants::{EventAudience, PluginGrant};
pub use query::{
    BookGrouping, BookGroupsQuery, HybridQuery, ItemPage, ListTagsQuery, ListWorksQuery, MatchMode,
    Page, PageCursor, SearchFilters, SearchMode, SortOrder, TagQuery, WatchedFilter, WorkFacet,
    WorkFacetValue, WorkFacetValues, WorkFacetsQuery, WorkRule, WorkRules, WorkSection,
};
pub use search::{HealthReport, SearchHit, VectorHit};
pub use store::{Storage, Transaction};
