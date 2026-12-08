// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant},
};

use noflex_core::{LibraryId, UserId, WorkId, WorkKind};
use noflex_storage::Storage;
use serde::{Deserialize, Serialize};
use tokio::sync::{OnceCell, broadcast};
use uuid::Uuid;
use wasmtime::component::ComponentType;

use crate::{
    HookKind, PluginId, PluginManifest,
    bindings::event_consumer::noflex::plugin::types as wit,
    scrobbler::{Occurrence, work_kind_to_wit},
};

/// Manifest topics that this host exposes. Domain events are private until
/// both the payload mapping and its delivery policy are defined.
pub(crate) const TOPICS: &[&str] = &[
    "work-added",
    "work-played",
    "favorite",
    "progress-at-stop",
    "playback-started",
    "playback-stopped",
    "playback-paused",
    "playback-resumed",
    "library-changed",
    "server-started",
    "background-completed",
    "transcode-attempted",
    "plugin-loaded",
    "plugin-unloaded",
    "user-changed",
    "user-logged-in",
    "media-file-changed",
    "work-metadata-changed",
    "analysis-completed",
    "scan-started",
    "scan-completed",
    "scrobble",
    "request-changed",
    "report-changed",
];

/// Built-in topics whose events are about one user, delivered only as an
/// administrator grants them per user. The linked-account `scrobble` topic
/// isn't one: a linked account is its own grant.
pub(crate) const USER_TOPICS: &[&str] = &[
    "work-played",
    "favorite",
    "progress-at-stop",
    "playback-started",
    "playback-stopped",
    "playback-paused",
    "playback-resumed",
    "transcode-attempted",
    "user-changed",
    "user-logged-in",
    "request-changed",
    "report-changed",
];

/// The `version` a built-in topic carries: none, as the plugin API version
/// already fixes its payload's shape. Only custom topics, whose bytes the
/// API can't see into, version their schema.
pub(crate) const BUILTIN_VERSION: u32 = 0;
pub(crate) use noflex_core::events::MAX_CUSTOM_BYTES;
pub(crate) const MAX_DECLARATIONS: usize = 64;

/// Aggregate envelope bytes allowed when delivering more than one occurrence.
pub(crate) const MAX_BATCH_BYTES: usize = 64 * 1024;

/// Charge the fixed canonical envelope plus strings and nested list contents.
/// Payloads without accounting and large individual events stay singletons.
pub(crate) fn batch_bytes(event: &wit::EventEnvelope) -> Option<usize> {
    use wit::EventPayload as P;

    let scope = &event.scope;
    let fields = [&scope.library, &scope.user, &scope.work, &scope.media_file];
    let mut bytes = wit::EventEnvelope::SIZE32
        + event.id.len()
        + fields.into_iter().flatten().map(String::len).sum::<usize>();
    let playback =
        |e: &wit::PlaybackEvent| e.user.len() + e.work.len() + e.media_file.len() + e.title.len();
    bytes += match &event.payload {
        P::WorkAdded(e) => e.work.len() + e.title.len(),
        P::WorkPlayed(e) => e.user.len() + e.work.len() + e.title.len(),
        P::Favorite(e) => e.user.len() + e.work.len() + e.title.len(),
        P::ProgressAtStop(e) => e.user.len() + e.work.len() + e.title.len(),
        P::PlaybackStarted(e) | P::PlaybackStopped(e) => playback(e),
        P::PlaybackPaused(e) | P::PlaybackResumed(e) => playback(&e.playback),
        P::PluginLoaded(id) | P::PluginUnloaded(id) => id.len(),
        P::Custom(e) => e.topic.len() + e.data.len(),
        P::ScanCompleted(e) => {
            bytes += e.library.len();
            for id in e
                .added_works
                .iter()
                .chain(&e.updated_works)
                .chain(&e.removed_works)
            {
                bytes += String::SIZE32 + id.len();
                if bytes > MAX_BATCH_BYTES {
                    return None;
                }
            }
            0
        }
        P::LibraryChanged(_)
        | P::ServerStarted
        | P::BackgroundCompleted(_)
        | P::TranscodeAttempted(_)
        | P::UserChanged(_)
        | P::UserLoggedIn
        | P::MediaFileChanged(_)
        | P::WorkMetadataChanged
        | P::AnalysisCompleted(_)
        | P::ScanStarted => 0,
        _ => return None,
    };
    (bytes <= MAX_BATCH_BYTES).then_some(bytes)
}

