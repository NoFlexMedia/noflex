// SPDX-License-Identifier: AGPL-3.0-only
//
// Domain events: things that happened in the library that plugins may care
// about (a user finished an episode, a scan added works, ...). Producers
// (GraphQL mutations, the playback session service, the scanner) publish
// onto one in-process broadcast bus; the plugin host's dispatcher is the
// consumer, fanning out subscribed events. The bus is lossy by
// design — a slow or absent subscriber misses events rather than applying
// backpressure to user-facing mutations.

use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use uuid::Uuid;

use crate::{
    external_id::ExternalId,
    ids::{
        CollectionId, EditionId, LibraryId, MediaFileId, MediaRequestId, ProblemReportId, UserId,
        WorkId,
    },
    model::WorkKind,
};

/// The stable occurrence ID shared by delivery modes and retries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginEventId(pub Uuid);

impl Default for PluginEventId {
    fn default() -> Self {
        Self(Uuid::now_v7())
    }
}

/// The change that committed, not the operation that attempted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventChange {
    Added,
    Updated,
    Removed,
}

/// A non-Photos analysis output that was committed successfully.
#[derive(Debug, Clone, Copy)]
pub enum AnalysisFeature {
    Segments,
    Trickplay,
    Embedding,
    MediaAnalysis,
}

/// Native sweeps whose aggregate activity can be exposed to plugins.
#[derive(Debug, Clone, Copy)]
pub enum BackgroundEventTask {
    Metadata,
    EpisodeThumbnails,
    MovieArt,
    Trickplay,
    Segments,
    MediaAnalysis,
}

/// What happened to a viewer's request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestAction {
    Created,
    Joined,
    Approved,
    Rejected,
    /// An administrator changed what it asks for or where it goes.
    Edited,
    /// Its acquisition moved on: handed over, searching, downloading, ...
    StatusChanged,
    PartlyAvailable,
    Available,
    Failed,
    Cancelled,
    Retried,
}

/// A request as it is after a transition, for `request-changed`.
#[derive(Debug, Clone)]
pub struct RequestChange {
    pub request: MediaRequestId,
    pub action: RequestAction,
    /// `Movie` or `Series`.
    pub kind: WorkKind,
    pub title: String,
    pub year: Option<i32>,
    pub external_ids: Vec<ExternalId>,
    pub quality_4k: bool,
    pub seasons: Vec<u32>,
    /// The request's status as storage names it (`partially_available`).
    pub status: &'static str,
    /// Who acted; `None` for the server.
    pub actor: Option<UserId>,
    /// Who asked; `None` for a mirrored request without an account here.
    pub requester: Option<UserId>,
    /// The library work that fulfils it, once there is one.
    pub work: Option<WorkId>,
    pub note: Option<String>,
    pub detail: Option<String>,
}

/// What happened to a problem report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportAction {
    Created,
    /// Another viewer saw the same problem and joined the report.
    Joined,
    Commented,
    Resolved,
    Reopened,
}

/// A problem report as it is after a transition, for `report-changed`.
/// Names only NoFlex's own ids, never a provider's.
#[derive(Debug, Clone)]
pub struct ReportChange {
    pub report: ProblemReportId,
    pub action: ReportAction,
    /// The category as storage names it (`playback`, `metadata`).
    pub category: &'static str,
    /// What was reported: a film, a series, or an episode.
    pub work: WorkId,
    pub kind: WorkKind,
    pub library: LibraryId,
    pub edition: Option<EditionId>,
    pub media_file: Option<MediaFileId>,
    /// The work's title as a viewer reads it: an episode's with its series
    /// and number.
    pub title: String,
    /// Who acted; `None` for the server.
    pub actor: Option<UserId>,
    /// Who reported it; `None` once their account is gone.
    pub reporter: Option<UserId>,
}

/// Maximum bytes in a custom plugin publication.
pub const MAX_CUSTOM_BYTES: usize = 16 * 1024;

/// Guest-defined bytes, with an exact publisher namespace and schema version.
/// No guest-provided value here is a user, library or work principal.
#[derive(Debug, Clone)]
pub struct CustomEvent {
    pub topic: String,
    pub version: u32,
    pub payload: Arc<[u8]>,
    /// Audience fixed by the publisher's declaration at admission.
    pub subscribers: Arc<[String]>,
}

