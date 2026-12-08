// SPDX-License-Identifier: AGPL-3.0-only
//
// noflex-core defines the domain enums, IDs, errors, and the **plugin
// extension trait surface** — the seam that every metadata provider,
// auth backend, scrobbler, etc. plugs into. Trait signatures here are
// semver-stable (see CONTRIBUTING.md).

pub mod bundle;
pub mod error;
pub mod events;
pub mod external_id;
pub mod ids;
pub mod jpeg;
pub mod model;
pub mod providers;
pub mod system_dirs;
pub mod tensor;
pub mod text;
pub mod turns;

pub use error::{PluginError, PluginResult};
pub use events::{DomainEvent, DomainEventBus};
pub use external_id::{
    ExternalId, ExternalIdView, IdNamespace, IdScope, IdSubject, RatingFormat, RatingSourceInfo,
    Vocabulary,
};
pub use ids::{
    AlbumCommentId, AlbumId, ApiKeyId, ChannelId, CollectionId, DeviceCodeId, DeviceId,
    DownloadedSubtitleId, EditionId, EpgProgramId, ExportJobId, InviteId, LibraryId,
    LinkedServerId, LiveTvSourceId, MediaFileId, MediaRequestId, NotificationId,
    OptimizedVersionId, PhotoClusterId, PhotoDetectionId, PhotoFolderId, PhotoImportId,
    PlaySessionId, PlaylistId, ProblemReportId, RecordingId, RecordingScheduleId, SessionId,
    ShareLinkId, TagId, UserId, WatchRoomId, WorkId,
};
pub use model::{
    AudioCodec, AudioObjectType, ChannelLayout, ColorPrimaries, DolbyVisionProfile,
    EmbeddingTarget, HdrTransfer, ImageKind, MatrixCoefficients, MetadataStatus, PixelFormat,
    PlayTarget, PlayTargetKind, Segment, SegmentKind, SegmentSource, SubtitleCodec, TagTarget,
    TonemapCurve, UserRole, VideoCodec, VideoProfile, WorkField, WorkKind,
};
pub use text::slugify;