/// Compare all known scope fields, including absent versus present values.
pub(crate) fn same_scope(a: &wit::EventScope, b: &wit::EventScope) -> bool {
    a.library == b.library
        && a.user == b.user
        && a.work == b.work
        && a.media_file == b.media_file
        && a.kind == b.kind
}

/// Exact schema a guest publishes under `<plugin-id>:<name>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventPublication {
    pub topic: String,
    pub version: u32,
    pub subscribers: Vec<String>,
}

impl EventPublication {
    /// Require an explicit audience; the public opt-in is its own complete list.
    pub(crate) fn valid_audience(&self) -> bool {
        let audience = &self.subscribers;
        matches!(audience.as_slice(), [id] if id == "*")
            || (!audience.is_empty()
                && audience.len() <= MAX_DECLARATIONS
                && audience.iter().enumerate().all(|(i, id)| {
                    id.len() <= 128
                        && crate::manifest::validate_plugin_id(id).is_ok()
                        && !audience[..i].contains(id)
                }))
    }
}

/// Exact topic and schema, with an AND across populated scope filters.
/// Scope filters never grant access; an absent scope cannot match one.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventSubscription {
    pub topic: String,
    /// A custom topic's schema version; omitted for a built-in topic.
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub libraries: Vec<LibraryId>,
    #[serde(default)]
    pub users: Vec<UserId>,
    #[serde(default)]
    pub media_kinds: Vec<WorkKind>,
}

impl EventSubscription {
    pub(crate) fn matches_topic(&self, topic: &str, version: u32) -> bool {
        self.topic == topic && self.version == version
    }

    pub(crate) fn validate(&self) -> bool {
        self.libraries.len() <= MAX_DECLARATIONS
            && self.users.len() <= MAX_DECLARATIONS
            && self.media_kinds.len() <= MAX_DECLARATIONS
            && !self.media_kinds.contains(&WorkKind::Photo)
            && (TOPICS.contains(&self.topic.as_str()) || !self.scoped())
    }

    fn scoped(&self) -> bool {
        !self.libraries.is_empty() || !self.users.is_empty() || !self.media_kinds.is_empty()
    }

    /// Reject known mismatches before they occupy a subscriber's mailbox.
    pub(crate) fn accepts_known_scope(&self, scope: &wit::EventScope) -> bool {
        self.matches_scope(scope, scope.work.is_some())
    }

    fn matches_scope(&self, scope: &wit::EventScope, may_enrich: bool) -> bool {
        let library = scope
            .library
            .as_deref()
            .and_then(|id| id.parse().ok())
            .map(LibraryId::from_uuid);
        let user = scope
            .user
            .as_deref()
            .and_then(|id| id.parse().ok())
            .map(UserId::from_uuid);
        (self.libraries.is_empty() || library.map_or(may_enrich, |id| self.libraries.contains(&id)))
            && (self.users.is_empty() || user.is_some_and(|id| self.users.contains(&id)))
            && (self.media_kinds.is_empty()
                || scope.kind.map_or(may_enrich, |kind| {
                    self.media_kinds
                        .iter()
                        .any(|k| work_kind_to_wit(*k) == kind)
                }))
    }
}

