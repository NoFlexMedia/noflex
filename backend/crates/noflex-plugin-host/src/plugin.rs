// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::BTreeMap,
    fmt,
    future::Future,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};

use futures::{Sink as _, StreamExt as _};
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tokio::sync::{mpsc, oneshot};
use wasmtime::{
    Engine, Store, StoreContextMut, UpdateDeadline,
    component::{
        Accessor, Component, ComponentNamedList, Lift, Linker, Lower, Source, StreamConsumer,
        StreamReader, StreamResult, TypedFunc,
    },
};

use crate::{
    EmbedInput, EngineConfig, HookKind, HostError, PluginCtx, PluginLimits, PluginManifest,
    analysis::{self, AnalysisCall, AnalysisOutcome, AnalysisPlugin},
    bindings::{
        api_mount::{ApiMountPlugin, exports::noflex::plugin::api_mount as api_mount_exports},
        embedder::{
            EmbedderPlugin as EmbedderPluginBinding, noflex::plugin::types as embedder_types,
        },
        event_consumer::{EventConsumerPlugin, noflex::plugin::types as event_types},
        external_auth::{
            ExternalAuthPlugin, exports::noflex::plugin::external_auth as external_auth_exports,
            noflex::plugin::types as external_auth_types,
        },
        map_tiles::{
            MapTilesPlugin, exports::noflex::plugin::map_tiles as map_tiles_exports,
            noflex::plugin::types as map_tiles_types,
        },
        metadata_and_image::{
            MetadataImagePlugin as ImagePlugin, exports::noflex::plugin::image as image_exports,
        },
        metadata_only::{
            MetadataPlugin,
            noflex::plugin::types::{
                ExternalId as WitExternalId, PluginError as WitPluginError,
                SearchQuery as WitSearchQuery, TaskOutcome as WitTaskOutcome,
                WorkKind as WitWorkKind,
            },
        },
        music_planner::{
            MusicPlannerPlugin, exports::noflex::plugin::music_planner as music_planner_exports,
            noflex::plugin::types as music_planner_types,
        },
        ratings::{RatingsPlugin, noflex::plugin::types as ratings_types},
        subtitle::{
            SubtitlePlugin, exports::noflex::plugin::subtitle as subtitle_exports,
            noflex::plugin::types as subtitle_types,
        },
        user_link::{
            UserLinkPlugin, exports::noflex::plugin::user_link as user_link_exports,
            noflex::plugin::types as user_link_types,
        },
    },
    dispatch::{CallTable, PluginCtxParts},
    events::{EventSubscription, MAX_BATCH_BYTES, PendingEvent, batch_bytes, same_scope},
    http_routes::{self, CompiledRoutes, HttpRoutesPlugin, RouteCall, RouteOutcome},
    integration_hooks as hooks_ext,
    manifest::{EmbeddingClaim, TaskRegistration},
    metadata_and_image::noflex::plugin::types as image_types,
    plugin_metadata::{
        MetadataMatch as WitMetadataMatch, MetadataPayload as WitMetadataPayload,
        MetadataPerson as WitMetadataPerson, ProviderAttribution as WitProviderAttribution,
    },
    pressure::{Level, Resource},
    providers::{
        self, CallError as ProviderError, Delegation, ProviderCall, ProviderContext,
        ProviderOrigin, ProviderPlugin, ProviderPluginPre,
    },
    resource_limits::MemoryGauge,
};

/// Provider rejection inside the dispatch result so it doesn't recycle a healthy store.
type ProviderOutcome = Result<Result<Vec<u8>, ProviderError>, HostError>;

const CALL_QUEUE_CAPACITY: usize = 64;
const EVENT_QUEUE_CAPACITY: usize = 32;
const EVENT_BATCH_COUNT: usize = 16;
const EVENT_COALESCE: Duration = Duration::from_millis(10);

/// Most export calls one instance runs at once. Past it the instance stops
/// draining its queue, so the bounded queue fills and callers see
/// [`HostError::Overloaded`] instead of an unbounded in-flight set.
const MAX_INFLIGHT_CALLS: usize = 64;
/// [`MAX_INFLIGHT_CALLS`] while host memory is critical: every call can
/// hold host memory (request and response bodies, images), and callers
/// already treat `Overloaded` as "later".
const MAX_INFLIGHT_CALLS_MEMORY_CRITICAL: usize = 8;

const IMAGE_STREAM_CHUNKS: usize = 8;
const MAX_IMAGE_BYTES: usize = 32 * 1024 * 1024;
/// A feature's subtitles are well under a megabyte; anything near this is
/// not a subtitle.
const MAX_SUBTITLE_BYTES: usize = 8 * 1024 * 1024;

/// Consecutive traps that open the circuit breaker. While it is open the
/// instance task answers every call with the circuit error and waits for
/// the channel to close; the plugin stays down until it is reloaded
/// (hot-reload, admin action, or restart).
const MAX_CONSECUTIVE_TRAPS: u32 = 5;

/// Recycle backoff: doubles per consecutive trap, capped. A trap during
/// concurrent calls counts once per recycle, not once per failed call.
const RECYCLE_BACKOFF_INITIAL: Duration = Duration::from_millis(100);
const RECYCLE_BACKOFF_MAX: Duration = Duration::from_secs(30);

/// Stable, plugin-author-chosen identifier (from manifest).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PluginId(pub String);

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for PluginId {
    fn from(s: String) -> Self {
        PluginId(s)
    }
}

/// `call_search`'s wire result: dispatch error outside, plugin error inside.
type SearchOutcome = Result<Result<Vec<WitMetadataMatch>, WitPluginError>, HostError>;

/// `call_supports`'s wire result.
type SupportsOutcome = Result<bool, HostError>;

/// `call_attribution`'s wire result.
type AttributionOutcome = Result<Option<WitProviderAttribution>, HostError>;

/// `call_fetch_image`'s wire result: dispatch error outside, plugin error inside.
type FetchImageOutcome =
    Result<Result<(image_types::ImageMeta, Vec<u8>), image_types::PluginError>, HostError>;

/// `call_list_candidates`'s wire result: dispatch error outside, plugin error inside.
type ListCandidatesOutcome =
    Result<Result<Vec<image_exports::ImageCandidate>, image_types::PluginError>, HostError>;

/// `call_fetch`'s wire result: dispatch error outside, plugin error inside.
type FetchOutcome = Result<Result<WitMetadataPayload, WitPluginError>, HostError>;

/// `call_fetch_person`'s wire result: dispatch error outside, plugin error inside.
type FetchPersonOutcome = Result<Result<WitMetadataPerson, WitPluginError>, HostError>;

type EventOutcome = Result<Result<EventAttempt, event_types::PluginError>, HostError>;

/// `call_link_start`'s wire result: dispatch error outside, plugin error inside.
type LinkStartOutcome =
    Result<Result<user_link_exports::LinkChallenge, user_link_types::PluginError>, HostError>;

/// `call_link_complete`'s wire result: dispatch error outside, plugin error inside.
type LinkCompleteOutcome =
    Result<Result<Vec<user_link_exports::UserSecret>, user_link_types::PluginError>, HostError>;

/// `call_unlink`'s wire result: dispatch error outside, plugin error inside.
type UnlinkOutcome = Result<Result<(), user_link_types::PluginError>, HostError>;
type ExternalAuthStartOutcome = Result<Result<String, external_auth_types::PluginError>, HostError>;
type ExternalAuthCompleteOutcome = Result<
    Result<external_auth_exports::VerifiedIdentity, external_auth_types::PluginError>,
    HostError,
>;

/// `call_embed`'s wire result: dispatch error outside, plugin error inside.
type EmbedOutcome = Result<Result<Vec<Vec<f32>>, embedder_types::PluginError>, HostError>;

/// `call_map_fetch`'s wire result: dispatch error outside, plugin error inside.
type MapFetchOutcome =
    Result<Result<map_tiles_exports::MapResource, map_tiles_types::PluginError>, HostError>;

/// `call_music_plan`'s wire result: dispatch error outside, plugin error inside.
pub type MusicPlanOutcome =
    Result<Result<music_planner_exports::MusicPlan, music_planner_types::PluginError>, HostError>;

/// `call_api_mount`'s result: the plugin's answer, or why it gave none.
pub(crate) type ApiMountOutcome = Result<api_mount_exports::Response, HostError>;

/// `call_map_info`'s result: the style's path, none while the map is off,
/// and the map's attribution.
type MapInfoOutcome = Result<(Option<String>, String), HostError>;

/// `call_ratings`'s wire result: dispatch error outside, plugin error inside.
type RatingsOutcome =
    Result<Result<Vec<ratings_types::Rating>, ratings_types::PluginError>, HostError>;

/// `call_subtitle_search`'s wire result: dispatch error outside, plugin error
/// inside.
type SubtitleSearchOutcome =
    Result<Result<Vec<subtitle_exports::SubtitleMatch>, subtitle_types::PluginError>, HostError>;

/// `call_subtitle_download`'s wire result: the format and the bytes.
type SubtitleDownloadOutcome =
    Result<Result<(String, Vec<u8>), subtitle_types::PluginError>, HostError>;

/// Host-side mirror of the WIT `task-outcome` variant: `done` retires the
/// invocation, `more` carries the guest-owned cursor and asks for a prompt
/// re-invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskOutcome {
    Done,
    More(String),
}