/// One domain occurrence. Carries resolved display strings (`title`,
/// `library_name`) so consumers never need a storage round-trip to render
/// or forward the event.
#[derive(Debug, Clone)]
pub enum DomainEvent {
    /// A scan created a work that did not exist before.
    WorkAdded {
        work: WorkId,
        library: LibraryId,
        title: String,
    },
    /// A user marked a work played (`markPlayed`).
    WorkPlayed {
        user: UserId,
        work: WorkId,
        title: String,
    },
    /// Playback stopped at a position (`reportProgress` with `Stopped`).
    /// Not emitted for Playing/Paused heartbeats — those are far too hot
    /// for a broadcast every consumer sees.
    ProgressAtStop {
        user: UserId,
        work: WorkId,
        title: String,
        position_ms: u64,
    },
    /// A user favorited or unfavorited a work.
    Favorite {
        user: UserId,
        work: WorkId,
        title: String,
        favorite: bool,
    },
    /// A playback session started (direct play or transcode).
    PlaybackStarted {
        user: UserId,
        work: WorkId,
        title: String,
        media_file: MediaFileId,
    },
    /// A playback session was explicitly stopped.
    PlaybackStopped {
        user: UserId,
        work: WorkId,
        title: String,
        media_file: MediaFileId,
    },
    /// A playing session's progress reports turned to paused. Once per
    /// transition, never per heartbeat.
    PlaybackPaused {
        user: UserId,
        work: WorkId,
        title: String,
        media_file: MediaFileId,
        position_ms: u64,
    },
    /// A paused session's progress reports turned back to playing.
    PlaybackResumed {
        user: UserId,
        work: WorkId,
        title: String,
        media_file: MediaFileId,
        position_ms: u64,
    },
    /// A server-managed library was created, updated or deleted.
    LibraryChanged {
        library: LibraryId,
        change: EventChange,
    },
    /// Startup completed and the live plugin registry is dispatching.
    ServerStarted,
    /// A native, non-Photos sweep finished its run.
    BackgroundCompleted {
        task: BackgroundEventTask,
        done: u32,
        failed: u32,
    },
    /// A regular media playback tried to start a transcode. No job or session IDs.
    TranscodeAttempted {
        user: UserId,
        library: LibraryId,
        work: WorkId,
        media_file: MediaFileId,
        kind: WorkKind,
        started: bool,
    },
    /// A plugin generation entered the live registry.
    PluginLoaded { plugin: String },
    /// A plugin left the live registry.
    PluginUnloaded { plugin: String },
    /// A user account was created, updated or deleted. No identity strings.
    UserChanged { user: UserId, change: EventChange },
    /// A user signed in successfully. No credentials or session identifiers.
    UserLoggedIn { user: UserId },
    /// The scanner committed a media-file change; the work may no longer exist.
    MediaFileChanged {
        id: PluginEventId,
        library: LibraryId,
        media_file: MediaFileId,
        work: Option<WorkId>,
        kind: Option<WorkKind>,
        change: EventChange,
    },
    /// Metadata changed on a non-Photos work.
    WorkMetadataChanged {
        library: LibraryId,
        work: WorkId,
        kind: WorkKind,
    },
    /// New analysis output became available.
    AnalysisCompleted {
        library: LibraryId,
        work: WorkId,
        kind: WorkKind,
        feature: AnalysisFeature,
    },
    /// A library scan began.
    ScanStarted {
        library: LibraryId,
        library_name: String,
    },
    /// A library scan finished. File counts and affected works can differ:
    /// removing one file does not necessarily prune its work.
    ScanCompleted {
        id: PluginEventId,
        library: LibraryId,
        library_name: String,
        added: u64,
        updated: u64,
        removed: u64,
        added_works: Vec<WorkId>,
        updated_works: Vec<WorkId>,
        removed_works: Vec<WorkId>,
    },
    /// A plugin replaced its tags in `namespace` on a work.
    PluginTagsSet {
        work: WorkId,
        namespace: String,
        plugin: String,
    },
    /// A plugin synced the collections it keeps under `key`, which are now
    /// `collections`.
    PluginCollectionSynced {
        plugin: String,
        key: String,
        collections: Vec<CollectionId>,
    },
    /// A plugin imported watch state for `user` that changed `works`. It
    /// happened elsewhere and earlier, so it doesn't become a playback
    /// event and isn't sent back to `plugin`.
    UserStateImported {
        user: UserId,
        plugin: String,
        works: Vec<WorkId>,
    },
    /// `user` listened to `track` to its end: one row of their listen log,
    /// with when it was heard and for how long, as a scrobbler would send
    /// it. Not yet a plugin topic, so only host consumers see it.
    TrackListened {
        user: UserId,
        track: WorkId,
        title: String,
        listened_at: time::OffsetDateTime,
        listened_ms: u64,
    },
    /// A viewer's request moved: made, decided, edited, or on its way
    /// through acquisition. Once per transition, never per progress report.
    RequestChanged(Box<RequestChange>),
    /// A viewer's problem report moved: made, joined, commented on,
    /// resolved or reopened.
    ReportChanged(Box<ReportChange>),
    /// An explicitly declared plugin publication with no inherited authority.
    Custom(CustomEvent),
}