/// Return the namespace of a bounded custom topic, never a built-in or wildcard.
pub(crate) fn custom_namespace(topic: &str) -> Option<&str> {
    if topic.len() > 128 {
        return None;
    }
    let (namespace, name) = topic.split_once(':')?;
    (crate::manifest::validate_plugin_id(namespace).is_ok()
        && !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'))
    .then_some(namespace)
}

/// Per-generation throttle shared by every store rebuilt for that generation.
#[derive(Default)]
pub(crate) struct PublicationRate(Mutex<Option<Instant>>);

impl PublicationRate {
    /// Charge at most one publication per second for this plugin generation.
    pub(crate) fn admit(&self, now: Instant) -> bool {
        let Ok(mut next) = self.0.lock() else {
            return false;
        };
        if next.is_some_and(|next| now < next) {
            return false;
        }
        *next = Some(now + Duration::from_secs(1));
        true
    }
}

/// An occurrence shared by the queues of its subscribers.
pub(crate) enum PendingEvent {
    Direct {
        topic: String,
        event: wit::EventEnvelope,
        work_scope: OnceCell<Option<Box<wit::EventEnvelope>>>,
    },
    Scrobble {
        id: Uuid,
        occurrence: Occurrence,
        enriched: OnceCell<Option<wit::EventEnvelope>>,
    },
}

impl PendingEvent {
    /// Manifest topic and log label; never includes payload data.
    pub(crate) fn topic(&self) -> &str {
        match self {
            Self::Direct { topic, .. } => topic,
            Self::Scrobble { .. } => "scrobble",
        }
    }

    /// An unbound, direct occurrence whose subscription filter can be checked
    /// from the envelope alone. Don't hold up a batch on storage or combine
    /// scopes that could change while a work is being resolved.
    pub(crate) fn batch_candidate(
        &self,
        subscriptions: &[EventSubscription],
    ) -> Option<&wit::EventEnvelope> {
        let Self::Direct { topic, event, .. } = self else {
            return None;
        };
        subscriptions
            .iter()
            .find(|sub| sub.matches_topic(topic, event.version))
            .is_none_or(|sub| sub.matches_scope(&event.scope, false))
            .then_some(event)
    }

    /// Resolve the wire payload and the user to verify at guest entry.
    /// A user in a direct event's scope is never a call principal.
    pub(crate) async fn resolve(
        &self,
        storage: Option<&dyn Storage>,
        subscriptions: &[EventSubscription],
    ) -> Option<(&wit::EventEnvelope, Option<UserId>)> {
        let version = match self {
            Self::Direct { event, .. } => event.version,
            Self::Scrobble { .. } => BUILTIN_VERSION,
        };
        let filter = subscriptions
            .iter()
            .find(|sub| sub.matches_topic(self.topic(), version));
        let (event, principal) = match self {
            Self::Direct {
                event, work_scope, ..
            } => {
                let mut resolved = event;
                if let Some(filter) = filter
                    && ((!filter.libraries.is_empty() && event.scope.library.is_none())
                        || (!filter.media_kinds.is_empty() && event.scope.kind.is_none()))
                    && let Some(work) = event
                        .scope
                        .work
                        .as_deref()
                        .and_then(|id| id.parse::<Uuid>().ok())
                        .map(WorkId::from_uuid)
                {
                    let storage = storage?;
                    resolved = work_scope
                        .get_or_init(|| async {
                            enrich_scope(event, storage, work).await.map(Box::new)
                        })
                        .await
                        .as_deref()?;
                }
                (resolved, None)
            }
            Self::Scrobble {
                id,
                occurrence,
                enriched,
            } => {
                let storage = storage?;
                let user = occurrence.user;
                let event = enriched
                    .get_or_init(|| occurrence.enrich(storage, *id))
                    .await
                    .as_ref()?;
                (event, Some(user))
            }
        };
        filter
            .is_none_or(|filter| filter.matches_scope(&event.scope, false))
            .then_some((event, principal))
    }
}

async fn enrich_scope(
    event: &wit::EventEnvelope,
    storage: &dyn Storage,
    work: WorkId,
) -> Option<wit::EventEnvelope> {
    let work = storage.get_work(work).await.ok()??;
    if work.kind == WorkKind::Photo
        || event
            .scope
            .library
            .as_deref()
            .is_some_and(|id| id != work.library_id.to_string())
    {
        return None;
    }
    let mut event = event.clone();
    event.scope.library = Some(work.library_id.to_string());
    event.scope.kind = Some(work_kind_to_wit(work.kind));
    Some(event)
}

/// Version-1 wire envelope. The ID comes from the occurrence, not the topic.
pub(crate) fn envelope(
    id: Uuid,
    scope: wit::EventScope,
    payload: wit::EventPayload,
) -> wit::EventEnvelope {
    wit::EventEnvelope {
        id: id.to_string(),
        version: BUILTIN_VERSION,
        scope,
        payload,
    }
}

/// Plugin lifecycle events broadcast to host-side subscribers.
///
/// `Discovered` and `Loaded` carry enough information that v2's tiered-trust
/// mode can drive its ack list off the same wire format without breaking
/// existing subscribers — additive evolution only.
#[derive(Debug, Clone)]
pub enum PluginLifecycleEvent {
    /// A `.wasm` file appeared in a watched directory. Fires *before* load.
    /// Boxed because `PluginManifest` is significantly larger than the other
    /// variants and Clippy flags the size disparity otherwise.
    Discovered(Box<DiscoveredEvent>),
    /// Plugin loaded successfully and is now dispatching.
    Loaded {
        plugin_id: PluginId,
        binary_sha256: String,
        hooks: Vec<HookKind>,
    },
    /// Plugin load failed (bad manifest, API mismatch, malformed binary).
    LoadFailed { path: PathBuf, reason: String },
    /// Plugin removed from the registry (file deleted, admin unloaded,
    /// or replaced by hot-reload).
    Unloaded {
        plugin_id: PluginId,
        reason: UnloadReason,
    },
    /// Plugin hit an unrecoverable trap during dispatch.
    Trapped {
        plugin_id: PluginId,
        hook: HookKind,
        trap: String,
    },
}

#[derive(Debug, Clone)]
pub struct DiscoveredEvent {
    pub path: PathBuf,
    pub manifest: PluginManifest,
    pub binary_sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnloadReason {
    FileRemoved,
    ReplacedByHotReload,
    TooManyTraps,
    AdminRequested,
    Shutdown,
}

/// Thin wrapper around `tokio::sync::broadcast` so callers don't have to
/// know the channel's exact capacity or the receiver type explicitly.
#[derive(Clone)]
pub struct LifecycleBus {
    tx: broadcast::Sender<PluginLifecycleEvent>,
}

impl LifecycleBus {
    pub fn new(capacity: usize) -> Self {
        let (tx, _) = broadcast::channel(capacity);
        Self { tx }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<PluginLifecycleEvent> {
        self.tx.subscribe()
    }

    /// Send an event. Bridges into the tracing subscriber under
    /// `noflex_plugin::lifecycle` so events show up in operational logs
    /// even when no async subscriber is wired up.
    pub fn emit(&self, ev: PluginLifecycleEvent) {
        match &ev {
            PluginLifecycleEvent::Discovered(d) => tracing::info!(
                target: "noflex_plugin::lifecycle",
                kind = "discovered",
                path = %d.path.display(),
                plugin_id = %d.manifest.plugin_id,
                version = %d.manifest.version,
                sha256 = %d.binary_sha256,
                hooks = ?d.manifest.hooks,
            ),
            PluginLifecycleEvent::Loaded {
                plugin_id,
                binary_sha256,
                hooks,
            } => tracing::info!(
                target: "noflex_plugin::lifecycle",
                kind = "loaded",
                plugin_id = %plugin_id,
                sha256 = %binary_sha256,
                hooks = ?hooks,
            ),
            PluginLifecycleEvent::LoadFailed { path, reason } => tracing::warn!(
                target: "noflex_plugin::lifecycle",
                kind = "load_failed",
                path = %path.display(),
                reason = %reason,
            ),
            PluginLifecycleEvent::Unloaded { plugin_id, reason } => tracing::info!(
                target: "noflex_plugin::lifecycle",
                kind = "unloaded",
                plugin_id = %plugin_id,
                reason = ?reason,
            ),
            PluginLifecycleEvent::Trapped {
                plugin_id,
                hook,
                trap,
            } => tracing::error!(
                target: "noflex_plugin::lifecycle",
                kind = "trapped",
                plugin_id = %plugin_id,
                hook = ?hook,
                trap = %trap,
            ),
        }
        // Best-effort: dropped if no subscribers; bus is fire-and-forget.
        let _ = self.tx.send(ev);
    }
}

impl Default for LifecycleBus {
    fn default() -> Self {
        Self::new(256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subscription_filters_are_conjunctive_and_unknown_scope_fails_closed() {
        let library = LibraryId::new();
        let user = UserId::new();
        let filter = EventSubscription {
            topic: "playback-paused".into(),
            version: BUILTIN_VERSION,
            libraries: vec![library],
            users: vec![user],
            media_kinds: vec![WorkKind::Movie],
        };
        let mut scope = wit::EventScope {
            library: Some(library.to_string()),
            user: Some(user.to_string()),
            work: Some(WorkId::new().to_string()),
            media_file: None,
            kind: None,
        };
        assert!(filter.accepts_known_scope(&scope));
        assert!(!filter.matches_scope(&scope, false));
        scope.kind = Some(wit::WorkKind::Movie);
        assert!(filter.matches_scope(&scope, false));
        scope.user = Some(UserId::new().to_string());
        assert!(!filter.accepts_known_scope(&scope));
        assert!(!filter.matches_topic("playback-paused", 1));
    }

    #[test]
    fn batch_candidates_recheck_scope_and_leave_storage_enrichment_to_singletons() {
        let library = LibraryId::new();
        let work = WorkId::new().to_string();
        let subscriptions = [EventSubscription {
            topic: "work-added".into(),
            version: BUILTIN_VERSION,
            libraries: vec![library],
            users: vec![],
            media_kinds: vec![WorkKind::Movie],
        }];
        let occurrence = |library: LibraryId, kind| PendingEvent::Direct {
            topic: "work-added".into(),
            event: envelope(
                Uuid::now_v7(),
                wit::EventScope {
                    library: Some(library.to_string()),
                    user: None,
                    work: Some(work.clone()),
                    media_file: None,
                    kind,
                },
                wit::EventPayload::WorkAdded(wit::WorkAddedEvent {
                    work: work.clone(),
                    title: "Alien".into(),
                }),
            ),
            work_scope: OnceCell::new(),
        };
        let known = occurrence(library, Some(wit::WorkKind::Movie));
        assert!(known.batch_candidate(&subscriptions).is_some());
        let unknown = occurrence(library, None);
        assert!(unknown.batch_candidate(&subscriptions).is_none());
        let wrong = occurrence(LibraryId::new(), Some(wit::WorkKind::Movie));
        assert!(wrong.batch_candidate(&subscriptions).is_none());
    }

    #[test]
    fn public_custom_audience_is_an_explicit_standalone_opt_in() {
        let mut publication = EventPublication {
            topic: "publisher:notice".into(),
            version: 1,
            subscribers: vec![],
        };
        assert!(!publication.valid_audience());
        publication.subscribers.push("receiver".into());
        assert!(publication.valid_audience());
        publication.subscribers.push("*".into());
        assert!(!publication.valid_audience());
        publication.subscribers.remove(0);
        assert!(publication.valid_audience());
    }

    #[test]
    fn publication_rate_is_shared_across_calls() {
        let rate = PublicationRate::default();
        let now = Instant::now();
        assert!(rate.admit(now));
        assert!(!rate.admit(now + Duration::from_millis(999)));
        assert!(rate.admit(now + Duration::from_secs(1)));
    }

    #[tokio::test]
    async fn emit_and_subscribe() {
        let bus = LifecycleBus::new(8);
        let mut rx = bus.subscribe();
        bus.emit(PluginLifecycleEvent::Unloaded {
            plugin_id: PluginId("test".into()),
            reason: UnloadReason::Shutdown,
        });
        let got = rx.recv().await.expect("event delivered");
        assert!(matches!(
            got,
            PluginLifecycleEvent::Unloaded {
                reason: UnloadReason::Shutdown,
                ..
            }
        ));
    }
}