impl From<WitTaskOutcome> for TaskOutcome {
    fn from(o: WitTaskOutcome) -> Self {
        match o {
            WitTaskOutcome::Done => TaskOutcome::Done,
            WitTaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

// Each bindgen module emits its own `TaskOutcome`; they are identical
// over the wire, so conversion is a mechanical re-tag.
impl From<image_types::TaskOutcome> for TaskOutcome {
    fn from(o: image_types::TaskOutcome) -> Self {
        match o {
            image_types::TaskOutcome::Done => TaskOutcome::Done,
            image_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<event_types::TaskOutcome> for TaskOutcome {
    fn from(o: event_types::TaskOutcome) -> Self {
        match o {
            event_types::TaskOutcome::Done => TaskOutcome::Done,
            event_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<user_link_types::TaskOutcome> for TaskOutcome {
    fn from(o: user_link_types::TaskOutcome) -> Self {
        match o {
            user_link_types::TaskOutcome::Done => TaskOutcome::Done,
            user_link_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<embedder_types::TaskOutcome> for TaskOutcome {
    fn from(o: embedder_types::TaskOutcome) -> Self {
        match o {
            embedder_types::TaskOutcome::Done => TaskOutcome::Done,
            embedder_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<ratings_types::TaskOutcome> for TaskOutcome {
    fn from(o: ratings_types::TaskOutcome) -> Self {
        match o {
            ratings_types::TaskOutcome::Done => TaskOutcome::Done,
            ratings_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<map_tiles_types::TaskOutcome> for TaskOutcome {
    fn from(o: map_tiles_types::TaskOutcome) -> Self {
        match o {
            map_tiles_types::TaskOutcome::Done => TaskOutcome::Done,
            map_tiles_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<music_planner_types::TaskOutcome> for TaskOutcome {
    fn from(o: music_planner_types::TaskOutcome) -> Self {
        match o {
            music_planner_types::TaskOutcome::Done => TaskOutcome::Done,
            music_planner_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<external_auth_types::TaskOutcome> for TaskOutcome {
    fn from(o: external_auth_types::TaskOutcome) -> Self {
        match o {
            external_auth_types::TaskOutcome::Done => TaskOutcome::Done,
            external_auth_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

impl From<subtitle_types::TaskOutcome> for TaskOutcome {
    fn from(o: subtitle_types::TaskOutcome) -> Self {
        match o {
            subtitle_types::TaskOutcome::Done => TaskOutcome::Done,
            subtitle_types::TaskOutcome::More(cursor) => TaskOutcome::More(cursor),
        }
    }
}

/// `run_task_on` normalizes every world's `plugin-error` onto the
/// `metadata-plugin` binding's, so [`RunTaskOutcome`] stays one type
/// regardless of which world supplied the `background` export. Like
/// `TaskOutcome`, the per-module variants are identical over the wire.
macro_rules! impl_plugin_error_from {
    ($src:path) => {
        impl From<$src> for WitPluginError {
            fn from(e: $src) -> Self {
                use $src as Src;
                match e {
                    Src::Unavailable(m) => WitPluginError::Unavailable(m),
                    Src::BadInput(m) => WitPluginError::BadInput(m),
                    Src::NotFound => WitPluginError::NotFound,
                    Src::RateLimited(s) => WitPluginError::RateLimited(s),
                    Src::Internal(m) => WitPluginError::Internal(m),
                    Src::Trapped(m) => WitPluginError::Trapped(m),
                    Src::CapabilityDenied(m) => WitPluginError::CapabilityDenied(m),
                }
            }
        }
    };
}

impl_plugin_error_from!(image_types::PluginError);
impl_plugin_error_from!(event_types::PluginError);
impl_plugin_error_from!(user_link_types::PluginError);
impl_plugin_error_from!(embedder_types::PluginError);
impl_plugin_error_from!(ratings_types::PluginError);
impl_plugin_error_from!(map_tiles_types::PluginError);
impl_plugin_error_from!(music_planner_types::PluginError);
impl_plugin_error_from!(external_auth_types::PluginError);
impl_plugin_error_from!(subtitle_types::PluginError);

/// `call_run_task`'s wire result: dispatch error outside, plugin error inside.
type RunTaskOutcome = Result<Result<TaskOutcome, WitPluginError>, HostError>;

/// Live health of one manifest-registered background task, updated by the
/// scheduler after every invocation. `last_run_at` is when the last
/// invocation *finished*, success or failure.
#[derive(Debug, Clone)]
pub struct TaskHealth {
    pub interval_ms: u64,
    pub last_run_at: Option<OffsetDateTime>,
    pub consecutive_failures: u32,
    pub total_runs: u64,
}

impl TaskHealth {
    fn new(reg: &TaskRegistration) -> Self {
        Self {
            interval_ms: reg.interval_ms,
            last_run_at: None,
            consecutive_failures: 0,
            total_runs: 0,
        }
    }
}

/// Mutable health shared between the instance task, the background-task
/// scheduler, and the registry's GraphQL snapshots. One `RwLock` per
/// plugin; critical sections never cross an `.await`.
#[derive(Debug, Default)]
pub struct PluginHealth {
    /// Times the instance was torn down and re-instantiated after a trap.
    pub instance_restarts: u32,
    /// Circuit breaker: set after [`MAX_CONSECUTIVE_TRAPS`] traps in a
    /// row. The plugin stays down until reloaded.
    pub circuit_open: bool,
    pub last_trap: Option<String>,
    /// Per-task health, keyed by manifest task name.
    pub tasks: BTreeMap<String, TaskHealth>,
    /// Times an idle instance was recycled to give its memory back while
    /// host memory was critical. Not traps: they never open the circuit.
    pub reclaims: u32,
}

impl PluginHealth {
    fn from_manifest(manifest: &PluginManifest) -> Self {
        Self {
            tasks: manifest
                .tasks
                .iter()
                .map(|t| (t.name.clone(), TaskHealth::new(t)))
                .collect(),
            ..Self::default()
        }
    }
}

/// One hook invocation handed to the plugin's instance task. The response
/// channel is owned by the caller; the task answers exactly once.
enum HookCall {
    Search {
        query: WitSearchQuery,
        respond: oneshot::Sender<SearchOutcome>,
    },
    Supports {
        kind: WitWorkKind,
        respond: oneshot::Sender<SupportsOutcome>,
    },
    Attribution {
        respond: oneshot::Sender<AttributionOutcome>,
    },
    FetchImage {
        id: image_types::ExternalId,
        kind: image_types::ImageKind,
        language: Option<String>,
        respond: oneshot::Sender<FetchImageOutcome>,
    },
    ListCandidates {
        id: image_types::ExternalId,
        kind: image_types::ImageKind,
        respond: oneshot::Sender<ListCandidatesOutcome>,
    },
    FetchCandidate {
        handle: String,
        preview: bool,
        respond: oneshot::Sender<FetchImageOutcome>,
    },
    FetchMetadata {
        id: WitExternalId,
        respond: oneshot::Sender<FetchOutcome>,
    },
    FetchPerson {
        id: WitExternalId,
        respond: oneshot::Sender<FetchPersonOutcome>,
    },
    RunTask {
        user: Option<noflex_core::UserId>,
        timer_publication: bool,
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
        respond: oneshot::Sender<RunTaskOutcome>,
    },
    Event {
        events: Vec<event_types::EventEnvelope>,
        principal: Option<noflex_core::UserId>,
        retired: Arc<AtomicBool>,
        durable: Option<DurableEventCall>,
        respond: oneshot::Sender<EventOutcome>,
    },
    LinkStart {
        user_id: String,
        respond: oneshot::Sender<LinkStartOutcome>,
    },
    LinkComplete {
        user_id: String,
        state: String,
        callback_query: String,
        respond: oneshot::Sender<LinkCompleteOutcome>,
    },
    Unlink {
        user_id: String,
        respond: oneshot::Sender<UnlinkOutcome>,
    },
    ExternalAuthStart {
        callback_uri: String,
        state: String,
        pkce_challenge: String,
        respond: oneshot::Sender<ExternalAuthStartOutcome>,
    },
    ExternalAuthComplete {
        callback_uri: String,
        code: String,
        pkce_verifier: String,
        respond: oneshot::Sender<ExternalAuthCompleteOutcome>,
    },
    Embed {
        inputs: Vec<EmbedInput>,
        delegation: Option<Delegation>,
        respond: oneshot::Sender<EmbedOutcome>,
    },
    Ratings {
        ids: Vec<ratings_types::ExternalId>,
        kind: ratings_types::WorkKind,
        delegation: Option<Delegation>,
        respond: oneshot::Sender<RatingsOutcome>,
    },
    MapFetch {
        path: String,
        respond: oneshot::Sender<MapFetchOutcome>,
    },
    MapInfo {
        respond: oneshot::Sender<MapInfoOutcome>,
    },
    MusicPlan {
        request: music_planner_exports::PlanRequest,
        respond: oneshot::Sender<MusicPlanOutcome>,
    },
    ApiMount {
        request: api_mount_exports::Request,
        user: Option<noflex_core::UserId>,
        respond: oneshot::Sender<ApiMountOutcome>,
    },
    SubtitleSearch {
        query: subtitle_exports::SubtitleQuery,
        respond: oneshot::Sender<SubtitleSearchOutcome>,
    },
    SubtitleDownload {
        handle: String,
        respond: oneshot::Sender<SubtitleDownloadOutcome>,
    },
    HttpRoute {
        call: RouteCall,
        respond: oneshot::Sender<RouteOutcome>,
    },
    Provider {
        call: ProviderCall,
        respond: oneshot::Sender<ProviderOutcome>,
    },
    Analysis {
        call: AnalysisCall,
        respond: oneshot::Sender<AnalysisOutcome>,
    },
    Segments {
        query: hooks_ext::seg::SegmentQuery,
        respond: oneshot::Sender<hooks_ext::HookOutcome<hooks_ext::seg::SegmentsAnswer>>,
    },
    Lyrics {
        query: hooks_ext::lyr::LyricsQuery,
        respond: oneshot::Sender<hooks_ext::HookOutcome<hooks_ext::lyr::LyricsAnswer>>,
    },
    Discovery {
        op: hooks_ext::DiscoveryOp,
        respond: oneshot::Sender<hooks_ext::HookOutcome<hooks_ext::DiscoveryAnswer>>,
    },
    Acquisition {
        connection: String,
        op: hooks_ext::AcquisitionOp,
        respond: oneshot::Sender<hooks_ext::HookOutcome<hooks_ext::AcquisitionAnswer>>,
    },
}

impl HookCall {
    fn is_cancelled(&self) -> bool {
        match self {
            Self::Search { respond, .. } => respond.is_closed(),
            Self::Supports { respond, .. } => respond.is_closed(),
            Self::Attribution { respond } => respond.is_closed(),
            Self::FetchImage { respond, .. } => respond.is_closed(),
            Self::ListCandidates { respond, .. } => respond.is_closed(),
            Self::FetchCandidate { respond, .. } => respond.is_closed(),
            Self::FetchMetadata { respond, .. } => respond.is_closed(),
            Self::FetchPerson { respond, .. } => respond.is_closed(),
            Self::RunTask { respond, .. } => respond.is_closed(),
            Self::Event {
                retired, respond, ..
            } => retired.load(Ordering::Acquire) || respond.is_closed(),
            Self::LinkStart { respond, .. } => respond.is_closed(),
            Self::LinkComplete { respond, .. } => respond.is_closed(),
            Self::Unlink { respond, .. } => respond.is_closed(),
            Self::ExternalAuthStart { respond, .. } => respond.is_closed(),
            Self::ExternalAuthComplete { respond, .. } => respond.is_closed(),
            Self::Embed { respond, .. } => respond.is_closed(),
            Self::Ratings { respond, .. } => respond.is_closed(),
            Self::MapFetch { respond, .. } => respond.is_closed(),
            Self::MapInfo { respond } => respond.is_closed(),
            Self::MusicPlan { respond, .. } => respond.is_closed(),
            Self::ApiMount { respond, .. } => respond.is_closed(),
            Self::SubtitleSearch { respond, .. } => respond.is_closed(),
            Self::SubtitleDownload { respond, .. } => respond.is_closed(),
            Self::HttpRoute { respond, .. } => respond.is_closed(),
            Self::Provider { respond, .. } => respond.is_closed(),
            Self::Analysis { respond, .. } => respond.is_closed(),
            Self::Segments { respond, .. } => respond.is_closed(),
            Self::Lyrics { respond, .. } => respond.is_closed(),
            Self::Discovery { respond, .. } => respond.is_closed(),
            Self::Acquisition { respond, .. } => respond.is_closed(),
        }
    }

    /// Answer the caller with a dispatch-level failure. Used when the
    /// instance never came up (instantiate trap) so callers see the real
    /// cause instead of a silently-closed channel.
    fn fail(self, msg: &str) {
        match self {
            HookCall::Search { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Supports { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Attribution { respond } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::FetchImage { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::ListCandidates { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::FetchCandidate { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::FetchMetadata { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::FetchPerson { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::RunTask { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Event { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::LinkStart { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::LinkComplete { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Unlink { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::ExternalAuthStart { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::ExternalAuthComplete { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Embed { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Ratings { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::MapFetch { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::MapInfo { respond } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::MusicPlan { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::ApiMount { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::SubtitleSearch { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::SubtitleDownload { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Provider { respond, .. } => {
                let _ = respond.send(Ok(Err(ProviderError::Unavailable)));
            }
            HookCall::Analysis { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::HttpRoute { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Segments { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Lyrics { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Discovery { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
            HookCall::Acquisition { respond, .. } => {
                let _ = respond.send(Err(HostError::Wasm(msg.to_string())));
            }
        }
    }
}

/// The hook interfaces a component actually exports, bound at
/// instantiation. A plugin may export any subset; each field is `None`
/// when the component doesn't provide that interface. At least one must
/// be `Some` — a component with no recognized hook is an instantiate
/// failure.
struct BoundHooks {
    metadata: Option<MetadataPlugin>,
    image: Option<ImagePlugin>,
    event_consumer: Option<EventConsumerPlugin>,
    user_link: Option<UserLinkPlugin>,
    external_auth: Option<ExternalAuthPlugin>,
    embedder: Option<EmbedderPluginBinding>,
    ratings: Option<RatingsPlugin>,
    map_tiles: Option<MapTilesPlugin>,
    music_planner: Option<MusicPlannerPlugin>,
    api_mount: Option<ApiMountPlugin>,
    subtitle: Option<SubtitlePlugin>,
    http_routes: Option<HttpRoutesPlugin>,
    providers: Option<ProviderPlugin>,
    analysis: Option<AnalysisPlugin>,
    segments: Option<hooks_ext::SegmentsPlugin>,
    lyrics: Option<hooks_ext::LyricsPlugin>,
    discovery: Option<hooks_ext::DiscoveryPlugin>,
    acquisition: Option<hooks_ext::AcquisitionPlugin>,
}

impl BoundHooks {
    fn any_bound(&self) -> bool {
        self.metadata.is_some()
            || self.image.is_some()
            || self.event_consumer.is_some()
            || self.user_link.is_some()
            || self.external_auth.is_some()
            || self.embedder.is_some()
            || self.ratings.is_some()
            || self.map_tiles.is_some()
            || self.music_planner.is_some()
            || self.api_mount.is_some()
            || self.subtitle.is_some()
            || self.http_routes.is_some()
            || self.providers.is_some()
            || self.analysis.is_some()
            || self.segments.is_some()
            || self.lyrics.is_some()
            || self.discovery.is_some()
            || self.acquisition.is_some()
    }
}

/// Handle to the plugin's single long-lived instance. Dropping the last
/// handle closes the call channel, which lets the instance task drain
/// in-flight calls and shut the store down.
#[derive(Clone)]
struct PluginInstance {
    calls: mpsc::Sender<HookCall>,
    /// Asks the instance task to recycle the instance if it is idle.
    reclaim: Arc<tokio::sync::Notify>,
}

impl PluginInstance {
    fn enqueue(&self, id: &PluginId, call: HookCall) -> Result<(), HostError> {
        self.calls.try_send(call).map_err(|error| match error {
            mpsc::error::TrySendError::Full(_) => HostError::Overloaded { id: id.0.clone() },
            mpsc::error::TrySendError::Closed(_) => {
                HostError::Wasm(format!("{id}: instance not running"))
            }
        })
    }
}

/// Whether the durable dispatcher can acknowledge an occurrence or should retry.
#[derive(Clone, Copy)]
pub(crate) enum EventAttempt {
    Delivered,
    Filtered,
    Failed,
    Deferred,
}

struct EventOffer {
    pending: Arc<PendingEvent>,
    ack: Option<EventAck>,
}

struct EventAck {
    call: DurableEventCall,
    respond: oneshot::Sender<EventAttempt>,
}

struct DurableEventCall {
    library: noflex_core::LibraryId,
    deadline: tokio::time::Instant,
    enter: oneshot::Sender<()>,
}

impl DurableEventCall {
    fn is_expired(&self) -> bool {
        self.enter.is_closed() || tokio::time::Instant::now() >= self.deadline
    }

    fn try_enter(self, deadline: Instant) -> bool {
        tokio::time::Instant::now() < tokio::time::Instant::from_std(deadline)
            && self.enter.send(()).is_ok()
    }
}

/// One ordered mailbox per consumer, shared by both delivery modes.
struct EventWorker {
    queue: mpsc::Sender<EventOffer>,
    retired: Arc<AtomicBool>,
    stop: Arc<tokio::sync::Notify>,
}

impl EventWorker {
    fn spawn(
        id: PluginId,
        instance: PluginInstance,
        storage: Option<Arc<dyn noflex_storage::Storage>>,
        subscriptions: Vec<EventSubscription>,
        batching: bool,
    ) -> Self {
        let (queue, mut rx) = mpsc::channel::<EventOffer>(EVENT_QUEUE_CAPACITY);
        let retired = Arc::new(AtomicBool::new(false));
        let call_retired = Arc::clone(&retired);
        let stop = Arc::new(tokio::sync::Notify::new());
        let stopped = Arc::clone(&stop);
        tokio::spawn(async move {
            let mut next = None;
            while !call_retired.load(Ordering::Acquire) {
                let offer = match next.take() {
                    Some(offer) => Some(offer),
                    None => tokio::select! {
                        offer = rx.recv() => offer,
                        () = stopped.notified() => break,
                    },
                };
                let Some(EventOffer { pending, ack }) = offer else {
                    break;
                };
                if ack.as_ref().is_some_and(|ack| ack.call.is_expired()) {
                    continue;
                }
                let resolved = pending.resolve(storage.as_deref(), &subscriptions).await;
                if ack.as_ref().is_some_and(|ack| ack.call.is_expired()) {
                    continue;
                }
                let Some((event, principal)) = resolved else {
                    if let Some(ack) = ack {
                        let attempt = if call_retired.load(Ordering::Acquire) {
                            EventAttempt::Deferred
                        } else {
                            EventAttempt::Filtered
                        };
                        let _ = ack.respond.send(attempt);
                    }
                    continue;
                };
                let mut events = vec![event.clone()];
                if batching && ack.is_none() && principal.is_none() {
                    next = Self::coalesce(&pending, &mut events, &mut rx, &subscriptions, &stopped)
                        .await;
                    if call_retired.load(Ordering::Acquire) {
                        break;
                    }
                }
                let (durable, ack) = ack.map(|ack| (ack.call, ack.respond)).unzip();
                let (respond, answer) = oneshot::channel();
                let result = match instance.enqueue(
                    &id,
                    HookCall::Event {
                        events,
                        principal,
                        retired: Arc::clone(&call_retired),
                        durable,
                        respond,
                    },
                ) {
                    Ok(()) => answer.await.unwrap_or_else(|_| {
                        Err(HostError::Wasm(format!("{id}: instance dropped the call")))
                    }),
                    Err(e) => Err(e),
                };
                if let Some(ack) = ack {
                    let attempt = match result {
                        Ok(Ok(attempt)) => attempt,
                        _ => EventAttempt::Failed,
                    };
                    let _ = ack.send(attempt);
                    continue;
                }
                let topic = pending.topic();
                match result {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => {
                        tracing::warn!(plugin = %id, topic, error = ?e, "event consumer returned an error")
                    }
                    Err(e) => {
                        tracing::warn!(plugin = %id, topic, error = %e, "event dispatch failed")
                    }
                }
            }
        });
        Self {
            queue,
            retired,
            stop,
        }
    }

    async fn deliver(
        &self,
        pending: Arc<PendingEvent>,
        library: noflex_core::LibraryId,
    ) -> EventAttempt {
        let (respond, answer) = oneshot::channel();
        let (enter, mut entered) = oneshot::channel();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
        let call = DurableEventCall {
            library,
            deadline,
            enter,
        };
        if self
            .queue
            .try_send(EventOffer {
                pending,
                ack: Some(EventAck { call, respond }),
            })
            .is_err()
        {
            return EventAttempt::Deferred;
        }
        match tokio::time::timeout_at(deadline, answer).await {
            Ok(Ok(EventAttempt::Failed) | Err(_)) | Err(_) => {
                // Closing the gate makes a late guest entry lose to expiry.
                entered.close();
                if entered.try_recv().is_ok() {
                    EventAttempt::Failed
                } else {
                    EventAttempt::Deferred
                }
            }
            Ok(Ok(attempt)) => attempt,
        }
    }

    /// Return the first offer that doesn't fit so it leads the next call.
    async fn coalesce(
        pending: &PendingEvent,
        events: &mut Vec<event_types::EventEnvelope>,
        rx: &mut mpsc::Receiver<EventOffer>,
        subscriptions: &[EventSubscription],
        stopped: &tokio::sync::Notify,
    ) -> Option<EventOffer> {
        let first = pending.batch_candidate(subscriptions)?;
        let mut bytes = batch_bytes(first)?;
        let timer = tokio::time::sleep(EVENT_COALESCE);
        tokio::pin!(timer);
        while events.len() < EVENT_BATCH_COUNT && bytes < MAX_BATCH_BYTES {
            let offer = tokio::select! {
                biased;
                () = stopped.notified() => return None,
                () = &mut timer => return None,
                offer = rx.recv() => offer?,
            };
            // The dispatcher has already authorized each offer's audience and
            // user. Reapply its exact subscription filter, not the lead's.
            if offer.ack.is_none()
                && offer.pending.topic() == pending.topic()
                && let Some(event) = offer.pending.batch_candidate(subscriptions)
                && event.version == first.version
                && same_scope(&event.scope, &first.scope)
                && let Some(size) = batch_bytes(event)
                && size <= MAX_BATCH_BYTES - bytes
            {
                bytes += size;
                events.push(event.clone());
            } else {
                return Some(offer);
            }
        }
        None
    }

    fn stop(&self) {
        // An in-flight guest may already have acted. Let its acknowledgement
        // reach the dispatcher; only discard calls that have not started.
        self.retired.store(true, Ordering::Release);
        self.stop.notify_one();
    }
}

impl Drop for EventWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Stream consumer that funnels a guest-produced byte stream into a
/// channel as it arrives. EOF is observed by the receiving end as the
/// channel closing: when the guest drops its write end, the runtime
/// drops this consumer and with it the sender.
struct ByteCollector {
    tx: futures::channel::mpsc::Sender<Vec<u8>>,
}

impl StreamConsumer<PluginCtx> for ByteCollector {
    type Item = u8;

    fn poll_consume(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        store: StoreContextMut<PluginCtx>,
        source: Source<'_, u8>,
        _finish: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        let mut source = source.as_direct(store);
        let chunk = source.remaining()?;
        if chunk.is_empty() {
            // An empty source is a writability probe on the guest's behalf
            // (WebAssembly/component-model#561), not data; report progress
            // so the guest is re-driven when real bytes arrive.
            return Poll::Ready(Ok(StreamResult::Completed));
        }
        let this = self.get_mut();
        match Pin::new(&mut this.tx).poll_ready(cx) {
            Poll::Ready(Ok(())) => {
                let n = chunk.len();
                let bytes = chunk.to_vec();
                source.mark_read(n);
                match Pin::new(&mut this.tx).start_send(bytes) {
                    Ok(()) => Poll::Ready(Ok(StreamResult::Completed)),
                    Err(_) => Poll::Ready(Ok(StreamResult::Dropped)),
                }
            }
            Poll::Ready(Err(_)) => Poll::Ready(Ok(StreamResult::Dropped)),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// A user whose background chain a task loop is to drop, and the sender it
/// answers once it has.
pub(crate) type TaskCancel = (noflex_core::UserId, oneshot::Sender<()>);

/// A loaded plugin — its WASM component plus the host's view of what it
/// exports. One instance services every hook call; callers reach it
/// through the async `call_*` methods.
pub struct LoadedPlugin {
    /// Identifies this load to the provider router independently of recycling.
    pub(crate) providers: ProviderContext,
    /// Whether the ratings hook can serve with only ratings service authority.
    pub(crate) standard_ratings: bool,
    /// Whether the embedding hook can serve without network or user authority.
    pub(crate) standard_embeddings: bool,
    pub id: PluginId,
    pub manifest: PluginManifest,
    pub path: PathBuf,
    pub binary_sha256: String,
    pub exported_hooks: Vec<HookKind>,
    pub component: Component,
    /// Per-plugin config blob from the server's
    /// `[plugins.per_plugin_config.<id>]` table, serialized as TOML.
    /// Returned to the guest via `host-config::read`.
    pub config_toml: String,
    /// What an embedder's vectors are stored under: the model its config
    /// names, else its manifest's `[embedding]`.
    pub embedding: Option<EmbeddingClaim>,
    /// Live health: instance restarts, circuit breaker, per-task scheduler
    /// state. Shared with the instance task and the task scheduler; the
    /// registry reads it for GraphQL snapshots.
    pub health: Arc<RwLock<PluginHealth>>,
    /// Users whose background chains the task loops are to drop, per task.
    task_cancels: std::sync::Mutex<BTreeMap<String, Vec<TaskCancel>>>,
    /// The live instance's linear memory.
    pub memory: Arc<MemoryGauge>,
    /// The cap the instance's memory can't grow past, in bytes.
    pub memory_limit_bytes: usize,
    activation: crate::activation::Activation,
    /// The templates and admission state for this generation's HTTP namespace.
    pub(crate) http_routes: CompiledRoutes,
    /// Requests to its `[api_mount]` under way at once, at most.
    pub(crate) api_slots: Arc<tokio::sync::Semaphore>,
    instance: PluginInstance,
    event_worker: Option<EventWorker>,
}

impl LoadedPlugin {
    /// Whether this generation can still issue or honor an analysis source.
    pub(crate) fn analysis_live(&self) -> bool {
        self.activation.is_live() && !self.instance_closed()
    }

    /// Dispatch one pressure-admitted analysis step through the live instance.
    pub(crate) async fn call_analysis(&self, call: AnalysisCall) -> AnalysisOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Analysis { call, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }
    /// Queue bounded provider work without retaining the plugin while the caller waits.
    pub(crate) fn enqueue_provider(
        &self,
        call: ProviderCall,
    ) -> Result<oneshot::Receiver<ProviderOutcome>, HostError> {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Provider { call, respond })?;
        Ok(answer)
    }

    /// Ask the instance to recycle itself if it has been idle a while, to
    /// give back the memory it grew. Cheap; an instance that is busy, or
    /// was busy recently, ignores it. Counted in [`PluginHealth::reclaims`]
    /// when it happens.
    pub fn request_reclaim(&self) {
        self.instance.reclaim.notify_one();
    }

    /// Run the plugin's `metadata.search()` export on its single instance.
    ///
    /// The call is queued to the instance task, which runs it inside the
    /// store's `run_concurrent` scope — concurrent `call_search` invocations
    /// genuinely overlap in the guest. Returns the list of matches the
    /// plugin produced, or a plugin error.
    pub async fn call_search(&self, query: WitSearchQuery) -> SearchOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Search { query, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Ask the plugin's `metadata.supports()` export whether it serves
    /// `kind`. Errors when the plugin exports no metadata hook or the
    /// call fails; callers treat that as "no".
    pub async fn call_supports(&self, kind: WitWorkKind) -> SupportsOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Supports { kind, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Ask the plugin's `metadata.attribution()` export how to credit it, or
    /// `ratings.attribution()` for a plugin with no metadata hook. Errors
    /// when it exports neither or the call fails.
    pub async fn call_attribution(&self) -> AttributionOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Attribution { respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `metadata.fetch()` export on its single instance.
    /// Queued and overlapped exactly like [`Self::call_search`]; the
    /// registry's provider-exclusive walk decides which candidate gets
    /// called, this is only the transport.
    pub async fn call_fetch(&self, id: WitExternalId) -> FetchOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::FetchMetadata { id, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `metadata.fetch-person()` export.
    pub async fn call_fetch_person(&self, id: WitExternalId) -> FetchPersonOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::FetchPerson { id, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `image.fetch()` export. The TMDb/TVDB plugins
    /// implement this alongside `metadata.search` so the host can grab
    /// posters + backdrops on demand.
    ///
    /// The guest returns the payload as a `stream<u8>`; it is read to
    /// completion here because the metadata pipeline above keeps `Vec<u8>`.
    pub async fn call_fetch_image(
        &self,
        external_id: image_types::ExternalId,
        kind: image_types::ImageKind,
        language: Option<String>,
    ) -> FetchImageOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::FetchImage {
                id: external_id,
                kind,
                language,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `image.list-candidates()` export: every `kind` image the
    /// provider has for `external_id`, best first.
    pub async fn call_list_candidates(
        &self,
        external_id: image_types::ExternalId,
        kind: image_types::ImageKind,
    ) -> ListCandidatesOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::ListCandidates {
                id: external_id,
                kind,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `image.fetch-candidate()` export for a handle its
    /// `list-candidates` returned, read to completion like [`Self::call_fetch_image`].
    /// `preview` asks for a small rendition.
    pub async fn call_fetch_candidate(&self, handle: String, preview: bool) -> FetchImageOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::FetchCandidate {
                handle,
                preview,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `background.run-task()` export with no user bound.
    /// Only the task scheduler (and tests) call this — foreground hook
    /// callers never see background invocations, though both overlap on
    /// the one instance.
    pub async fn call_run_task(
        &self,
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
    ) -> RunTaskOutcome {
        self.call_run_task_as(None, task, cursor, payload, false)
            .await
    }

    /// [`Self::call_run_task`] acting for `user`: per-user host imports
    /// inside the invocation are granted for that user only. The scheduler
    /// binds the user whose call enqueued the payload.
    pub(crate) async fn call_run_task_as(
        &self,
        user: Option<noflex_core::UserId>,
        task: String,
        cursor: Option<String>,
        payload: Option<String>,
        timer_publication: bool,
    ) -> RunTaskOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::RunTask {
                user,
                timer_publication: timer_publication && user.is_none() && cursor.is_none(),
                task,
                cursor,
                payload,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Offer a transient occurrence to this generation without waiting.
    pub(crate) fn queue_event(&self, event: Arc<PendingEvent>) {
        if let Some(worker) = &self.event_worker
            && let Err(mpsc::error::TrySendError::Full(offer)) = worker.queue.try_send(EventOffer {
                pending: event,
                ack: None,
            })
        {
            tracing::warn!(plugin = %self.id, topic = offer.pending.topic(), "event queue full; occurrence dropped");
        }
    }

    /// Offer a durable occurrence using the same mailbox and guest hook.
    pub(crate) async fn deliver_event(
        &self,
        topic: &'static str,
        library: noflex_core::LibraryId,
        event: event_types::EventEnvelope,
    ) -> EventAttempt {
        let Some(worker) = &self.event_worker else {
            return EventAttempt::Deferred;
        };
        worker
            .deliver(
                Arc::new(PendingEvent::Direct {
                    topic: topic.into(),
                    event,
                    work_scope: tokio::sync::OnceCell::new(),
                }),
                library,
            )
            .await
    }

    /// Drop queued notifications on unload, even if other hooks keep a
    /// reference to this generation while their calls finish.
    fn stop_events(&self) {
        if let Some(worker) = &self.event_worker {
            worker.stop();
        }
    }

    /// Run the plugin's `user-link.link-start()` export: begin a per-user
    /// account-link flow, returning the provider's auth URL + state.
    pub async fn call_link_start(&self, user_id: String) -> LinkStartOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::LinkStart { user_id, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `user-link.link-complete()` export: finish the
    /// link flow from the provider's callback, returning the per-user
    /// secrets the host persists on the plugin's behalf.
    pub async fn call_link_complete(
        &self,
        user_id: String,
        state: String,
        callback_query: String,
    ) -> LinkCompleteOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::LinkComplete {
                user_id,
                state,
                callback_query,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `user-link.unlink()` export, acting for `user_id`:
    /// the user is unlinking, so the plugin abandons their link in progress
    /// and revokes their grant upstream if it can.
    pub async fn call_unlink(&self, user_id: String) -> UnlinkOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Unlink { user_id, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    pub async fn call_external_auth_start(
        &self,
        callback_uri: String,
        state: String,
        pkce_challenge: String,
    ) -> ExternalAuthStartOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::ExternalAuthStart {
                callback_uri,
                state,
                pkce_challenge,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    pub async fn call_external_auth_complete(
        &self,
        callback_uri: String,
        code: String,
        pkce_verifier: String,
    ) -> ExternalAuthCompleteOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::ExternalAuthComplete {
                callback_uri,
                code,
                pkce_verifier,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `embedder.embed()` export. Queued and overlapped
    /// exactly like [`Self::call_search`]. The guest's vectors are checked
    /// against [`Self::embedding`] (one vector per input
    /// text, each of the claimed dimensionality); a mismatch is a host
    /// error, not a plugin error — the guest broke its declared contract.
    pub async fn call_embed(&self, inputs: Vec<EmbedInput>) -> EmbedOutcome {
        self.embed_dispatch(inputs, None).await
    }

    /// Run the same embedder hook with the contract call's deadline and provenance.
    pub(crate) async fn embed_dispatch(
        &self,
        inputs: Vec<EmbedInput>,
        delegation: Option<Delegation>,
    ) -> EmbedOutcome {
        let (respond, answer) = oneshot::channel();
        let inputs_len = inputs.len();
        self.instance.enqueue(
            &self.id,
            HookCall::Embed {
                inputs,
                delegation,
                respond,
            },
        )?;
        let outcome = answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?;
        // A model being measured claims no dimensions yet.
        if let (Ok(Ok(vectors)), Some(claim)) = (&outcome, &self.embedding)
            && claim.dimensions > 0
        {
            validate_embed_result(claim, inputs_len, vectors)?;
        }
        outcome
    }

    /// Run the plugin's `map-tiles.fetch()` export for one map path.
    pub async fn call_map_fetch(&self, path: String) -> MapFetchOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::MapFetch { path, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `music-planner.plan()` export.
    pub async fn call_music_plan(
        &self,
        request: music_planner_exports::PlanRequest,
    ) -> MusicPlanOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::MusicPlan { request, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `api-mount.handle()` export, acting for `user`.
    pub(crate) async fn call_api_mount(
        &self,
        request: api_mount_exports::Request,
        user: Option<noflex_core::UserId>,
    ) -> ApiMountOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::ApiMount {
                request,
                user,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// The plugin's map style path and attribution.
    pub async fn call_map_info(&self) -> MapInfoOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::MapInfo { respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `ratings.fetch()` export for the `kind` work `ids`
    /// name.
    pub async fn call_ratings(
        &self,
        ids: Vec<ratings_types::ExternalId>,
        kind: ratings_types::WorkKind,
    ) -> RatingsOutcome {
        self.ratings_dispatch(ids, kind, None).await
    }

    /// Run the same ratings hook with the contract call's deadline and provenance.
    pub(crate) async fn ratings_dispatch(
        &self,
        ids: Vec<ratings_types::ExternalId>,
        kind: ratings_types::WorkKind,
        delegation: Option<Delegation>,
    ) -> RatingsOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::Ratings {
                ids,
                kind,
                delegation,
                respond,
            },
        )?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Ask every task loop to drop `user`'s chain. Each receiver answers
    /// once its loop has, which is never while a run for `user` is in
    /// flight; it errors instead if the loop is gone.
    pub(crate) fn cancel_user_tasks(
        &self,
        user: noflex_core::UserId,
    ) -> Vec<oneshot::Receiver<()>> {
        let mut cancels = self.task_cancels.lock().expect("task cancels poisoned");
        self.manifest
            .tasks
            .iter()
            .map(|task| {
                let (ack, done) = oneshot::channel();
                cancels
                    .entry(task.name.clone())
                    .or_default()
                    .push((user, ack));
                done
            })
            .collect()
    }

    /// The cancellations [`Self::cancel_user_tasks`] left for `task`'s loop.
    pub(crate) fn take_task_cancels(&self, task: &str) -> Vec<TaskCancel> {
        self.task_cancels
            .lock()
            .expect("task cancels poisoned")
            .remove(task)
            .unwrap_or_default()
    }

    /// Run the plugin's `segments.fetch` for one edition.
    pub async fn call_segments(
        &self,
        query: hooks_ext::seg::SegmentQuery,
    ) -> hooks_ext::HookOutcome<hooks_ext::seg::SegmentsAnswer> {
        let (respond, rx) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Segments { query, respond })?;
        rx.await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped call", self.id)))?
    }

    /// Run the plugin's `lyrics.fetch` for one track.
    pub async fn call_lyrics(
        &self,
        query: hooks_ext::lyr::LyricsQuery,
    ) -> hooks_ext::HookOutcome<hooks_ext::lyr::LyricsAnswer> {
        let (respond, rx) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Lyrics { query, respond })?;
        rx.await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped call", self.id)))?
    }

    /// Run one `discovery` operation.
    pub async fn call_discovery(
        &self,
        op: hooks_ext::DiscoveryOp,
    ) -> hooks_ext::HookOutcome<hooks_ext::DiscoveryAnswer> {
        let (respond, rx) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::Discovery { op, respond })?;
        rx.await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped call", self.id)))?
    }

    /// Run one `acquisition` operation on the plugin's `connection`.
    pub async fn call_acquisition(
        &self,
        connection: String,
        op: hooks_ext::AcquisitionOp,
    ) -> hooks_ext::HookOutcome<hooks_ext::AcquisitionAnswer> {
        let (respond, rx) = oneshot::channel();
        self.instance.enqueue(
            &self.id,
            HookCall::Acquisition {
                connection,
                op,
                respond,
            },
        )?;
        rx.await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped call", self.id)))?
    }

    /// Run the plugin's `subtitle.search()` export for one file.
    pub async fn call_subtitle_search(
        &self,
        query: subtitle_exports::SubtitleQuery,
    ) -> SubtitleSearchOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::SubtitleSearch { query, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Run the plugin's `subtitle.download()` export and read the subtitle
    /// to the end. A subtitle over the host's cap is
    /// [`HostError::PayloadTooLarge`].
    pub async fn call_subtitle_download(&self, handle: String) -> SubtitleDownloadOutcome {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::SubtitleDownload { handle, respond })?;
        answer
            .await
            .map_err(|_| HostError::Wasm(format!("{}: instance dropped the call", self.id)))?
    }

    /// Queue without waiting. A streaming caller uses this channel for the
    /// final outcome, independently of when it receives the response head.
    pub(crate) fn queue_http_route(
        &self,
        call: RouteCall,
    ) -> Result<oneshot::Receiver<RouteOutcome>, HostError> {
        let (respond, answer) = oneshot::channel();
        self.instance
            .enqueue(&self.id, HookCall::HttpRoute { call, respond })?;
        Ok(answer)
    }

    /// True once the instance channel has closed for good (plugin unloaded
    /// or circuit opened and drained). The scheduler uses this to retire
    /// its per-task loops.
    pub(crate) fn instance_closed(&self) -> bool {
        self.instance.calls.is_closed()
    }

    /// Load a plugin from a `.wasm` component on disk. Extracts the embedded
    /// manifest, validates API compatibility, confirms the file is a
    /// well-formed Wasmtime component, and spawns the plugin's instance task.
    ///
    /// Must be called from within a tokio runtime: instantiation itself
    /// happens on the spawned task. Returns the loaded plugin or a
    /// [`HostError`] explaining why it was rejected — the caller logs a
    /// `LoadFailed` lifecycle event in that case.
    pub fn load(
        engine: &Engine,
        linker: &Linker<PluginCtx>,
        path: &Path,
    ) -> Result<Self, HostError> {
        Self::load_with_context(
            engine,
            linker,
            path,
            String::new(),
            &HostServices::default(),
            &EngineConfig::default(),
        )
    }

    /// Like [`Self::load`], with an explicit per-plugin TOML config blob
    /// (rendered back to the guest through `host-config::read`) and the
    /// [`HostServices`] its host imports are served from.
    pub fn load_with_context(
        engine: &Engine,
        linker: &Linker<PluginCtx>,
        path: &Path,
        config_toml: String,
        services: &HostServices,
        runtime_config: &EngineConfig,
    ) -> Result<Self, HostError> {
        Self::load_binary(
            engine,
            linker,
            PluginBinary::read(path, None)?,
            config_toml,
            services,
            runtime_config,
        )
    }

    /// Compile an inspected binary and spawn its instance without reopening the path.
    pub(crate) fn load_binary(
        engine: &Engine,
        linker: &Linker<PluginCtx>,
        binary: PluginBinary<'_>,
        config_toml: String,
        services: &HostServices,
        runtime_config: &EngineConfig,
    ) -> Result<Self, HostError> {
        let PluginBinary {
            path,
            bytes,
            binary_sha256,
            manifest,
        } = binary;
        // Version first: an old plugin should fail with a clear mismatch,
        // not with whichever contract rule its stale manifest trips.
        manifest.check_api_compat(path)?;
        manifest.check_contract(path)?;
        manifest.check_tasks(path)?;
        manifest.check_embedding(path)?;
        manifest.check_events(path)?;
        manifest.check_enrich(path)?;
        if manifest.http_egress_hosts.iter().any(|h| h == "*") {
            tracing::warn!(
                plugin = %manifest.plugin_id,
                "plugin requests unrestricted HTTP egress (`*` in http_egress_hosts)"
            );
        }

        let component = Component::from_binary(engine, &bytes)
            .map_err(|e| HostError::Wasm(format!("loading component {}: {e}", path.display())))?;

        let mut http_routes = manifest.compile_routes(path)?;
        let exported_hooks = detect_exported_hooks(&component, &manifest);
        let per_user = providers::per_user_authority(&manifest);
        if per_user
            && (exported_hooks.contains(&HookKind::ProviderOperations)
                || exported_hooks.contains(&HookKind::AnalysisProvider)
                || manifest
                    .routes
                    .iter()
                    .any(|route| route.public && !route.per_user))
        {
            return Err(HostError::Manifest {
                path: path.to_path_buf(),
                reason: "a plugin holding users' secrets, storage or watch state can't also \
                         export provider operations, analysis or public routes other than \
                         per-user ones"
                    .into(),
            });
        }
        let standard_ratings = exported_hooks.contains(&HookKind::Ratings) && !per_user;
        let standard_embeddings = exported_hooks.contains(&HookKind::Embedder) && !per_user;
        if exported_hooks.contains(&HookKind::ProviderOperations) {
            let pre = linker.instantiate_pre(&component).map_err(|e| {
                HostError::Wasm(format!("linking provider {}: {e}", path.display()))
            })?;
            ProviderPluginPre::new(pre).map_err(|_| HostError::HookNotExported {
                id: manifest.plugin_id.clone(),
                hook: HookKind::ProviderOperations.as_str(),
            })?;
        }
        let activation = crate::activation::Activation::default();
        let providers = services.providers.generation(activation.clone());
        http_routes.bind(activation.clone());
        let id = PluginId(manifest.plugin_id.clone());
        validate_declared_hooks(
            &component_export_names(&component),
            &exported_hooks,
            path,
            &id,
        )?;

        if exported_hooks.contains(&HookKind::AnalysisProvider) {
            analysis::validate_component(&component, linker, &id)?;
        }
        if exported_hooks.contains(&HookKind::HttpRoutes) {
            http_routes::validate_component(&component, linker, &id)?;
        }

        // A custom model only reaches a plugin that said it can run one.
        let custom_model = manifest
            .embedding
            .as_ref()
            .filter(|claim| claim.custom_models)
            .and_then(|_| crate::local_model::ConfigTable::from_config(&config_toml));
        let embedding = match &custom_model {
            Some(model) => Some(model.claim()),
            None => manifest.embedding.clone(),
        };
        let embedding_pooling = custom_model
            .as_ref()
            .map(crate::local_model::ConfigTable::pooling)
            .unwrap_or_default();

        let memory = Arc::new(MemoryGauge::default());
        let limits = PluginLimits::from_mb(
            manifest
                .memory_limit_mb
                .unwrap_or(runtime_config.default_memory_limit_mb),
        );
        let memory_limit_bytes = limits.max_memory_bytes;
        let media = services.media.clone().map(|service| {
            crate::media::MediaAccess::new(
                service,
                activation.clone(),
                Arc::clone(&services.grants),
            )
        });
        let music = services
            .music
            .clone()
            .map(|service| crate::music::MusicAccess::new(service, activation.clone()));
        let parts = PluginCtxParts {
            music,
            plugin_id: id.clone(),
            activation: activation.clone(),
            config_toml: config_toml.clone(),
            declared_secrets: manifest.secrets_read.clone(),
            declared_user_secrets: manifest.user_secrets_read.clone(),
            declared_user_secrets_write: manifest.user_secrets_write.clone(),
            declared_capabilities: manifest.capabilities.clone(),
            declared_tasks: manifest
                .tasks
                .iter()
                .map(|task| task.name.clone())
                .collect(),
            http_egress_hosts: manifest.http_egress_hosts.clone(),
            storage: services.storage.clone(),
            media: media.clone(),
            analysis: services.analysis.clone(),
            assets: services.assets.clone(),
            models_dir: services.models_dir.clone(),
            embedding_pooling,
            inference: runtime_config.inference.clone(),
            inference_needs: manifest.inference.needs(),
            inference_workload: match embedding.as_ref().map(|claim| claim.purpose) {
                Some(crate::EmbeddingPurpose::Photos) => crate::PHOTO_SEARCH_WORKLOAD,
                Some(crate::EmbeddingPurpose::Music) => crate::MUSIC_SEARCH_WORKLOAD,
                _ => crate::SEARCH_WORKLOAD,
            },
            limits,
            memory: Arc::clone(&memory),
            pressure: runtime_config.pressure.clone(),
            reclaim_idle: runtime_config.reclaim_idle,
            reclaim: Arc::default(),
            tag_namespaces: manifest.tag_namespaces.clone(),
            events: services.events.clone(),
            event_publications: manifest.event_publications.clone().into(),
            publication_rate: Arc::default(),
            providers: providers.clone(),
        };
        let deadlines = Deadlines::build(&manifest, runtime_config);
        let health = Arc::new(RwLock::new(PluginHealth::from_manifest(&manifest)));
        let instance = PluginInstance::spawn(
            engine,
            linker,
            component.clone(),
            parts,
            deadlines,
            Arc::clone(&health),
        );

        let event_worker = (exported_hooks.contains(&HookKind::EventConsumer)
            && manifest.has_event_subscriptions())
        .then(|| {
            EventWorker::spawn(
                id.clone(),
                instance.clone(),
                services.storage.clone(),
                manifest.event_subscriptions.clone(),
                manifest.event_batching,
            )
        });

        Ok(LoadedPlugin {
            providers,
            standard_ratings,
            standard_embeddings,
            id,
            manifest,
            path: path.to_path_buf(),
            binary_sha256,
            exported_hooks,
            component,
            config_toml,
            embedding,
            health,
            task_cancels: std::sync::Mutex::default(),
            memory,
            memory_limit_bytes,
            activation,
            http_routes,
            api_slots: Arc::new(tokio::sync::Semaphore::new(
                crate::api_mount::CONCURRENT_REQUESTS,
            )),
            instance,
            event_worker,
        })
    }

    /// This generation's authority, revoked when it's retired.
    pub(crate) fn activation(&self) -> crate::activation::Activation {
        self.activation.clone()
    }

    /// Retire this generation: revoke every capability it holds, stop its
    /// routes and drop its queued events, even if a caller still holds it.
    pub(crate) fn retire(&self) {
        self.activation.retire();
        self.stop_events();
    }

    /// Returns true if this plugin exports the given hook.
    pub fn exports(&self, hook: HookKind) -> bool {
        self.exported_hooks.contains(&hook)
    }
}

/// One on-disk read, with the manifest and digest bound to the bytes to compile.
pub(crate) struct PluginBinary<'a> {
    path: &'a Path,
    bytes: Vec<u8>,
    binary_sha256: String,
    manifest: PluginManifest,
}

impl<'a> PluginBinary<'a> {
    /// Refuse changed bytes before parsing when the caller already inspected a
    /// binary at this path and derived config from its manifest.
    pub(crate) fn read(path: &'a Path, expected_sha256: Option<&str>) -> Result<Self, HostError> {
        let bytes = std::fs::read(path)?;
        let binary_sha256 = binary_sha256(&bytes);
        if expected_sha256.is_some_and(|expected| expected != binary_sha256.as_str()) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "plugin binary at {} changed since inspection",
                    path.display()
                ),
            )
            .into());
        }
        let manifest = extract_manifest(&bytes, path)?;
        Ok(Self {
            path,
            bytes,
            binary_sha256,
            manifest,
        })
    }

    /// The source path, for diagnostics only; it may no longer hold these bytes.
    pub(crate) fn path(&self) -> &Path {
        self.path
    }

    /// The manifest extracted from these exact bytes.
    pub(crate) fn manifest(&self) -> &PluginManifest {
        &self.manifest
    }
}

/// What a loaded plugin's host imports are served from. Every part is
/// optional for minimal embeds and tests: without storage, `host-library`
/// misses and the write imports are unavailable.
#[derive(Clone, Default)]
pub struct HostServices {
    /// Live registry access for provider imports; a minimal load routes nothing.
    pub(crate) providers: crate::providers::ProviderHost,
    /// Backs `host-library`, the write imports and background-task state.
    pub storage: Option<Arc<dyn noflex_storage::Storage>>,
    /// The server's confined media service, if installed.
    pub media: Option<Arc<dyn crate::media::MediaService>>,
    /// The server's music library behind `host-music`, if installed.
    pub music: Option<Arc<dyn crate::music::MusicService>>,
    /// Durable media analysis queue, absent in minimal embeds.
    pub analysis: Option<Arc<analysis::AnalysisService>>,
    /// Where asset names under `models/` resolve: administrators' own models.
    pub models_dir: Option<PathBuf>,
    /// Where `host-assets` and `host-inference` find files; `None` disables them.
    pub assets: Option<crate::Assets>,
    /// Where the plugin's library writes are announced.
    pub events: Option<noflex_core::DomainEventBus>,
    /// What administrators granted plugins, checked live.
    pub(crate) grants: Arc<crate::PluginGrants>,
}

/// Per-call wall-clock deadlines, one per hook. Measured from when the
/// instance starts the call, so time spent queued does not count.
#[derive(Debug, Clone)]
struct Deadlines {
    default: Duration,
    per_hook: BTreeMap<HookKind, Duration>,
}

impl Deadlines {
    /// The engine default for every hook, overridden per hook by the
    /// manifest's `[deadlines_secs]`. An override applies to its own hook
    /// only.
    fn build(manifest: &PluginManifest, runtime_config: &EngineConfig) -> Self {
        let per_hook = manifest
            .deadlines_secs
            .iter()
            .filter_map(|(name, seconds)| {
                HookKind::parse(name).map(|hook| (hook, Duration::from_secs(u64::from(*seconds))))
            })
            .collect();
        Self {
            default: Duration::from_secs(u64::from(runtime_config.default_epoch_deadline_secs)),
            per_hook,
        }
    }

    fn for_hook(&self, hook: HookKind) -> Duration {
        self.per_hook.get(&hook).copied().unwrap_or(self.default)
    }
}

/// Check one `embed` result against the manifest's `[embedding]` claim:
/// one vector per input text, every vector exactly the claimed
/// dimensionality. Pure so it is unit-testable without a live instance.
fn validate_embed_result(
    claim: &EmbeddingClaim,
    texts_len: usize,
    vectors: &[Vec<f32>],
) -> Result<(), HostError> {
    if vectors.len() != texts_len {
        return Err(HostError::Wasm(format!(
            "embedder returned {} vectors for {texts_len} texts",
            vectors.len()
        )));
    }
    let want = claim.dimensions as usize;
    if let Some(v) = vectors.iter().find(|v| v.len() != want) {
        return Err(HostError::Wasm(format!(
            "embedder returned a {}-dimensional vector; manifest claims {want}",
            v.len()
        )));
    }
    Ok(())
}

/// Find the `noflex:manifest` custom section in a wasm component binary and
/// parse it. Returns [`HostError::ManifestMissing`] if absent.
///
/// Scans the component binary for a custom section named `noflex:manifest`.
/// The Wasmtime component-section walker handles this without a dedicated
/// parser crate.
pub(crate) fn extract_manifest(bytes: &[u8], path: &Path) -> Result<PluginManifest, HostError> {
    let section = find_custom_section(bytes, "noflex:manifest");
    let payload = section.ok_or_else(|| HostError::ManifestMissing {
        path: path.to_path_buf(),
    })?;
    PluginManifest::from_bytes(payload).map_err(|e| HostError::Manifest {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })
}

/// Scan a WebAssembly Component / Module binary for a custom section
/// with the given name and return its payload bytes.
///
/// Walks the section table. When a component's "core module" subsection
/// is encountered, recurses one level to also scan the embedded module's
/// custom sections — this is where Rust's `#[link_section]` items
/// actually land when a plugin is compiled with wit-bindgen + wasm32-wasip3.
///
/// Component preamble:
///   00 61 73 6d                  -- magic "\0asm"
///   0d 00 01 00                  -- component layer version
/// Sections: <id:u8> <size:LEB128> <payload>.
/// Custom section payload: <name-len:LEB128> <name:utf-8> <data>.
/// Core-module section (id 1 in components): an embedded core wasm module.
fn find_custom_section<'a>(bytes: &'a [u8], target_name: &str) -> Option<&'a [u8]> {
    if bytes.len() < 8 || &bytes[0..4] != b"\0asm" {
        return None;
    }
    // version word at bytes[4..8]: 0x0001_000d for the component layer,
    // 0x0000_0001 for a plain core module. Treat them uniformly — the
    // section layout starts at byte 8 in both.
    let is_component = bytes.len() >= 8 && bytes[6] == 0x01 && bytes[7] == 0x00;
    let mut cursor = 8usize;

    while cursor < bytes.len() {
        let id = bytes[cursor];
        cursor += 1;
        let (size, n) = read_leb128_u32(&bytes[cursor..])?;
        cursor += n;
        let section_end = cursor.checked_add(size as usize)?;
        if section_end > bytes.len() {
            return None;
        }
        if id == 0 {
            if let Some(payload) = match_custom_section(&bytes[cursor..section_end], target_name) {
                return Some(payload);
            }
        } else if is_component && id == 1 {
            // Component "core module" subsection: the nested module bytes.
            // Recurse into it so we also see `#[link_section]`-emitted
            // custom sections that the linker placed there.
            if let Some(payload) = find_custom_section(&bytes[cursor..section_end], target_name) {
                return Some(payload);
            }
        }
        cursor = section_end;
    }
    None
}

/// Given a custom section's payload (everything *after* the section header),
/// return the data slice if its name matches.
fn match_custom_section<'a>(payload: &'a [u8], target_name: &str) -> Option<&'a [u8]> {
    let (name_len, name_n) = read_leb128_u32(payload)?;
    let name_end = name_n.checked_add(name_len as usize)?;
    if name_end > payload.len() {
        return None;
    }
    let name = std::str::from_utf8(&payload[name_n..name_end]).ok()?;
    if name == target_name {
        Some(&payload[name_end..])
    } else {
        None
    }
}

/// LEB128-decode a u32 from the front of `bytes`. Returns the value and the
/// number of bytes consumed, or `None` if malformed / too large.
fn read_leb128_u32(bytes: &[u8]) -> Option<(u32, usize)> {
    let mut result: u32 = 0;
    let mut shift: u32 = 0;
    for (i, &b) in bytes.iter().enumerate().take(5) {
        let v = (b & 0x7f) as u32;
        result |= v.checked_shl(shift)?;
        if b & 0x80 == 0 {
            return Some((result, i + 1));
        }
        shift += 7;
    }
    None
}

pub(crate) fn binary_sha256(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_encode(&hasher.finalize())
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(HEX[(b >> 4) as usize] as char);
        s.push(HEX[(b & 0x0f) as usize] as char);
    }
    s
}

/// Returns recognized hooks from the manifest, plus [`HookKind::Background`]
/// whenever `[[tasks]]` are registered (the export is mandatory on every
/// world, so a task-bearing plugin always provides it). Claims only —
/// [`validate_declared_hooks`] cross-checks them against the component's
/// actual exports before the plugin is accepted.
fn detect_exported_hooks(_component: &Component, manifest: &PluginManifest) -> Vec<HookKind> {
    let mut hooks: Vec<HookKind> = manifest
        .hooks
        .iter()
        .filter_map(|h| HookKind::parse(h))
        .collect();
    if !manifest.tasks.is_empty() && !hooks.contains(&HookKind::Background) {
        hooks.push(HookKind::Background);
    }
    if !manifest.routes.is_empty() && !hooks.contains(&HookKind::HttpRoutes) {
        hooks.push(HookKind::HttpRoutes);
    }
    hooks
}

/// The component's export names as strings (e.g.
/// `noflex:plugin/metadata@0.1.0`). Gathered once at load time so
/// validation never instantiates.
fn component_export_names(component: &Component) -> Vec<String> {
    component
        .component_type()
        .exports(component.engine())
        .map(|(name, _)| name.to_string())
        .collect()
}

/// Cross-check the manifest's hook claims against the component's actual
/// exports. A plugin that claims a hook it doesn't export would silently
/// never serve that hook (or trap at bind time), so the mismatch is a
/// load-time rejection naming the missing export. A manifest with no
/// recognized hooks at all is rejected outright — there is nothing to
/// dispatch to.
fn validate_declared_hooks(
    export_names: &[String],
    hooks: &[HookKind],
    path: &Path,
    plugin_id: &PluginId,
) -> Result<(), HostError> {
    if hooks.is_empty() {
        return Err(HostError::Manifest {
            path: path.to_path_buf(),
            reason: "manifest declares no recognized hooks".into(),
        });
    }
    for hook in hooks {
        let exported = export_names.iter().any(|name| {
            if *hook == HookKind::HttpRoutes {
                return name == "noflex:plugin/http-routes@0.1.0";
            }
            name.strip_prefix("noflex:plugin/")
                .and_then(|rest| rest.split('@').next())
                == Some(hook.as_str())
        });
        if !exported {
            return Err(HostError::HookNotExported {
                id: plugin_id.0.clone(),
                hook: hook.as_str(),
            });
        }
    }
    Ok(())
}

impl PluginInstance {
    /// Spawn the plugin's instance task: it owns the one `Store<PluginCtx>`,
    /// instantiates the component, and serves hook calls from the channel
    /// inside a single `Store::run_concurrent` scope for the store's whole
    /// lifetime. One scope is what lets N hook calls overlap on the one
    /// guest instance — `call_concurrent` may only run inside it.
    ///
    /// Any trap recycles the instance (fresh store + instantiate,
    /// exponential backoff); [`MAX_CONSECUTIVE_TRAPS`] traps in a row open
    /// the circuit breaker and every queued call fails with the circuit
    /// error until the plugin is reloaded.
    fn spawn(
        engine: &Engine,
        linker: &Linker<PluginCtx>,
        component: Component,
        parts: PluginCtxParts,
        deadlines: Deadlines,
        health: Arc<RwLock<PluginHealth>>,
    ) -> Self {
        let (tx, rx) = mpsc::channel(CALL_QUEUE_CAPACITY);
        let engine = engine.clone();
        let linker = linker.clone();
        let reclaim = Arc::clone(&parts.reclaim);
        tokio::spawn(run_instance(
            engine, linker, component, parts, deadlines, rx, health,
        ));
        PluginInstance { calls: tx, reclaim }
    }
}

/// Why one instance lifetime ended: the call channel closed for good
/// (clean drain on unload), a trap/event-loop failure forced a recycle, or
/// the host asked an idle instance to give its memory back.
enum ServeEnd {
    ChannelClosed,
    Trap(String),
    Reclaimed,
}

/// Body of the instance task. Runs until the call channel closes (all
/// [`LoadedPlugin`] handles dropped) and in-flight calls have drained.
///
/// Traps are assumed to poison guest state, so any trap — including an
/// instantiation failure — tears the store down and re-instantiates with
/// exponential backoff instead of letting later calls observe a corrupted
/// instance. The backoff resets whenever an instance served at least one
/// call successfully, so a mostly-healthy plugin isn't ratcheted into the
/// circuit breaker by rare traps spread over its lifetime.
async fn run_instance(
    engine: Engine,
    linker: Linker<PluginCtx>,
    component: Component,
    parts: PluginCtxParts,
    deadlines: Deadlines,
    mut rx: mpsc::Receiver<HookCall>,
    health: Arc<RwLock<PluginHealth>>,
) {
    let plugin_id = parts.plugin_id.clone();
    let mut consecutive_traps = 0u32;
    let mut backoff = RECYCLE_BACKOFF_INITIAL;
    loop {
        let grown = parts.memory.grown();
        let (end, served_ok) =
            serve_instance(&engine, &linker, &component, &parts, &deadlines, &mut rx).await;
        let msg = match end {
            ServeEnd::ChannelClosed => return,
            ServeEnd::Trap(msg) => msg,
            ServeEnd::Reclaimed => {
                health.write().expect("health lock poisoned").reclaims += 1;
                tracing::info!(
                    plugin = %plugin_id,
                    grown_bytes = grown,
                    "idle plugin instance recycled to give memory back"
                );
                continue;
            }
        };
        if served_ok > 0 {
            consecutive_traps = 0;
            backoff = RECYCLE_BACKOFF_INITIAL;
        }
        consecutive_traps += 1;
        let circuit = consecutive_traps >= MAX_CONSECUTIVE_TRAPS;
        {
            let mut h = health.write().expect("health lock poisoned");
            h.instance_restarts += 1;
            h.last_trap = Some(msg.clone());
            h.circuit_open = circuit;
        }
        if circuit {
            tracing::error!(
                plugin = %plugin_id,
                traps = consecutive_traps,
                "plugin instance disabled after repeated traps; reload to recover"
            );
            let reason = format!(
                "{plugin_id}: instance disabled after {consecutive_traps} consecutive traps"
            );
            while let Some(call) = rx.recv().await {
                call.fail(&reason);
            }
            return;
        }
        tracing::warn!(
            plugin = %plugin_id,
            error = %msg,
            attempt = consecutive_traps,
            backoff_ms = backoff.as_millis() as u64,
            "plugin instance trapped; recycling"
        );
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(RECYCLE_BACKOFF_MAX);
    }
}

/// One instance lifetime: build a fresh store, instantiate, and serve the
/// call channel until it closes or a trap ends the instance. Returns the
/// ending reason plus how many calls completed (any result, including a
/// plugin-error — what matters is the store survived to answer), which the
/// supervisor uses to reset its backoff.
async fn serve_instance(
    engine: &Engine,
    linker: &Linker<PluginCtx>,
    component: &Component,
    parts: &PluginCtxParts,
    deadlines: &Deadlines,
    rx: &mut mpsc::Receiver<HookCall>,
) -> (ServeEnd, u64) {
    let plugin_id = parts.plugin_id.clone();
    let mut store: Store<PluginCtx> = Store::new(engine, parts.build());
    store.limiter(|ctx| &mut ctx.limits);
    // The epoch deadline belongs to the store, which outlives any one call,
    // so it is re-armed every tick rather than set once: the callback traps
    // only when the call executing right now is past its own deadline, and
    // otherwise yields to the executor. A call that overruns while parked
    // (awaiting a host import) is caught by `CallEnv::track`'s timer.
    store.task_group_hook(store.data().calls.hook());
    store.epoch_deadline_callback(|store| {
        Ok(if store.data().calls.current_overdue() {
            UpdateDeadline::Interrupt
        } else {
            UpdateDeadline::Yield(1)
        })
    });
    store.set_epoch_deadline(1);

    // A plugin may export any subset of hooks: bind each world with
    // `.ok()` and let binding success be the source of truth for what
    // the instance can serve. A component binding to nothing exports no
    // recognized hook — an instantiate failure, not a trap-recyclable
    // plugin.
    let bindings = async {
        let instance = linker.instantiate_async(&mut store, component).await?;
        let hooks = BoundHooks {
            metadata: MetadataPlugin::new(&mut store, &instance).ok(),
            image: ImagePlugin::new(&mut store, &instance).ok(),
            providers: ProviderPlugin::new(&mut store, &instance).ok(),
            analysis: AnalysisPlugin::new(&mut store, &instance).ok(),
            event_consumer: EventConsumerPlugin::new(&mut store, &instance).ok(),
            user_link: UserLinkPlugin::new(&mut store, &instance).ok(),
            external_auth: ExternalAuthPlugin::new(&mut store, &instance).ok(),
            embedder: EmbedderPluginBinding::new(&mut store, &instance).ok(),
            ratings: RatingsPlugin::new(&mut store, &instance).ok(),
            map_tiles: MapTilesPlugin::new(&mut store, &instance).ok(),
            music_planner: MusicPlannerPlugin::new(&mut store, &instance).ok(),
            api_mount: ApiMountPlugin::new(&mut store, &instance).ok(),
            subtitle: SubtitlePlugin::new(&mut store, &instance).ok(),
            http_routes: HttpRoutesPlugin::new(&mut store, &instance).ok(),
            segments: hooks_ext::SegmentsPlugin::new(&mut store, &instance).ok(),
            lyrics: hooks_ext::LyricsPlugin::new(&mut store, &instance).ok(),
            discovery: hooks_ext::DiscoveryPlugin::new(&mut store, &instance).ok(),
            acquisition: hooks_ext::AcquisitionPlugin::new(&mut store, &instance).ok(),
        };
        Ok::<_, wasmtime::Error>(hooks)
    }
    .await;
    let hooks = match bindings {
        Ok(h) if h.any_bound() => h,
        Ok(_) => {
            return (
                ServeEnd::Trap(format!(
                    "instantiate {plugin_id}: component exports no recognized hook"
                )),
                0,
            );
        }
        Err(e) => return (ServeEnd::Trap(format!("instantiate {plugin_id}: {e}")), 0),
    };
    parts.memory.mark_baseline();

    // Shared with every in-flight call future: the first dispatch-level
    // failure (trap, deadline overrun, event-loop error) wins and ends the
    // instance; every answered call bumps `served_ok`.
    let served_ok = Arc::new(AtomicU64::new(0));
    let trap = Arc::new(std::sync::Mutex::<Option<String>>::new(None));
    let env = CallEnv {
        plugin_id: plugin_id.clone(),
        deadlines: deadlines.clone(),
        calls: store.data().calls.clone(),
        trap: Arc::clone(&trap),
        served_ok: Arc::clone(&served_ok),
    };

    let event_loop_plugin_id = plugin_id.clone();
    let pressure = parts.pressure.clone();
    let reclaim_idle = parts.reclaim_idle;
    let reclaim = &parts.reclaim;
    let result = store
        .run_concurrent(async move |accessor: &Accessor<PluginCtx>| {
            let env = &env;
            let hooks = &hooks;
            let mut inflight: Inflight<'_> = futures::stream::FuturesUnordered::new();
            let mut open = true;
            let mut last_active = tokio::time::Instant::now();
            while open || !inflight.is_empty() {
                if env.trapped() {
                    break;
                }
                // Stop draining the queue while the in-flight set is full:
                // the bounded channel then fills and `enqueue` answers
                // `Overloaded`, which is the backpressure callers see.
                let cap = if pressure.level(Resource::Memory) == Level::Critical {
                    MAX_INFLIGHT_CALLS_MEMORY_CRITICAL
                } else {
                    MAX_INFLIGHT_CALLS
                };
                let accepting = open && inflight.len() < cap;
                tokio::select! {
                    msg = rx.recv(), if accepting => match msg {
                        Some(call) if call.is_cancelled() => {}
                        Some(call) => {
                            last_active = tokio::time::Instant::now();
                            dispatch_call(env, &mut inflight, accessor, hooks, call);
                        }
                        None => open = false,
                    },
                    Some(()) = inflight.next(), if !inflight.is_empty() => {
                        last_active = tokio::time::Instant::now();
                    }
                    () = reclaim.notified(), if open => {
                        // Only an instance with nothing to do, for a while, is
                        // worth rebuilding; otherwise the request lapses.
                        if inflight.is_empty() && rx.is_empty() && last_active.elapsed() >= reclaim_idle {
                            return true;
                        }
                    }
                }
            }
            false
        })
        .await;

    let trapped = trap.lock().expect("trap flag poisoned").take();
    let served = served_ok.load(Ordering::Relaxed);
    let end = match (trapped, result) {
        (Some(m), _) => ServeEnd::Trap(m),
        (None, Err(e)) => ServeEnd::Trap(format!(
            "{event_loop_plugin_id}: instance event loop failed: {e}"
        )),
        (None, Ok(true)) => ServeEnd::Reclaimed,
        (None, Ok(false)) => ServeEnd::ChannelClosed,
    };
    (end, served)
}

/// Record one completed dispatch: any answered call proves the store is
/// healthy; the first dispatch-level error flags the instance for
/// recycling. In-flight calls racing the trap still answer their callers
/// before the scope unwinds.
fn note_dispatch<T>(
    result: &Result<T, HostError>,
    trap: &std::sync::Mutex<Option<String>>,
    served_ok: &AtomicU64,
) {
    match result {
        Ok(_) => {
            served_ok.fetch_add(1, Ordering::Relaxed);
        }
        Err(e) => {
            let mut flag = trap.lock().expect("trap flag poisoned");
            if flag.is_none() {
                *flag = Some(e.to_string());
            }
        }
    }
}

/// Answer a caller whose hook the component doesn't export. Same
/// message shape the image arm has always used.
fn missing_export<T>(respond: oneshot::Sender<Result<T, HostError>>, hook: &'static str) {
    let _ = respond.send(Err(HostError::Wasm(format!(
        "plugin does not export the {hook} hook"
    ))));
}

/// In-flight call futures of one instance lifetime; they borrow the scope's
/// accessor, bound hooks, and [`CallEnv`].
type Inflight<'a> =
    futures::stream::FuturesUnordered<Pin<Box<dyn Future<Output = ()> + Send + 'a>>>;

/// State shared by every in-flight call of one instance lifetime.
struct CallEnv {
    plugin_id: PluginId,
    deadlines: Deadlines,
    calls: CallTable,
    trap: Arc<std::sync::Mutex<Option<String>>>,
    served_ok: Arc<AtomicU64>,
}

impl CallEnv {
    fn trapped(&self) -> bool {
        self.trap
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some()
    }

    /// Track the call `start` builds under `hook`'s deadline and answer
    /// `respond` with its outcome. `start` receives the deadline so the call
    /// registers it with the store's [`CallTable`], where the epoch
    /// callback interrupts the call if it is still executing past it; a
    /// call parked past it (awaiting an import) is cut off by the timer
    /// here. Either way the caller sees `DeadlineExceeded` and the instance
    /// recycles: the component model cannot cancel a single task short of
    /// dropping the store, so an overrunning task would otherwise run on.
    fn track<'a, T, F, Fut>(
        &'a self,
        inflight: &mut Inflight<'a>,
        hook: HookKind,
        respond: oneshot::Sender<Result<T, HostError>>,
        start: F,
    ) where
        T: Send + 'a,
        F: FnOnce(Instant) -> Fut,
        Fut: Future<Output = Result<T, HostError>> + Send + 'a,
    {
        self.track_until(inflight, hook, respond, None, start);
    }

    /// For ingress, time already spent on the HTTP body or in the queue also
    /// counts against the absolute deadline.
    fn track_until<'a, T, F, Fut>(
        &'a self,
        inflight: &mut Inflight<'a>,
        hook: HookKind,
        respond: oneshot::Sender<Result<T, HostError>>,
        latest: Option<Instant>,
        start: F,
    ) where
        T: Send + 'a,
        F: FnOnce(Instant) -> Fut,
        Fut: Future<Output = Result<T, HostError>> + Send + 'a,
    {
        let now = Instant::now();
        let mut deadline = now + self.deadlines.for_hook(hook);
        if let Some(latest) = latest {
            if latest <= now {
                let _ = respond.send(Err(HostError::DeadlineExceeded {
                    id: self.plugin_id.0.clone(),
                    hook: hook.as_str(),
                    seconds: 0,
                }));
                return;
            }
            deadline = deadline.min(latest);
        }
        let budget = deadline - now;
        let call = start(deadline);
        // Answers from `Drop` too: the epoch callback's interrupt trap ends
        // the whole instance scope, dropping this future unanswered.
        let answer = Answer {
            respond: Some(respond),
            plugin_id: self.plugin_id.clone(),
            hook,
            budget,
            deadline,
        };
        inflight.push(Box::pin(async move {
            let outcome =
                tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), call).await;
            let result = match outcome {
                Ok(Ok(value)) => Ok(value),
                Ok(Err(e)) if Instant::now() < deadline => Err(e),
                _ => Err(answer.overrun()),
            };
            note_dispatch(&result, &self.trap, &self.served_ok);
            answer.send(result);
        }));
    }
}

/// The caller's response channel for one tracked call. Exactly one answer
/// is sent: the call's outcome, or — if the instance stops first — the
/// deadline overrun when the call was overdue, else an instance-stopped
/// error.
struct Answer<T> {
    respond: Option<oneshot::Sender<Result<T, HostError>>>,
    plugin_id: PluginId,
    hook: HookKind,
    budget: Duration,
    deadline: Instant,
}

impl<T> Answer<T> {
    fn overrun(&self) -> HostError {
        HostError::DeadlineExceeded {
            id: self.plugin_id.0.clone(),
            hook: self.hook.as_str(),
            seconds: self.budget.as_secs(),
        }
    }

    fn send(mut self, result: Result<T, HostError>) {
        if let Some(respond) = self.respond.take() {
            let _ = respond.send(result);
        }
    }
}

impl<T> Drop for Answer<T> {
    fn drop(&mut self) {
        if let Some(respond) = self.respond.take() {
            let error = if Instant::now() >= self.deadline {
                self.overrun()
            } else {
                HostError::Wasm(format!(
                    "{}: instance stopped before answering",
                    self.plugin_id
                ))
            };
            let _ = respond.send(Err(error));
        }
    }
}

/// Start one export call acting for `user` and await its result. The
/// call is registered in `calls` (principal + deadline) before the guest
/// task first runs and unregistered when this future completes or is
/// dropped.
pub(crate) async fn invoke<P, R>(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    func: TypedFunc<P, R>,
    params: P,
    user: Option<noflex_core::UserId>,
    what: &'static str,
) -> Result<R, HostError>
where
    P: ComponentNamedList + Lower + Send + Sync + 'static,
    R: ComponentNamedList + Lift + Send + Sync + 'static,
{
    invoke_with_scope(
        accessor,
        calls,
        deadline,
        func,
        params,
        Invocation {
            user,
            what,
            timer_publication: false,
            origin: ProviderOrigin::Hook,
            delegation: None,
        },
    )
    .await
}

struct Invocation {
    user: Option<noflex_core::UserId>,
    what: &'static str,
    timer_publication: bool,
    origin: ProviderOrigin,
    delegation: Option<providers::ProviderTrace>,
}

async fn invoke_with_scope<P, R>(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    func: TypedFunc<P, R>,
    params: P,
    Invocation {
        user,
        what,
        timer_publication,
        origin,
        delegation,
    }: Invocation,
) -> Result<R, HostError>
where
    P: ComponentNamedList + Lower + Send + Sync + 'static,
    R: ComponentNamedList + Lift + Send + Sync + 'static,
{
    let (call, _registration) = accessor
        .with(|mut access| {
            let call = func.start_call_concurrent(&mut access, params)?;
            let registration = if let Some(trace) = delegation {
                calls.register_provider(call.group(), deadline, trace)
            } else if timer_publication {
                calls.register_event_timer(call.group(), deadline)
            } else {
                calls.register_root(call.group(), user, deadline, origin)
            };
            Ok::<_, wasmtime::Error>((call, registration))
        })
        .map_err(|e| HostError::Wasm(format!("call {what}: {e}")))?;
    func.finish_call_concurrent(accessor, call)
        .await
        .map_err(|e| HostError::Wasm(format!("call {what}: {e}")))
}

async fn invoke_service<P, R>(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    func: TypedFunc<P, R>,
    params: P,
    delegation: Option<Delegation>,
    what: &'static str,
) -> Result<Option<R>, HostError>
where
    P: ComponentNamedList + Lower + Send + Sync + 'static,
    R: ComponentNamedList + Lift + Send + Sync + 'static,
{
    let delegation = match delegation {
        Some(call) if call.is_ready() => Some(call.trace()),
        Some(_) => return Ok(None),
        None => None,
    };
    invoke_with_scope(
        accessor,
        calls,
        deadline,
        func,
        params,
        Invocation {
            user: None,
            what,
            timer_publication: false,
            origin: ProviderOrigin::Hook,
            delegation,
        },
    )
    .await
    .map(Some)
}

async fn run_provider(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    provider: &ProviderPlugin,
    work: ProviderCall,
) -> ProviderOutcome {
    if !work.delegation.is_ready() {
        return Ok(Err(ProviderError::Unavailable));
    }
    let func = provider
        .noflex_plugin_provider_operations()
        .func_handle_operation();
    let trace = work.delegation.trace();
    let (call, _registration) = accessor
        .with(|mut access| {
            let call = func.start_call_concurrent(&mut access, (work.request,))?;
            let registration = calls.register_provider(call.group(), deadline, trace);
            Ok::<_, wasmtime::Error>((call, registration))
        })
        .map_err(|e| HostError::Wasm(format!("start provider operation: {e}")))?;
    let (response,) = func
        .finish_call_concurrent(accessor, call)
        .await
        .map_err(|e| HostError::Wasm(format!("finish provider operation: {e}")))?;
    Ok(match response {
        Ok(answer) => providers::bounded(answer),
        Err(()) => Err(ProviderError::Failed),
    })
}

/// Parse a WIT user id into the principal a user-bound call acts for. An
/// unparseable id binds no one, so per-user imports fail closed.
fn principal_of(user: &str) -> Option<noflex_core::UserId> {
    user.parse::<uuid::Uuid>()
        .ok()
        .map(noflex_core::UserId::from_uuid)
}

/// Route one queued call to its export and track it in `inflight`.
fn dispatch_call<'a>(
    env: &'a CallEnv,
    inflight: &mut Inflight<'a>,
    accessor: &'a Accessor<PluginCtx>,
    hooks: &'a BoundHooks,
    call: HookCall,
) {
    let calls = &env.calls;
    match call {
        HookCall::Search { query, respond } => match &hooks.metadata {
            Some(metadata) => env.track(
                inflight,
                HookKind::Metadata,
                respond,
                move |deadline| async move {
                    let func = metadata.noflex_plugin_metadata().func_search();
                    invoke(accessor, calls, deadline, func, (query,), None, "search")
                        .await
                        .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "metadata"),
        },
        HookCall::Supports { kind, respond } => match &hooks.metadata {
            Some(metadata) => env.track(
                inflight,
                HookKind::Metadata,
                respond,
                move |deadline| async move {
                    let func = metadata.noflex_plugin_metadata().func_supports();
                    invoke(accessor, calls, deadline, func, (kind,), None, "supports")
                        .await
                        .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "metadata"),
        },
        HookCall::Attribution { respond } => match (&hooks.metadata, &hooks.ratings) {
            (Some(metadata), _) => env.track(
                inflight,
                HookKind::Metadata,
                respond,
                move |deadline| async move {
                    let func = metadata.noflex_plugin_metadata().func_attribution();
                    invoke(accessor, calls, deadline, func, (), None, "attribution")
                        .await
                        .map(|(r,)| r)
                },
            ),
            (None, Some(ratings)) => env.track(
                inflight,
                HookKind::Ratings,
                respond,
                move |deadline| async move {
                    let func = ratings.noflex_plugin_ratings().func_attribution();
                    invoke(accessor, calls, deadline, func, (), None, "attribution")
                        .await
                        .map(|(r,)| {
                            r.map(|a| WitProviderAttribution {
                                text: a.text,
                                url: a.url,
                                logo: a.logo,
                            })
                        })
                },
            ),
            (None, None) => missing_export(respond, "metadata"),
        },
        HookCall::FetchMetadata { id, respond } => match &hooks.metadata {
            Some(metadata) => env.track(
                inflight,
                HookKind::Metadata,
                respond,
                move |deadline| async move {
                    let func = metadata.noflex_plugin_metadata().func_fetch();
                    invoke(accessor, calls, deadline, func, (id,), None, "fetch")
                        .await
                        .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "metadata"),
        },
        HookCall::FetchPerson { id, respond } => match &hooks.metadata {
            Some(metadata) => env.track(
                inflight,
                HookKind::Metadata,
                respond,
                move |deadline| async move {
                    let func = metadata.noflex_plugin_metadata().func_fetch_person();
                    invoke(accessor, calls, deadline, func, (id,), None, "fetch-person")
                        .await
                        .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "metadata"),
        },
        HookCall::FetchImage {
            id,
            kind,
            language,
            respond,
        } => match &hooks.image {
            Some(image) => env.track(inflight, HookKind::Image, respond, move |deadline| {
                fetch_image_buffered(
                    accessor,
                    calls,
                    deadline,
                    image,
                    &env.plugin_id,
                    id,
                    kind,
                    language,
                )
            }),
            None => missing_export(respond, "image"),
        },
        HookCall::ListCandidates { id, kind, respond } => match &hooks.image {
            Some(image) => env.track(
                inflight,
                HookKind::Image,
                respond,
                move |deadline| async move {
                    let func = image.noflex_plugin_image().func_list_candidates();
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (id, kind),
                        None,
                        "image.list-candidates",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "image"),
        },
        HookCall::FetchCandidate {
            handle,
            preview,
            respond,
        } => match &hooks.image {
            Some(image) => env.track(inflight, HookKind::Image, respond, move |deadline| {
                fetch_candidate_buffered(
                    accessor,
                    calls,
                    deadline,
                    image,
                    &env.plugin_id,
                    handle,
                    preview,
                )
            }),
            None => missing_export(respond, "image"),
        },
        HookCall::RunTask {
            user,
            timer_publication,
            task,
            cursor,
            payload,
            respond,
        } => env.track(inflight, HookKind::Background, respond, move |deadline| {
            run_task_on(
                accessor,
                calls,
                deadline,
                hooks,
                Invocation {
                    user,
                    what: "run-task",
                    timer_publication,
                    origin: ProviderOrigin::Background,
                    delegation: None,
                },
                task,
                cursor,
                payload,
            )
        }),
        HookCall::Event {
            events,
            principal,
            retired,
            durable,
            respond,
        } => {
            if retired.load(Ordering::Acquire)
                || respond.is_closed()
                || durable.as_ref().is_some_and(DurableEventCall::is_expired)
            {
                return;
            }
            match &hooks.event_consumer {
                Some(consumer) => env.track_until(
                    inflight,
                    HookKind::EventConsumer,
                    respond,
                    durable.as_ref().map(|call| call.deadline.into_std()),
                    move |deadline| async move {
                        if let Some(user) = principal {
                            let storage = accessor.with(|mut access| access.get().storage.clone());
                            let Some(storage) = storage else {
                                return Ok(Ok(EventAttempt::Filtered));
                            };
                            let plugin = &env.plugin_id;
                            // Account links can change while a scrobble is in either queue.
                            match storage.list_user_plugin_secrets(user, &plugin.0).await {
                                Ok(secrets) if secrets.is_empty() => return Ok(Ok(EventAttempt::Filtered)),
                                Ok(_) => {}
                                Err(e) => {
                                    tracing::warn!(%plugin, error = %e, "scrobble: linked-account check failed");
                                    return Ok(Ok(EventAttempt::Filtered));
                                }
                            }
                        }
                        if let Some(library) = durable.as_ref().map(|call| call.library) {
                            // A source can become private after a replay claim leaves storage.
                            let storage = accessor.with(|mut access| access.get().storage.clone());
                            let Some(storage) = storage else {
                                return Ok(Ok(EventAttempt::Deferred));
                            };
                            match storage.get_library(library).await {
                                Ok(Some(library)) if library.kind != noflex_storage::domain::LibraryKind::Photos => {}
                                Ok(_) => return Ok(Ok(EventAttempt::Filtered)),
                                Err(error) => {
                                    tracing::warn!(plugin = %env.plugin_id, %error, "durable event: library scope unavailable");
                                    return Ok(Ok(EventAttempt::Deferred));
                                }
                            }
                            match storage.get_photo_library(library).await {
                                Ok(None) => {}
                                Ok(Some(_)) => return Ok(Ok(EventAttempt::Filtered)),
                                Err(error) => {
                                    tracing::warn!(plugin = %env.plugin_id, %error, "durable event: library scope unavailable");
                                    return Ok(Ok(EventAttempt::Deferred));
                                }
                            }
                        }
                        let func = consumer.noflex_plugin_event_consumer().func_on_event();
                        let origin = ProviderOrigin::Event(match events.as_slice() {
                            [event] => Some(event.id.clone()),
                            _ => None,
                        });
                        if retired.load(Ordering::Acquire)
                            || durable.is_some_and(|call| !call.try_enter(deadline))
                        {
                            return Ok(Ok(EventAttempt::Deferred));
                        }
                        invoke_with_scope(accessor, calls, deadline, func, (events,), Invocation {
                            user: principal, what: "on-event", timer_publication: false,
                            origin, delegation: None,
                        })
                            .await
                            .map(|(r,)| r.map(|()| EventAttempt::Delivered))
                    },
                ),
                None => missing_export(respond, "event-consumer"),
            }
        }
        HookCall::LinkStart { user_id, respond } => match &hooks.user_link {
            Some(user_link) => env.track(
                inflight,
                HookKind::UserLink,
                respond,
                move |deadline| async move {
                    let principal = principal_of(&user_id);
                    let func = user_link.noflex_plugin_user_link().func_link_start();
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (user_id,),
                        principal,
                        "link-start",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "user-link"),
        },
        HookCall::LinkComplete {
            user_id,
            state,
            callback_query,
            respond,
        } => match &hooks.user_link {
            Some(user_link) => env.track(
                inflight,
                HookKind::UserLink,
                respond,
                move |deadline| async move {
                    let principal = principal_of(&user_id);
                    let func = user_link.noflex_plugin_user_link().func_link_complete();
                    let params = (user_id, state, callback_query);
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        params,
                        principal,
                        "link-complete",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "user-link"),
        },
        HookCall::Unlink { user_id, respond } => match &hooks.user_link {
            Some(user_link) => env.track(
                inflight,
                HookKind::UserLink,
                respond,
                move |deadline| async move {
                    let principal = principal_of(&user_id);
                    let func = user_link.noflex_plugin_user_link().func_unlink();
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (user_id,),
                        principal,
                        "unlink",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "user-link"),
        },
        HookCall::ExternalAuthStart {
            callback_uri,
            state,
            pkce_challenge,
            respond,
        } => match &hooks.external_auth {
            Some(auth) => env.track(
                inflight,
                HookKind::Auth,
                respond,
                move |deadline| async move {
                    let func = auth.noflex_plugin_external_auth().func_start();
                    let params = (callback_uri, state, pkce_challenge);
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        params,
                        None,
                        "external-auth start",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "external-auth"),
        },
        HookCall::ExternalAuthComplete {
            callback_uri,
            code,
            pkce_verifier,
            respond,
        } => match &hooks.external_auth {
            Some(auth) => env.track(
                inflight,
                HookKind::Auth,
                respond,
                move |deadline| async move {
                    let func = auth.noflex_plugin_external_auth().func_complete();
                    let params = (callback_uri, code, pkce_verifier);
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        params,
                        None,
                        "external-auth complete",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "external-auth"),
        },
        HookCall::Embed {
            inputs,
            delegation,
            respond,
        } => match &hooks.embedder {
            Some(embedder) => env.track_until(
                inflight,
                HookKind::Embedder,
                respond,
                delegation.as_ref().map(|d| d.deadline),
                move |deadline| async move {
                    let func = embedder.noflex_plugin_embedder().func_embed();
                    invoke_service(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (inputs,),
                        delegation,
                        "embed",
                    )
                    .await
                    .map(|outcome| {
                        outcome.map_or_else(
                            || {
                                Err(embedder_types::PluginError::Unavailable(
                                    "provider retired".into(),
                                ))
                            },
                            |(r,)| r,
                        )
                    })
                },
            ),
            None => missing_export(respond, "embedder"),
        },
        HookCall::Ratings {
            ids,
            kind,
            delegation,
            respond,
        } => match &hooks.ratings {
            Some(ratings) => env.track_until(
                inflight,
                HookKind::Ratings,
                respond,
                delegation.as_ref().map(|d| d.deadline),
                move |deadline| async move {
                    let func = ratings.noflex_plugin_ratings().func_fetch();
                    invoke_service(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (ids, kind),
                        delegation,
                        "ratings",
                    )
                    .await
                    .map(|outcome| {
                        outcome.map_or_else(
                            || {
                                Err(ratings_types::PluginError::Unavailable(
                                    "provider retired".into(),
                                ))
                            },
                            |(r,)| r,
                        )
                    })
                },
            ),
            None => missing_export(respond, "ratings"),
        },
        HookCall::MapFetch { path, respond } => match &hooks.map_tiles {
            Some(map) => env.track(
                inflight,
                HookKind::MapTiles,
                respond,
                move |deadline| async move {
                    let func = map.noflex_plugin_map_tiles().func_fetch();
                    invoke(accessor, calls, deadline, func, (path,), None, "map-fetch")
                        .await
                        .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "map-tiles"),
        },
        HookCall::MusicPlan { request, respond } => match &hooks.music_planner {
            Some(planner) => env.track(
                inflight,
                HookKind::MusicPlanner,
                respond,
                move |deadline| async move {
                    let func = planner.noflex_plugin_music_planner().func_plan();
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (request,),
                        None,
                        "music-plan",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "music-planner"),
        },
        HookCall::ApiMount {
            request,
            user,
            respond,
        } => match &hooks.api_mount {
            Some(mount) => env.track(
                inflight,
                HookKind::ApiMount,
                respond,
                move |deadline| async move {
                    let func = mount.noflex_plugin_api_mount().func_handle();
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (request,),
                        user,
                        "api-mount",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "api-mount"),
        },
        HookCall::MapInfo { respond } => match &hooks.map_tiles {
            Some(map) => env.track(
                inflight,
                HookKind::MapTiles,
                respond,
                move |deadline| async move {
                    let style = map.noflex_plugin_map_tiles().func_style_path();
                    let (style,) =
                        invoke(accessor, calls, deadline, style, (), None, "style-path").await?;
                    let attribution = map.noflex_plugin_map_tiles().func_attribution();
                    let (attribution,) = invoke(
                        accessor,
                        calls,
                        deadline,
                        attribution,
                        (),
                        None,
                        "attribution",
                    )
                    .await?;
                    Ok((style, attribution))
                },
            ),
            None => missing_export(respond, "map-tiles"),
        },
        HookCall::SubtitleSearch { query, respond } => match &hooks.subtitle {
            Some(subtitle) => env.track(
                inflight,
                HookKind::Subtitle,
                respond,
                move |deadline| async move {
                    let func = subtitle.noflex_plugin_subtitle().func_search();
                    invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (query,),
                        None,
                        "subtitle.search",
                    )
                    .await
                    .map(|(r,)| r)
                },
            ),
            None => missing_export(respond, "subtitle"),
        },
        HookCall::Provider { call, respond } => match &hooks.providers {
            Some(provider) => env.track_until(
                inflight,
                HookKind::ProviderOperations,
                respond,
                Some(call.delegation.deadline),
                move |deadline| run_provider(accessor, calls, deadline, provider, call),
            ),
            None => missing_export(respond, "provider-operations"),
        },
        HookCall::Analysis { call, respond } => match &hooks.analysis {
            Some(plugin) => env.track_until(
                inflight,
                HookKind::AnalysisProvider,
                respond,
                Some(call.deadline),
                move |deadline| analysis::call(accessor, calls, deadline, plugin, call),
            ),
            None => missing_export(respond, "analysis-provider"),
        },
        HookCall::HttpRoute { call, respond } => match &hooks.http_routes {
            Some(http) => env.track_until(
                inflight,
                HookKind::HttpRoutes,
                respond,
                Some(call.deadline),
                move |deadline| async move {
                    let func = http.noflex_plugin_http_routes().func_handle_request();
                    http_routes::call(accessor, calls, deadline, func, call).await
                },
            ),
            None => missing_export(respond, "http-routes"),
        },
        HookCall::Segments { query, respond } => match &hooks.segments {
            Some(plugin) => env.track(inflight, HookKind::Segments, respond, move |deadline| {
                hooks_ext::segments(accessor, calls, deadline, plugin, query)
            }),
            None => missing_export(respond, "segments"),
        },
        HookCall::Lyrics { query, respond } => match &hooks.lyrics {
            Some(plugin) => env.track(inflight, HookKind::Lyrics, respond, move |deadline| {
                hooks_ext::lyrics(accessor, calls, deadline, plugin, query)
            }),
            None => missing_export(respond, "lyrics"),
        },
        HookCall::Discovery { op, respond } => match &hooks.discovery {
            Some(plugin) => env.track(inflight, HookKind::Discovery, respond, move |deadline| {
                hooks_ext::discovery(accessor, calls, deadline, plugin, op)
            }),
            None => missing_export(respond, "discovery"),
        },
        HookCall::Acquisition {
            connection,
            op,
            respond,
        } => match &hooks.acquisition {
            Some(plugin) => env.track(inflight, HookKind::Acquisition, respond, move |deadline| {
                hooks_ext::acquisition(accessor, calls, deadline, plugin, connection, op)
            }),
            None => missing_export(respond, "acquisition"),
        },
        HookCall::SubtitleDownload { handle, respond } => match &hooks.subtitle {
            Some(subtitle) => env.track(
                inflight,
                HookKind::Subtitle,
                respond,
                move |deadline| async move {
                    let func = subtitle.noflex_plugin_subtitle().func_download();
                    let (result,) = invoke(
                        accessor,
                        calls,
                        deadline,
                        func,
                        (handle,),
                        None,
                        "subtitle.download",
                    )
                    .await?;
                    let (format, stream) = match result {
                        Ok(ok) => ok,
                        Err(e) => return Ok(Err(e)),
                    };
                    let bytes = read_stream_to_end(
                        accessor,
                        &env.plugin_id,
                        stream,
                        "subtitle",
                        MAX_SUBTITLE_BYTES,
                    )
                    .await?;
                    Ok(Ok((format, bytes)))
                },
            ),
            None => missing_export(respond, "subtitle"),
        },
    }
}

/// Invoke `background.run-task` through whichever world binding the
/// component provided, acting for `user` (the enqueuer of a dynamic
/// payload, or `None`). Every NoFlex world exports `background`, and the
/// per-world generated accessor types are distinct — hence the chain
/// rather than a single stored accessor.
// Mirrors the `run-task` export's arguments plus the call's dispatch context.
#[allow(clippy::too_many_arguments)]
async fn run_task_on(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    hooks: &BoundHooks,
    scope: Invocation,
    task: String,
    cursor: Option<String>,
    payload: Option<String>,
) -> RunTaskOutcome {
    macro_rules! run_on {
        ($($binding:ident),+ $(,)?) => {
            $(
                if let Some(binding) = &hooks.$binding {
                    let func = binding.noflex_plugin_background().func_run_task();
                    let params = (task, cursor, payload);
                    return invoke_with_scope(accessor, calls, deadline, func, params, scope)
                        .await
                        .map(|(r,)| r.map(TaskOutcome::from).map_err(WitPluginError::from));
                }
            )+
        };
    }
    run_on!(
        metadata,
        image,
        event_consumer,
        user_link,
        external_auth,
        embedder,
        ratings,
        map_tiles,
        music_planner,
        subtitle,
        segments,
        lyrics,
        discovery,
        acquisition,
    );
    // Unreachable: serve_instance rejects components with no bound hook.
    Err(HostError::Wasm(
        "plugin exports no hook interfaces".to_string(),
    ))
}

/// Invoke `image.fetch` and read the returned payload stream to
/// completion. Upper layers (image cache, GraphQL) keep `Vec<u8>` — the
/// stream is the wire shape, not a pipeline rewrite.
// Mirrors the `image.fetch` export's arguments plus the call's dispatch context.
#[allow(clippy::too_many_arguments)]
async fn fetch_image_buffered(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    image: &ImagePlugin,
    plugin_id: &PluginId,
    external_id: image_types::ExternalId,
    kind: image_types::ImageKind,
    language: Option<String>,
) -> FetchImageOutcome {
    let func = image.noflex_plugin_image().func_fetch();
    let params = (external_id, kind, language);
    let (result,) = invoke(accessor, calls, deadline, func, params, None, "image.fetch").await?;
    let (meta, stream) = match result {
        Ok(ok) => ok,
        Err(e) => return Ok(Err(e)),
    };
    let bytes = read_stream_to_end(accessor, plugin_id, stream, "image", MAX_IMAGE_BYTES).await?;
    Ok(Ok((meta, bytes)))
}

/// Invoke `image.fetch-candidate` and read the returned payload stream to
/// completion, as [`fetch_image_buffered`] does.
async fn fetch_candidate_buffered(
    accessor: &Accessor<PluginCtx>,
    calls: &CallTable,
    deadline: Instant,
    image: &ImagePlugin,
    plugin_id: &PluginId,
    handle: String,
    preview: bool,
) -> FetchImageOutcome {
    let func = image.noflex_plugin_image().func_fetch_candidate();
    let params = (handle, preview);
    let (result,) = invoke(
        accessor,
        calls,
        deadline,
        func,
        params,
        None,
        "image.fetch-candidate",
    )
    .await?;
    let (meta, stream) = match result {
        Ok(ok) => ok,
        Err(e) => return Ok(Err(e)),
    };
    let bytes = read_stream_to_end(accessor, plugin_id, stream, "image", MAX_IMAGE_BYTES).await?;
    Ok(Ok((meta, bytes)))
}

/// Drain a guest-produced byte stream into one buffer of at most `limit`
/// bytes. Completion is signaled by the guest dropping its write end, which
/// drops the collector and closes the channel.
async fn read_stream_to_end(
    accessor: &Accessor<PluginCtx>,
    plugin_id: &PluginId,
    stream: StreamReader<u8>,
    what: &'static str,
    limit: usize,
) -> Result<Vec<u8>, HostError> {
    let (tx, mut rx) = futures::channel::mpsc::channel::<Vec<u8>>(IMAGE_STREAM_CHUNKS);
    accessor
        .with(|access| stream.pipe(access, ByteCollector { tx }))
        .map_err(|e| HostError::Wasm(format!("pipe {what} stream: {e}")))?;
    let mut buf = Vec::new();
    while let Some(chunk) = rx.next().await {
        if buf.len().saturating_add(chunk.len()) > limit {
            return Err(HostError::PayloadTooLarge {
                id: plugin_id.0.clone(),
                what,
                limit_bytes: limit,
            });
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event_worker(batching: bool) -> (EventWorker, mpsc::Receiver<HookCall>) {
        let (calls, rx) = mpsc::channel(1);
        let instance = PluginInstance {
            calls,
            reclaim: Arc::default(),
        };
        (
            EventWorker::spawn(PluginId("test".into()), instance, None, vec![], batching),
            rx,
        )
    }

    fn offer(topic: &str, version: u32, library: &str, title_bytes: usize) -> EventOffer {
        EventOffer {
            pending: Arc::new(PendingEvent::Direct {
                topic: topic.into(),
                event: event_types::EventEnvelope {
                    id: uuid::Uuid::now_v7().to_string(),
                    version,
                    scope: event_types::EventScope {
                        library: Some(library.into()),
                        user: None,
                        work: Some("work".into()),
                        media_file: None,
                        kind: None,
                    },
                    payload: event_types::EventPayload::WorkAdded(event_types::WorkAddedEvent {
                        work: "work".into(),
                        title: "x".repeat(title_bytes),
                    }),
                },
                work_scope: tokio::sync::OnceCell::new(),
            }),
            ack: None,
        }
    }

    fn enqueue_event(worker: &EventWorker, offer: EventOffer) -> String {
        let id = offer.pending.batch_candidate(&[]).unwrap().id.clone();
        assert!(worker.queue.try_send(offer).is_ok());
        id
    }

    async fn next_events(calls: &mut mpsc::Receiver<HookCall>, durable: bool) -> Vec<String> {
        let Some(HookCall::Event {
            events,
            durable: call,
            respond,
            ..
        }) = calls.recv().await
        else {
            panic!("expected event call");
        };
        assert_eq!(call.is_some(), durable);
        if let Some(call) = call {
            let deadline = call.deadline.into_std();
            assert!(call.try_enter(deadline));
        }
        assert!(respond.send(Ok(Ok(EventAttempt::Delivered))).is_ok());
        events.into_iter().map(|event| event.id).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn event_mailbox_defaults_to_singletons() {
        let (worker, mut calls) = event_worker(false);
        let first = enqueue_event(&worker, offer("work-added", 1, "one", 1));
        let second = enqueue_event(&worker, offer("work-added", 1, "one", 1));
        assert_eq!(next_events(&mut calls, false).await, [first]);
        assert_eq!(next_events(&mut calls, false).await, [second]);
    }

    #[tokio::test(start_paused = true)]
    async fn event_batches_preserve_boundaries_and_individual_durable_acknowledgements() {
        let (worker, mut calls) = event_worker(true);
        let first = enqueue_event(&worker, offer("work-added", 1, "one", 1));
        let second = enqueue_event(&worker, offer("work-added", 1, "one", 1));
        let scope = enqueue_event(&worker, offer("work-added", 1, "two", 1));
        let version = enqueue_event(&worker, offer("work-added", 2, "two", 1));
        let topic = enqueue_event(&worker, offer("other", 2, "two", 1));
        let (respond, ack) = oneshot::channel();
        let (enter, _entered) = oneshot::channel();
        let mut durable = offer("other", 2, "two", 1);
        durable.ack = Some(EventAck {
            call: DurableEventCall {
                library: noflex_core::LibraryId::new(),
                deadline: tokio::time::Instant::now() + Duration::from_secs(60),
                enter,
            },
            respond,
        });
        let durable = enqueue_event(&worker, durable);
        let after = enqueue_event(&worker, offer("other", 2, "two", 1));
        assert_eq!(next_events(&mut calls, false).await, [first, second]);
        for id in [scope, version, topic] {
            assert_eq!(next_events(&mut calls, false).await, [id]);
        }
        assert_eq!(next_events(&mut calls, true).await, [durable]);
        assert!(matches!(ack.await.unwrap(), EventAttempt::Delivered));
        assert_eq!(next_events(&mut calls, false).await, [after]);
    }

    #[tokio::test(start_paused = true)]
    async fn durable_event_timeout_only_counts_after_guest_entry() {
        let (worker, mut calls) = event_worker(false);
        for start_guest in [false, true] {
            let pending = offer("scan-completed", 1, "one", 1).pending;
            let (attempt, ()) = tokio::join!(
                worker.deliver(pending, noflex_core::LibraryId::new()),
                async {
                    let Some(HookCall::Event {
                        durable: Some(call),
                        respond,
                        ..
                    }) = calls.recv().await
                    else {
                        panic!("expected durable event call");
                    };
                    let deadline = call.deadline;
                    let after_expiry = deadline + Duration::from_millis(1);
                    if start_guest {
                        assert!(call.try_enter(deadline.into_std()));
                        tokio::time::sleep_until(after_expiry).await;
                    } else {
                        tokio::time::sleep_until(after_expiry).await;
                        assert!(!call.try_enter(deadline.into_std()));
                    }
                    drop(respond);
                }
            );
            assert!(matches!(
                (start_guest, attempt),
                (false, EventAttempt::Deferred) | (true, EventAttempt::Failed)
            ));
        }
    }

    #[tokio::test(start_paused = true)]
    async fn event_batches_flush_at_count_and_byte_caps_without_dropping_occurrences() {
        let (worker, mut calls) = event_worker(true);
        let mut small: Vec<_> = (0..=EVENT_BATCH_COUNT)
            .map(|_| enqueue_event(&worker, offer("work-added", 1, "one", 1)))
            .collect();
        let tail = small.pop().unwrap();
        let large: Vec<_> = (0..3)
            .map(|_| enqueue_event(&worker, offer("work-added", 1, "two", MAX_BATCH_BYTES / 3)))
            .collect();
        let oversized = enqueue_event(&worker, offer("work-added", 1, "two", MAX_BATCH_BYTES));
        assert_eq!(next_events(&mut calls, false).await, small);
        assert_eq!(next_events(&mut calls, false).await, [tail]);
        assert_eq!(next_events(&mut calls, false).await, large[..2]);
        assert_eq!(next_events(&mut calls, false).await, large[2..]);
        assert_eq!(next_events(&mut calls, false).await, [oversized]);
    }

    #[tokio::test(start_paused = true)]
    async fn event_batch_timer_does_not_reset_and_retirement_discards_the_buffer() {
        let (worker, mut calls) = event_worker(true);
        let started = tokio::time::Instant::now();
        let first = enqueue_event(&worker, offer("work-added", 1, "one", 1));
        while worker.queue.capacity() < EVENT_QUEUE_CAPACITY {
            tokio::task::yield_now().await;
        }
        tokio::time::advance(EVENT_COALESCE / 2).await;
        let second = enqueue_event(&worker, offer("work-added", 1, "one", 1));
        tokio::task::yield_now().await;
        assert!(calls.try_recv().is_err());
        assert_eq!(next_events(&mut calls, false).await, [first, second]);
        assert!(started.elapsed() <= EVENT_COALESCE + Duration::from_millis(1));

        enqueue_event(&worker, offer("work-added", 1, "one", 1));
        enqueue_event(&worker, offer("work-added", 1, "one", 1));
        while worker.queue.capacity() < EVENT_QUEUE_CAPACITY {
            tokio::task::yield_now().await;
        }
        worker.stop();
        assert!(calls.recv().await.is_none());
    }

    fn claim(dimensions: u32) -> EmbeddingClaim {
        EmbeddingClaim {
            namespace: "fixture-embed".into(),
            model_id: "fixture/embed-v1".into(),
            dimensions,
            custom_models: false,
            purpose: crate::EmbeddingPurpose::Works,
        }
    }

    #[test]
    fn configured_deadlines_apply_to_their_own_hook_only() {
        let manifest = PluginManifest::from_bytes(
            format!(
                "manifest_version = 1\nplugin_id = \"p\"\ndisplay_name = \"P\"\n\
                 version = \"1\"\nnoflex_api_version = \"{}.{}\"\nhooks = [\"metadata\"]\n\
                 [deadlines_secs]\nmetadata = 3",
                noflex_plugin_wit::API_MAJOR,
                noflex_plugin_wit::API_MINOR,
            )
            .as_bytes(),
        )
        .unwrap();
        let config = EngineConfig {
            default_epoch_deadline_secs: 7,
            ..EngineConfig::default()
        };
        let deadlines = Deadlines::build(&manifest, &config);
        assert_eq!(
            deadlines.for_hook(HookKind::Metadata),
            Duration::from_secs(3)
        );
        assert_eq!(deadlines.for_hook(HookKind::Image), Duration::from_secs(7));
        assert_eq!(
            deadlines.for_hook(HookKind::Background),
            Duration::from_secs(7)
        );
    }

    #[test]
    fn call_queue_rejects_overload() {
        let (calls, _rx) = mpsc::channel(1);
        let instance = PluginInstance {
            calls,
            reclaim: Arc::default(),
        };
        let id = PluginId("test".into());
        let call = || {
            let (respond, _answer) = oneshot::channel();
            HookCall::Attribution { respond }
        };
        instance.enqueue(&id, call()).unwrap();
        assert!(matches!(
            instance.enqueue(&id, call()),
            Err(HostError::Overloaded { .. })
        ));
    }

    #[test]
    fn validate_embed_result_accepts_matching_shape() {
        let vectors = vec![vec![0.0; 8], vec![1.0; 8]];
        validate_embed_result(&claim(8), 2, &vectors).expect("shape matches the claim");
    }

    #[test]
    fn validate_embed_result_rejects_count_mismatch() {
        let vectors = vec![vec![0.0; 8]];
        let err = validate_embed_result(&claim(8), 2, &vectors).expect_err("one vector short");
        assert!(err.to_string().contains("1 vectors for 2 texts"));
    }

    #[test]
    fn validate_embed_result_rejects_dimension_mismatch() {
        let vectors = vec![vec![0.0; 8], vec![0.0; 4]];
        let err = validate_embed_result(&claim(8), 2, &vectors).expect_err("wrong dimensions");
        assert!(err.to_string().contains("4-dimensional"));
    }

    #[test]
    fn leb128_roundtrip() {
        // Encodes 624485 == 0xE5 0x8E 0x26 in LEB128 (classic example).
        let bytes = [0xE5, 0x8E, 0x26];
        let (v, n) = read_leb128_u32(&bytes).expect("decodes");
        assert_eq!(v, 624485);
        assert_eq!(n, 3);
    }

    #[test]
    fn expected_binary_rejects_replacement_before_manifest_parsing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("plugin.wasm");
        let original = b"inspected contents";
        std::fs::write(&path, original).unwrap();
        let expected = binary_sha256(original);
        assert!(matches!(
            PluginBinary::read(&path, Some(&expected)),
            Err(HostError::ManifestMissing { .. })
        ));

        std::fs::write(&path, b"replacement contents").unwrap();
        assert!(matches!(
            PluginBinary::read(&path, Some(&expected)),
            Err(HostError::Io(error)) if error.kind() == std::io::ErrorKind::InvalidData
        ));
    }

    #[test]
    fn finds_custom_section_in_minimal_module() {
        // Hand-rolled WASM module with one custom section named "demo"
        // containing the bytes "hi".
        let mut wasm = Vec::new();
        wasm.extend_from_slice(b"\0asm"); // magic
        wasm.extend_from_slice(&[0x01, 0, 0, 0]); // module version (we
        //                                              accept any version
        //                                              header as long as
        //                                              the magic matches)
        // Custom section: id=0, then size, then name-len, name, payload.
        let name = b"demo";
        let payload = b"hi";
        let mut body = Vec::new();
        body.push(name.len() as u8); // LEB128 for small values
        body.extend_from_slice(name);
        body.extend_from_slice(payload);
        wasm.push(0); // section id
        wasm.push(body.len() as u8); // section size (LEB128 for small values)
        wasm.extend_from_slice(&body);

        let found = find_custom_section(&wasm, "demo").expect("section present");
        assert_eq!(found, payload);
    }

    #[test]
    fn validation_accepts_versioned_interface_names() {
        let names = vec![
            "noflex:plugin/metadata@0.1.0".to_string(),
            "noflex:plugin/background@0.1.0".to_string(),
            "component:adapted/plugin".to_string(),
        ];
        let id = PluginId("p".into());
        validate_declared_hooks(
            &names,
            &[HookKind::Metadata, HookKind::Background],
            Path::new("p.wasm"),
            &id,
        )
        .expect("declared hooks are exported");
    }

    #[test]
    fn validation_rejects_a_claimed_but_missing_export() {
        let names = vec!["noflex:plugin/metadata@0.1.0".to_string()];
        let err = validate_declared_hooks(
            &names,
            &[HookKind::Metadata, HookKind::Image],
            Path::new("p.wasm"),
            &PluginId("p".into()),
        )
        .expect_err("image is claimed but not exported");
        assert!(matches!(
            err,
            HostError::HookNotExported { hook: "image", .. }
        ));
    }

    #[test]
    fn validation_rejects_a_hookless_manifest() {
        let err = validate_declared_hooks(
            &["noflex:plugin/metadata@0.1.0".to_string()],
            &[],
            Path::new("p.wasm"),
            &PluginId("p".into()),
        )
        .expect_err("no recognized hooks is a load error");
        assert!(matches!(err, HostError::Manifest { .. }));
    }

    #[test]
    fn detected_hooks_include_background_when_tasks_registered() {
        let manifest = PluginManifest::from_bytes(
            br#"
            manifest_version = 1
            plugin_id = "p"
            display_name = "P"
            version = "0.1.0"
            noflex_api_version = "0.1"
            hooks = ["metadata"]
            capabilities = ["background"]

            [[tasks]]
            name = "sweep"
            interval_ms = 50
            "#,
        )
        .expect("parses");
        // The component argument is only used for its type, so a dummy
        // is fine here — hook detection reads the manifest only.
        let engine = crate::engine::build_engine(&crate::EngineConfig::default()).expect("engine");
        let component = Component::new(&engine, b"\0asm\x0d\x00\x01\x00").expect("empty component");
        let hooks = detect_exported_hooks(&component, &manifest);
        assert!(hooks.contains(&HookKind::Metadata));
        assert!(hooks.contains(&HookKind::Background));
    }

    #[test]
    fn ignores_non_matching_section_names() {
        let mut wasm = Vec::new();
        wasm.extend_from_slice(b"\0asm");
        wasm.extend_from_slice(&[0x01, 0, 0, 0]);
        let mut body = Vec::new();
        let name: &[u8] = b"other";
        body.push(name.len() as u8);
        body.extend_from_slice(name);
        body.extend_from_slice(b"xx");
        wasm.push(0);
        wasm.push(body.len() as u8);
        wasm.extend_from_slice(&body);

        assert!(find_custom_section(&wasm, "noflex:manifest").is_none());
    }
}