impl DomainEvent {
    /// Stable machine name for logging and audit lines.
    pub fn kind_str(&self) -> &'static str {
        match self {
            DomainEvent::WorkAdded { .. } => "work-added",
            DomainEvent::WorkPlayed { .. } => "work-played",
            DomainEvent::ProgressAtStop { .. } => "progress-at-stop",
            DomainEvent::Favorite { .. } => "favorite",
            DomainEvent::PlaybackStarted { .. } => "playback-started",
            DomainEvent::PlaybackStopped { .. } => "playback-stopped",
            DomainEvent::PlaybackPaused { .. } => "playback-paused",
            DomainEvent::PlaybackResumed { .. } => "playback-resumed",
            DomainEvent::LibraryChanged { .. } => "library-changed",
            DomainEvent::ServerStarted => "server-started",
            DomainEvent::BackgroundCompleted { .. } => "background-completed",
            DomainEvent::TranscodeAttempted { .. } => "transcode-attempted",
            DomainEvent::PluginLoaded { .. } => "plugin-loaded",
            DomainEvent::PluginUnloaded { .. } => "plugin-unloaded",
            DomainEvent::UserChanged { .. } => "user-changed",
            DomainEvent::UserLoggedIn { .. } => "user-logged-in",
            DomainEvent::MediaFileChanged { .. } => "media-file-changed",
            DomainEvent::WorkMetadataChanged { .. } => "work-metadata-changed",
            DomainEvent::AnalysisCompleted { .. } => "analysis-completed",
            DomainEvent::ScanStarted { .. } => "scan-started",
            DomainEvent::ScanCompleted { .. } => "scan-completed",
            DomainEvent::PluginTagsSet { .. } => "plugin-tags-set",
            DomainEvent::PluginCollectionSynced { .. } => "plugin-collection-synced",
            DomainEvent::UserStateImported { .. } => "user-state-imported",
            DomainEvent::TrackListened { .. } => "track-listened",
            DomainEvent::RequestChanged(_) => "request-changed",
            DomainEvent::ReportChanged(_) => "report-changed",
            DomainEvent::Custom(_) => "custom",
        }
    }
}

/// In-process fan-out for [`DomainEvent`]s. Cheap to clone — every clone
/// publishes to the same channel. `emit` is infallible: with no
/// subscribers the event is simply dropped, and a lagging subscriber
/// misses events (`broadcast::error::RecvError::Lagged`) rather than
/// blocking producers.
#[derive(Clone)]
pub struct DomainEventBus {
    tx: broadcast::Sender<DomainEvent>,
    next_custom: Arc<Mutex<Instant>>,
}

impl DomainEventBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self {
            tx,
            next_custom: Arc::new(Mutex::new(Instant::now())),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DomainEvent> {
        self.tx.subscribe()
    }

    pub fn emit(&self, event: DomainEvent) {
        if let DomainEvent::Custom(event) = event {
            let _ = self.try_publish_custom(event);
        } else {
            self.send(event);
        }
    }

    /// Admit custom traffic without allowing a burst to evict native events.
    /// Callers validate the publisher, schema declaration and payload first.
    pub fn try_publish_custom(&self, event: CustomEvent) -> bool {
        if event.version == 0
            || event.payload.len() > MAX_CUSTOM_BYTES
            || event.subscribers.is_empty()
        {
            return false;
        }
        let Ok(mut next) = self.next_custom.lock() else {
            return false;
        };
        let now = Instant::now();
        if now < *next {
            return false;
        }
        *next = now + Duration::from_millis(100);
        self.send(DomainEvent::Custom(event));
        true
    }

    fn send(&self, event: DomainEvent) {
        tracing::debug!(target: "noflex::events", kind = event.kind_str(), "domain event");
        let _ = self.tx.send(event);
    }
}

impl Default for DomainEventBus {
    fn default() -> Self {
        Self::new(256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn emit_reaches_subscribers() {
        let bus = DomainEventBus::new(8);
        let mut a = bus.subscribe();
        let mut b = bus.subscribe();
        let work = WorkId::new();
        bus.emit(DomainEvent::WorkAdded {
            work,
            library: LibraryId::new(),
            title: "Alien".into(),
        });
        for rx in [&mut a, &mut b] {
            match rx.recv().await.expect("event delivered") {
                DomainEvent::WorkAdded { work: w, title, .. } => {
                    assert_eq!(w, work);
                    assert_eq!(title, "Alien");
                }
                other => panic!("unexpected event: {other:?}"),
            }
        }
    }

    #[test]
    fn emit_without_subscribers_is_not_an_error() {
        let bus = DomainEventBus::new(8);
        bus.emit(DomainEvent::ScanStarted {
            library: LibraryId::new(),
            library_name: "Movies".into(),
        });
    }
}
