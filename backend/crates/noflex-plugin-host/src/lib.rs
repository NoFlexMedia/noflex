// SPDX-License-Identifier: AGPL-3.0-only
//
// noflex-plugin-host is the WASM plugin runtime: engine setup, component
// loading, capability wrappers, audit logging, hot reload, lifecycle events,
// host imports, and provider priority.

mod activation;
pub mod analysis;
pub mod api_mount;
mod assets;
mod attribution;
pub mod audit;
pub mod background;
mod bindings;
pub mod catalog;
pub mod discovery;
mod dispatch;
pub mod dispatcher;
mod durable_events;
pub mod embeddings;
mod engine;
pub mod error;
pub mod events;
mod grants;
pub mod http_routes;
pub mod image_tone;
pub mod integration_hooks;
mod library_writes;
pub mod local_model;
pub mod lyrics_providers;
mod manifest;
pub mod media;
pub mod metadata_service;
pub mod metadata_worker;
pub mod model_store;
pub mod music;
mod net;
mod plugin;
mod plugin_storage;
pub mod pressure;
pub mod priority;
mod providers;
pub mod reclaim;
mod registry;
pub mod remote_embedder;
pub mod reports;
pub mod requests;
pub mod resource_limits;
mod scheduler;
mod scrobbler;
pub mod search_model;
pub mod secrets;
pub mod segment_providers;
mod settings;
pub mod subtitles;
pub mod watcher;

pub use assets::{AssetError, AssetSource, Assets, AssetsDir, resolve_under};
pub use background::{
    BackgroundRun, BackgroundRunSummary, BackgroundStep, BackgroundTask, BackgroundTaskHandle,
    BackgroundTaskKind, BackgroundTasks, BackgroundWait, InHand, RunGuard,
};
pub use bindings::{
    embedder,
    embedder::exports::noflex::plugin::embedder::{EmbedDocument, EmbedInput},
    event_consumer, external_auth, map_tiles,
    map_tiles::exports::noflex::plugin::map_tiles::MapResource,
    metadata_and_image, metadata_only,
    metadata_only::{
        MetadataPlugin, exports::noflex::plugin::metadata as plugin_metadata,
        noflex::plugin::types as plugin_types,
    },
    ratings,
    user_link::{self, UserLinkPlugin},
};
pub use discovery::SearchPath;
pub use dispatch::{PluginCtx, PluginCtxParts, build_linker};
pub use durable_events::{DurableEventConfigError, DurableEventFailure, DurableEventRetry};
pub use embeddings::spawn_embedding_worker;
pub use engine::{EngineConfig, build_engine, spawn_epoch_ticker};
pub use error::HostError;
pub use events::{DiscoveredEvent, LifecycleBus, PluginLifecycleEvent, UnloadReason};
pub use grants::{
    GrantError, GrantSet, PluginAccess, PluginApiMount, PluginDurableTopic, PluginEventAccess,
    PluginGrants, PluginLibraryAccess, PluginOwnerAccess, PluginProviderRoute, PluginPublicRoute,
};
pub use noflex_inference as inference;
pub use noflex_inference::{
    EmbeddingPooling, Inference, InferenceConfig, InferenceDevice, InferenceError, Tensor,
    TensorData,
};
pub use noflex_storage::{EventAudience, PluginGrant};

/// Search's text embeddings: what embedder plugins run through `host-inference`.
pub const SEARCH_WORKLOAD: noflex_inference::Workload = noflex_inference::Workload {
    id: "search",
    label: "Search",
    description: "Text embeddings that find movies and shows by what they're about.",
    needs: noflex_inference::Needs::ANY,
};
/// Photo searches' text embeddings: SigLIP 2's text tower, which an embedder
/// plugin whose `[embedding] purpose` is `photos` runs through `host-inference`.
pub const PHOTO_SEARCH_WORKLOAD: noflex_inference::Workload = noflex_inference::Workload {
    id: "photos.search",
    label: "Photos: search",
    description: "Turns a search of Photos into the picture model's terms (SigLIP 2's text tower).",
    needs: noflex_inference::Needs::ANY,
};
/// Music searches' and tag prompts' text embeddings: CLAP's text tower,
/// which an embedder plugin whose `[embedding] purpose` is `music` runs
/// through `host-inference`.
pub const MUSIC_SEARCH_WORKLOAD: noflex_inference::Workload = noflex_inference::Workload {
    id: "music.search",
    label: "Music: search",
    description: "Turns a search of music, and the moods and styles tracks are tagged with, into the sound model's terms (CLAP's text tower).",
    needs: noflex_inference::Needs::ANY,
};
pub use local_model::ProbeError;
pub use manifest::{
    EmbeddingClaim, EmbeddingPurpose, HookKind, ManifestParseError, PluginManifest, PriorityKey,
    SettingKind, SettingSpec, TaskRegistration, WorkKindFilter,
};
pub use metadata_service::{
    ArtworkCandidate, ArtworkFetch, AutoIdentify, FillIn, MetadataError, MetadataService,
    RatingsFetch, ServableImage,
};
pub use metadata_worker::{MetadataWorker, SweepReport, spawn_metadata_worker};
pub use model_store::{ModelStore, ModelStoreError};
pub use net::egress_totals;
pub use plugin::{HostServices, LoadedPlugin, PluginHealth, PluginId, TaskHealth, TaskOutcome};
pub use pressure::{
    BackgroundGate, Level as PressureLevel, PressureHandle, PressureMonitor, PressureSettings,
    Readings as PressureReadings,
};
pub use priority::{Overrides, PluginOverride, PluginOverrideEntry, PriorityTable};
pub use providers::{
    ProviderContract, ProviderDependency, ProviderDependencyResolution, ProviderDependencyStatus,
    ProviderRoutes,
};
pub use reclaim::spawn_reclaimer;
pub use registry::{
    EmbedOutcome, MusicPlan, PlanVocabulary, Plugin, PluginRegistry, PluginTaskHealth,
    embed_inputs, embed_music_texts, embed_photo_query, metadata_fanout, metadata_fetch,
    metadata_payload_from_wit, plan_music, to_wit_id,
};
pub use remote_embedder::{RemoteEmbedError, RemoteEmbedder};
pub use resource_limits::{MemoryGauge, PluginLimitState, PluginLimits};
pub use search_model::spawn_search_model_keeper;
pub use secrets::SecretStore;
pub use settings::{
    ConfigStanzas, PluginConnection, PluginConnectionSchema, PluginSetting, SettingSource,
    SettingsError, StoredConnection,
};
pub use subtitles::{
    ProviderError, ProviderFailure, SubtitleError, SubtitleSearch, SubtitleService, moviehash,
    spawn_subtitle_sweeper,
};
pub use watcher::PluginWatcher;
