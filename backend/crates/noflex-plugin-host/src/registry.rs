// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, RwLock},
};

use async_graphql::{ComplexObject, Context, SimpleObject};
use noflex_storage::{Storage, domain::LocalEmbeddingModel};
use time::OffsetDateTime;
use tokio::{sync::Notify, task::JoinHandle};
use wasmtime::{Engine, component::Linker};

use crate::{
    EmbedInput, EngineConfig, HostError, LoadedPlugin, PluginCtx, PluginId, PluginManifest,
    RemoteEmbedder, SecretStore, attribution,
    bindings::embedder::noflex::plugin::types as embedder_types,
    local_model::{self, ModelTrial, ProbeError, TrialPhase},
    manifest::{EmbeddingClaim, EmbeddingPurpose, HookKind},
    model_store::ModelStore,
    plugin::PluginBinary,
    priority::{Overrides, PriorityTable},
    scheduler,
    settings::{self, ConfigStanzas, PluginSetting, SettingsError},
};

/// Largest batch one `embed` dispatch accepts. Model-bound plugins pay
/// per-call setup, so batching helps; the cap keeps one call well inside
/// its `embedder` deadline.
const MAX_EMBED_BATCH: usize = 64;

/// Public, owned snapshot of one plugin's state. Used by GraphQL and CLI to
/// answer "what's loaded right now?" without exposing internal Wasmtime
/// objects. The internal [`LoadedPlugin`] is not `Clone` (Components aren't),
/// so the registry returns these snapshots instead.
#[derive(Debug, Clone, SimpleObject)]
#[graphql(name = "Plugin", complex)]
pub struct Plugin {
    pub id: String,
    pub display_name: String,
    pub version: String,
    pub api_version: String,
    /// Path to the loaded `.wasm` component on disk.
    pub path: String,
    /// SHA-256 of the component binary. Stable across hot-reloads only when
    /// the file contents are unchanged; used by future tiered-trust mode to
    /// pin acknowledged plugins.
    pub binary_sha256: String,
    pub hooks: Vec<HookKind>,
    pub capabilities: Vec<String>,
    pub license: Option<String>,
    pub author: Option<String>,
    pub homepage: Option<String>,
    /// Full manifest, kept on the snapshot so lifecycle events can
    /// carry it without re-parsing the `.wasm` file. Skipped from
    /// the GQL wire shape.
    #[graphql(skip)]
    pub manifest: PluginManifest,
    /// Live health of the plugin's manifest-registered background tasks.
    pub tasks: Vec<PluginTaskHealth>,
    /// Times the instance was recycled after a trap.
    pub instance_restarts: u32,
    /// Circuit breaker: the instance is disabled after repeated traps
    /// and stays down until the plugin is reloaded.
    pub circuit_open: bool,
    /// Times an idle instance was recycled to give memory back while host
    /// memory was critical.
    pub reclaims: u32,
    /// Linear memory the live instance holds. It never shrinks while the
    /// instance lives.
    pub memory_bytes: u64,
    /// The cap the instance's memory can't grow past.
    pub memory_limit_bytes: u64,
    /// Whether the plugin is currently active (`true`) or disabled (`false`).
    pub enabled: bool,
    /// True when `[plugin.overrides.<id>] disabled = true` in server config
    /// keeps the plugin off; administrators cannot override it from the UI.
    pub disabled_by_config: bool,
}

#[ComplexObject]
impl Plugin {
    /// The settings the plugin's manifest declares, each with its value now
    /// and where that comes from. A secret's value is never included.
    // Only administrators reach a `Plugin`, through `plugins` and
    // `setPluginSettings`, so this field needs no check of its own.
    async fn settings(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<PluginSetting>> {
        let registry = ctx.data::<Arc<PluginRegistry>>()?;
        registry.settings(&self.manifest).await.map_err(|e| {
            tracing::warn!(plugin = %self.id, error = %e, "reading plugin settings failed");
            async_graphql::Error::new("plugin settings are unavailable")
        })
    }

    /// What each connection holds, when the plugin takes any (several
    /// servers of one service).
    async fn connection_schema(&self) -> Option<settings::PluginConnectionSchema> {
        settings::connection_schema(&self.manifest)
    }

    /// The connections an administrator added, in order. A secret's value
    /// is never included.
    async fn connections(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<settings::PluginConnection>> {
        let registry = ctx.data::<Arc<PluginRegistry>>()?;
        registry.connections(&self.manifest).await.map_err(|e| {
            tracing::warn!(plugin = %self.id, error = %e, "reading plugin connections failed");
            async_graphql::Error::new("plugin connections are unavailable")
        })
    }

    /// What the plugin can be granted beyond its manifest, and what it has.
    async fn access(&self, ctx: &Context<'_>) -> async_graphql::Result<crate::PluginAccess> {
        Ok(ctx.data::<Arc<PluginRegistry>>()?.access(&self.manifest))
    }
}

/// GraphQL view of one background task's scheduler health.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginTaskHealth {
    pub name: String,
    pub interval_ms: u64,
    /// When the last invocation finished (success or failure).
    pub last_run_at: Option<OffsetDateTime>,
    pub consecutive_failures: u32,
    pub total_runs: u64,
}

impl From<&LoadedPlugin> for Plugin {
    fn from(p: &LoadedPlugin) -> Self {
        let (tasks, instance_restarts, circuit_open, reclaims) = {
            let health = p.health.read().expect("health lock poisoned");
            (
                health
                    .tasks
                    .iter()
                    .map(|(name, t)| PluginTaskHealth {
                        name: name.clone(),
                        interval_ms: t.interval_ms,
                        last_run_at: t.last_run_at,
                        consecutive_failures: t.consecutive_failures,
                        total_runs: t.total_runs,
                    })
                    .collect::<Vec<_>>(),
                health.instance_restarts,
                health.circuit_open,
                health.reclaims,
            )
        };
        Plugin {
            id: p.id.0.clone(),
            display_name: p.manifest.display_name.clone(),
            version: p.manifest.version.clone(),
            api_version: p.manifest.noflex_api_version.clone(),
            path: p.path.display().to_string(),
            binary_sha256: p.binary_sha256.clone(),
            hooks: p.exported_hooks.clone(),
            capabilities: p.manifest.capabilities.clone(),
            license: p.manifest.license.clone(),
            author: p.manifest.author.clone(),
            homepage: p.manifest.homepage.clone(),
            manifest: p.manifest.clone(),
            tasks,
            instance_restarts,
            circuit_open,
            reclaims,
            memory_bytes: p.memory.allocated() as u64,
            memory_limit_bytes: p.memory_limit_bytes as u64,
            enabled: true,
            disabled_by_config: false,
        }
    }
}

#[derive(Debug, Clone)]
struct DiscoveredPlugin {
    path: PathBuf,
    manifest: PluginManifest,
    binary_sha256: String,
    hooks: Vec<HookKind>,
}

impl Plugin {
    fn from_disabled(
        id: &PluginId,
        discovered: &DiscoveredPlugin,
        disabled_by_config: bool,
    ) -> Self {
        Plugin {
            id: id.0.clone(),
            display_name: discovered.manifest.display_name.clone(),
            version: discovered.manifest.version.clone(),
            api_version: discovered.manifest.noflex_api_version.clone(),
            path: discovered.path.display().to_string(),
            binary_sha256: discovered.binary_sha256.clone(),
            hooks: discovered.hooks.clone(),
            capabilities: discovered.manifest.capabilities.clone(),
            license: discovered.manifest.license.clone(),
            author: discovered.manifest.author.clone(),
            homepage: discovered.manifest.homepage.clone(),
            manifest: discovered.manifest.clone(),
            tasks: Vec::new(),
            instance_restarts: 0,
            circuit_open: false,
            reclaims: 0,
            memory_bytes: 0,
            memory_limit_bytes: 0,
            enabled: false,
            disabled_by_config,
        }
    }
}

/// The shared plugin registry — process-global handle that the scanner,
/// GraphQL resolver, and hot-reload watcher all hold via `Arc`.
///
/// Stores loaded plugins and exposes lookup to GraphQL, the hot-reload watcher,
/// lifecycle broadcasting, and the priority registry. The registry owns the
/// shared host-import linker: every plugin it loads is instantiated against
/// it, one long-lived instance per plugin.
pub struct PluginRegistry {
    engine: Arc<Engine>,
    linker: Linker<PluginCtx>,
    runtime_config: EngineConfig,
    /// Arc-shared so the domain-event dispatcher (spawned by
    /// [`Self::with_event_bus`]) can watch loads/unloads without
    /// holding the registry itself.
    plugins: Arc<RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>>,
    /// What administrators granted plugins, checked live.
    pub(crate) grants: Arc<crate::PluginGrants>,
    /// Storage handle for `host-library` lookups and background-task
    /// state. None in minimal embeds: `host-library` misses, scheduled
    /// tasks run with in-memory state, and `host-tasks.enqueue` reports
    /// itself unavailable.
    pub(crate) storage: Option<Arc<dyn Storage>>,
    /// Backs `host-media`; `None` disables both metadata and byte access.
    media: Option<Arc<dyn crate::media::MediaService>>,
    /// Serves `host-music`; without it every call answers `unavailable`.
    music: Option<Arc<dyn crate::music::MusicService>>,
    analysis: Option<Arc<crate::analysis::AnalysisService>>,
    /// Where administrators' own models live; asset names under `models/`
    /// resolve here.
    models_dir: Option<PathBuf>,
    /// The model an administrator chose over the embedder plugin's built-in
    /// one, handed to plugins that can run it through their config.
    local_model: RwLock<Option<LocalEmbeddingModel>>,
    /// The models directory and the download feeding it.
    model_store: Arc<ModelStore>,
    /// The model being tried before search switches to it, or the last one.
    trial: Mutex<Option<ModelTrial>>,
    /// Where `host-assets` and `host-inference` find files. None disables
    /// them: guests get an `unavailable` plugin error.
    assets: Option<crate::Assets>,
    /// The domain bus, once [`Self::with_event_bus`] gave one: plugins'
    /// library writes are announced on it.
    events: Option<noflex_core::events::DomainEventBus>,
    durable_subscriptions: Arc<crate::durable_events::DurableSubscriptions>,
    /// An embeddings API an administrator chose. While set, it takes the place of
    /// every embedder plugin.
    remote_embedder: RwLock<Option<Arc<RemoteEmbedder>>>,
    /// Signalled whenever the embedder in use may have changed.
    embedder_changed: Arc<Notify>,
    /// Background-task scheduler loops, aborted on unload or hot-reload
    /// replace. JoinHandles detach on drop, so they must live here.
    task_handles: Mutex<HashMap<PluginId, Vec<JoinHandle<()>>>>,
    /// Domain-event dispatcher loop, if [`Self::with_event_bus`] was used.
    dispatcher_handle: Option<JoinHandle<()>>,
    durable_dispatcher: Option<JoinHandle<()>>,
    /// Plugin ids an operator disabled in server config, which never load.
    config_disabled: HashSet<String>,
    /// Plugin ids an administrator disabled at runtime (persisted in storage).
    admin_disabled: RwLock<HashSet<String>>,
    /// Every valid plugin seen on disk or loaded, keyed by ID so disabled
    /// plugins stay visible and re-enableable without re-scanning first.
    discovered: RwLock<HashMap<PluginId, DiscoveredPlugin>>,
    /// Optional lifecycle bus for admin-triggered load/unload notifications.
    lifecycle: Option<crate::LifecycleBus>,
    /// The server's config.toml stanzas, which admin-set settings layer
    /// over (see [`Self::config_for`]).
    config: ConfigStanzas,
    /// Held while a plugin's config is read and the plugin (re)loaded with
    /// it, so a sync that read settings before a change can't load over the
    /// reload that change made.
    load_lock: tokio::sync::Mutex<()>,
    route_budgets: crate::http_routes::RouteBudgets,
}

impl Drop for PluginRegistry {
    fn drop(&mut self) {
        if let Some(handle) = &self.dispatcher_handle {
            handle.abort();
        }
        if let Some(handle) = &self.durable_dispatcher {
            handle.abort();
        }
        if let Ok(plugins) = self.plugins.read() {
            for plugin in plugins.values() {
                plugin.retire();
            }
        }
    }
}

impl PluginRegistry {
    /// Create an empty registry and wire the host-import linker against
    /// `engine`. Fails only if the WASI/host imports can't be linked.
    pub fn new(engine: Arc<Engine>) -> Result<Self, HostError> {
        Self::new_with_config(engine, EngineConfig::default())
    }

    pub fn new_with_config(
        engine: Arc<Engine>,
        runtime_config: EngineConfig,
    ) -> Result<Self, HostError> {
        let linker = crate::build_linker(&engine)
            .map_err(|e| HostError::Wasm(format!("build linker: {e}")))?;
        Ok(Self {
            engine,
            linker,
            runtime_config,
            plugins: Arc::new(RwLock::new(HashMap::new())),
            grants: Arc::default(),
            route_budgets: Default::default(),
            storage: None,
            media: None,
            music: None,
            analysis: None,
            assets: None,
            models_dir: None,
            local_model: RwLock::new(None),
            model_store: Arc::new(ModelStore::new(None)),
            trial: Mutex::new(None),
            events: None,
            durable_subscriptions: Arc::default(),
            remote_embedder: RwLock::new(None),
            embedder_changed: Arc::new(Notify::new()),
            task_handles: Mutex::new(HashMap::new()),
            dispatcher_handle: None,
            durable_dispatcher: None,
            config_disabled: HashSet::new(),
            admin_disabled: RwLock::new(HashSet::new()),
            discovered: RwLock::new(HashMap::new()),
            lifecycle: None,
            config: ConfigStanzas::new(),
            load_lock: tokio::sync::Mutex::new(()),
        })
    }

    /// Never load the plugins with these ids: they get no instance, so no
    /// hook, task or event reaches them. Applies to loads after the call.
    pub fn with_disabled(mut self, ids: impl IntoIterator<Item = String>) -> Self {
        self.config_disabled = ids.into_iter().collect();
        self
    }

    /// Seed the runtime-disabled set (loaded from storage at startup).
    pub fn with_admin_disabled(self, ids: impl IntoIterator<Item = String>) -> Self {
        *self
            .admin_disabled
            .write()
            .expect("registry mutex poisoned") = ids.into_iter().collect();
        self
    }

    /// Attach a lifecycle bus so admin enable/disable/reload emit events.
    pub fn with_lifecycle_bus(mut self, bus: crate::LifecycleBus) -> Self {
        self.lifecycle = Some(bus);
        self
    }

    /// Whether an operator or administrator disabled `id`.
    pub fn is_disabled(&self, id: &str) -> bool {
        self.config_disabled.contains(id)
            || self
                .admin_disabled
                .read()
                .expect("registry mutex poisoned")
                .contains(id)
    }

    /// Whether server configuration disabled `id` (`[plugin.overrides.<id>] disabled = true`).
    pub fn is_disabled_by_config(&self, id: &str) -> bool {
        self.config_disabled.contains(id)
    }

    /// Give the registry the server's `[plugin.per_plugin_config.<id>]`
    /// stanzas. A plugin's config is its stanza with admin-set settings
    /// over it; see [`Self::config_for`].
    pub fn with_plugin_config(mut self, config: ConfigStanzas) -> Self {
        self.config = config;
        self
    }

    /// Check `grants` rather than an empty in-memory set. Call before
    /// anything that shares them: [`Self::with_analysis`],
    /// [`Self::with_durable_events`], [`Self::with_event_bus`] and loads.
    pub fn with_grants(mut self, grants: Arc<crate::PluginGrants>) -> Self {
        self.grants = grants;
        self
    }

    /// Give the registry (and every plugin it loads) a storage handle.
    pub fn with_storage(mut self, storage: Arc<dyn Storage>) -> Self {
        self.storage = Some(storage);
        self
    }

    /// Install the server's confined media service for plugins loaded here.
    pub fn with_media_service(mut self, service: Arc<dyn crate::media::MediaService>) -> Self {
        self.media = Some(service);
        self
    }

    /// Serve `host-music` from `service` for plugins loaded here.
    pub fn with_music_service(mut self, service: Arc<dyn crate::music::MusicService>) -> Self {
        self.music = Some(service);
        self
    }

    /// Install the analysis queue and its confined decode service, which
    /// analyse only what [`Self::grants`] allows.
    pub fn with_analysis(
        mut self,
        storage: Arc<dyn Storage>,
        media: Arc<dyn crate::analysis::AnalysisMedia>,
    ) -> Self {
        self.analysis = Some(Arc::new(crate::analysis::AnalysisService::new(
            storage,
            media,
            Arc::clone(&self.grants),
            &self.plugins,
        )));
        self
    }

    /// The durable analysis queue, when installed before loading plugins.
    pub fn analysis(&self) -> Option<&Arc<crate::analysis::AnalysisService>> {
        self.analysis.as_ref()
    }

    /// Give the registry the assets directory `host-assets.read-file`
    /// resolves guest names under. Applies to plugins loaded after the
    /// call, like [`Self::with_storage`].
    pub fn with_assets_dir(self, assets_dir: Option<PathBuf>) -> Self {
        self.with_assets(assets_dir.map(|dir| Arc::new(crate::AssetsDir(dir)) as crate::Assets))
    }

    /// Give the registry what `host-assets` and `host-inference` resolve
    /// names through, as [`Self::with_assets_dir`] does for one directory.
    pub fn with_assets(mut self, assets: Option<crate::Assets>) -> Self {
        self.assets = assets;
        self
    }

    /// Give the registry the directory administrators' own models live in.
    /// Applies to plugins loaded after the call, like [`Self::with_assets_dir`].
    pub fn with_models_dir(mut self, models_dir: Option<PathBuf>) -> Self {
        self.model_store = Arc::new(ModelStore::new(models_dir.clone()));
        self.models_dir = models_dir;
        self
    }

    /// The models directory, and downloads into it.
    pub fn model_store(&self) -> &Arc<ModelStore> {
        &self.model_store
    }

    /// Start durable event delivery for the topics [`Self::grants`] opt in,
    /// following them as they change, after attaching storage and before
    /// subscribing to the transient bus. Must be called in a Tokio runtime.
    pub fn with_durable_events(
        mut self,
        retry: crate::DurableEventRetry,
        maintenance: crate::BackgroundTaskHandle,
    ) -> Result<Self, crate::DurableEventConfigError> {
        let Some(storage) = self
            .storage
            .clone()
            .filter(|_| self.events.is_none() && self.durable_dispatcher.is_none())
        else {
            return Err(crate::DurableEventConfigError::Setup);
        };
        let subscriptions = Arc::new(crate::durable_events::DurableSubscriptions::new(&retry)?);
        self.durable_dispatcher = Some(crate::durable_events::spawn(
            &subscriptions,
            retry,
            storage,
            self.plugins_handle(),
            Arc::clone(&self.grants),
            maintenance,
            self.pressure().gate(&crate::pressure::Resource::ALL),
        ));
        self.durable_subscriptions = subscriptions;
        Ok(self)
    }

    /// Subscribe to the transient domain bus. Must be called in a Tokio
    /// runtime. Drops from the bus or a full plugin queue aren't replayed.
    pub fn with_event_bus(mut self, bus: noflex_core::events::DomainEventBus) -> Self {
        if let Some(handle) = self.dispatcher_handle.take() {
            handle.abort();
        }
        self.dispatcher_handle = Some(crate::dispatcher::spawn_on(
            &bus,
            self.plugins_handle(),
            Arc::clone(&self.grants),
            self.durable_subscriptions(),
        ));
        self.events = Some(bus);
        self
    }

    /// Every loaded plugin, in no particular order.
    pub(crate) fn loaded(&self) -> Vec<Arc<LoadedPlugin>> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        guard.values().cloned().collect()
    }

    /// The host's pressure, as the server's monitor judges it.
    pub fn pressure(&self) -> &crate::PressureHandle {
        &self.runtime_config.pressure
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// The shared host-import linker every registered plugin was
    /// instantiated against.
    pub fn linker(&self) -> &Linker<PluginCtx> {
        &self.linker
    }

    /// Load a single plugin from disk and register it. Returns the
    /// `Plugin` snapshot. On duplicate `plugin_id`, the newer one
    /// shadows the older — matching the tiered search-path policy where
    /// user-tier installs shadow system-tier ones.
    ///
    /// Must be called from within a tokio runtime: the plugin's instance
    /// task is spawned eagerly.
    pub fn load_from(&self, path: &Path) -> Result<Plugin, HostError> {
        self.load_from_with_config(path, String::new())
    }

    /// Load a plugin and attach a per-plugin config blob. The blob
    /// is rendered back to the guest through `host-config::read`.
    ///
    /// # Errors
    /// [`HostError::Disabled`] for a plugin [`Self::with_disabled`] names,
    /// before any of it is instantiated; otherwise whatever
    /// [`LoadedPlugin::load_with_context`] rejects it for.
    pub fn load_from_with_config(
        &self,
        path: &Path,
        config_toml: String,
    ) -> Result<Plugin, HostError> {
        self.load_binary(PluginBinary::read(path, None)?, config_toml)
    }

    /// Load with config derived from an earlier inspection, refusing a binary
    /// whose SHA-256 differs from that inspection.
    pub(crate) fn load_from_matching(
        &self,
        path: &Path,
        expected_sha256: &str,
        config_toml: String,
    ) -> Result<Plugin, HostError> {
        self.load_binary(
            PluginBinary::read(path, Some(expected_sha256))?,
            config_toml,
        )
    }

    fn load_binary(
        &self,
        binary: PluginBinary<'_>,
        config_toml: String,
    ) -> Result<Plugin, HostError> {
        let manifest = binary.manifest();
        if self.is_disabled(&manifest.plugin_id) {
            return Err(HostError::Disabled {
                id: manifest.plugin_id.clone(),
            });
        }
        self.check_namespace_claims(manifest, binary.path())?;
        let mut plugin = LoadedPlugin::load_binary(
            &self.engine,
            &self.linker,
            binary,
            config_toml,
            &self.host_services(),
            &self.runtime_config,
        )?;
        let info = Plugin::from(&plugin);
        let id = plugin.id.clone();
        self.record_discovered(
            id.clone(),
            plugin.path.clone(),
            plugin.manifest.clone(),
            plugin.binary_sha256.clone(),
            Some(plugin.exported_hooks.clone()),
        );
        let plugin = {
            let mut guard = self.plugins.write().expect("registry mutex poisoned");
            self.route_budgets.attach(&id, &mut plugin.http_routes);
            let plugin = Arc::new(plugin);
            let old = guard.insert(id.clone(), Arc::clone(&plugin));
            if let Some(reason) =
                crate::providers::dependency_cycle(&guard, self.grants.current().provider_routes())
            {
                if let Some(old) = old {
                    guard.insert(id.clone(), old);
                } else {
                    guard.remove(&id);
                }
                return Err(HostError::Manifest {
                    path: plugin.path.clone(),
                    reason,
                });
            }
            if let Some(old) = old {
                old.retire();
            }
            self.embedder_changed.notify_one();
            plugin
        };
        if (plugin.exports(HookKind::Metadata) || plugin.exports(HookKind::Ratings))
            && let Some(storage) = self.storage.clone()
        {
            let plugin = Arc::clone(&plugin);
            tokio::spawn(async move { attribution::sync(&plugin, storage.as_ref()).await });
        }
        let handles = if plugin.manifest.tasks.is_empty() {
            Vec::new()
        } else {
            scheduler::spawn_for_plugin(
                &plugin,
                self.storage.clone(),
                &self.runtime_config.pressure,
            )
        };
        let mut map = self.task_handles.lock().expect("task handles poisoned");
        if let Some(old) = map.insert(id, handles) {
            for handle in old {
                handle.abort();
            }
        }
        if let Some(bus) = &self.events {
            bus.emit(noflex_core::DomainEvent::PluginLoaded {
                plugin: info.id.clone(),
            });
        }
        Ok(info)
    }

    /// Refuse `manifest` when another loaded plugin claims one of its tag
    /// namespaces. Its own earlier version doesn't count: a reload replaces it.
    fn check_namespace_claims(
        &self,
        manifest: &PluginManifest,
        path: &Path,
    ) -> Result<(), HostError> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        match manifest.contested_namespace(guard.values().map(|other| &other.manifest)) {
            Some((namespace, owner)) => Err(HostError::Manifest {
                path: path.to_path_buf(),
                reason: format!("tag namespace `{namespace}` is claimed by `{owner}`"),
            }),
            None => Ok(()),
        }
    }

    /// The config `host-config.read` hands `manifest`'s plugin: its
    /// config.toml stanza, with each non-secret setting an administrator
    /// set in storage over it and manifest defaults for the rest, and for an
    /// embedder that can run one, the model an administrator chose.
    ///
    /// # Errors
    ///
    /// Storage failing to read the settings.
    pub(crate) async fn config_for(
        &self,
        manifest: &PluginManifest,
    ) -> Result<String, noflex_storage::error::StorageError> {
        let model = self
            .local_model
            .read()
            .expect("registry mutex poisoned")
            .clone();
        self.config_with_model(manifest, model.as_ref()).await
    }

    /// [`Self::config_for`] with `model` in place of the chosen one.
    async fn config_with_model(
        &self,
        manifest: &PluginManifest,
        model: Option<&LocalEmbeddingModel>,
    ) -> Result<String, noflex_storage::error::StorageError> {
        let admin = match &self.storage {
            Some(storage) => storage.plugin_settings(&manifest.plugin_id).await?,
            None => Default::default(),
        };
        let mut base = self
            .config
            .get(&manifest.plugin_id)
            .cloned()
            .unwrap_or_default();
        base.remove(local_model::CONFIG_KEY);
        if let Some(model) = model
            && manifest
                .embedding
                .as_ref()
                .is_some_and(|claim| claim.custom_models)
        {
            base.insert(
                local_model::CONFIG_KEY.to_string(),
                local_model::ConfigTable::new(model).to_toml(),
            );
        }
        Ok(settings::render(manifest, Some(&base), &admin))
    }

    fn host_services(&self) -> crate::plugin::HostServices {
        crate::plugin::HostServices {
            storage: self.storage.clone(),
            media: self.media.clone(),
            music: self.music.clone(),
            analysis: self.analysis.clone(),
            assets: self.assets.clone(),
            models_dir: self.models_dir.clone(),
            events: self.events.clone(),
            providers: crate::providers::ProviderHost::new(&self.plugins, &self.grants),
            grants: Arc::clone(&self.grants),
        }
    }

    /// The model an administrator chose over the embedder's built-in one.
    pub fn local_model(&self) -> Option<LocalEmbeddingModel> {
        self.local_model
            .read()
            .expect("registry mutex poisoned")
            .clone()
    }

    /// Embed with `model`, or with `None` each embedder plugin's built-in model,
    /// reloading the embedders that can run one. Call [`Self::probe_local_model`]
    /// first: this takes the model as given.
    ///
    /// # Errors
    ///
    /// Storage failing to read a plugin's settings, or a reload failing; the
    /// model is chosen regardless and takes effect on the next load.
    pub async fn set_local_model(
        &self,
        model: Option<LocalEmbeddingModel>,
    ) -> Result<(), HostError> {
        *self.local_model.write().expect("registry mutex poisoned") = model;
        let _loading = self.load_lock().await;
        let embedders = self.loaded().into_iter().filter(|plugin| {
            plugin
                .manifest
                .embedding
                .as_ref()
                .is_some_and(|claim| claim.custom_models)
        });
        for plugin in embedders {
            let config = self
                .config_for(&plugin.manifest)
                .await
                .map_err(|e| HostError::Wasm(format!("{}: read settings: {e}", plugin.id)))?;
            self.load_from_matching(&plugin.path, &plugin.binary_sha256, config)?;
        }
        self.inference().drop_loaded(crate::SEARCH_WORKLOAD.id);
        self.embedder_changed.notify_one();
        Ok(())
    }

    /// Runs `model` once in a throwaway instance of the embedder plugin, away
    /// from the one serving searches, and returns it with the dimensions its
    /// vectors measured. Fails unless it ranks a plain search's match first.
    ///
    /// # Errors
    ///
    /// [`ProbeError`], for showing to the administrator who chose the model.
    pub async fn probe_local_model(
        &self,
        mut model: LocalEmbeddingModel,
    ) -> Result<LocalEmbeddingModel, ProbeError> {
        let plugin = self.embedder_plugin().ok_or(ProbeError::NoEmbedder)?;
        if !plugin
            .manifest
            .embedding
            .as_ref()
            .is_some_and(|claim| claim.custom_models)
        {
            return Err(ProbeError::Unsupported);
        }
        model.dimensions = 0;
        let config = self
            .config_with_model(&plugin.manifest, Some(&model))
            .await
            .map_err(|e| ProbeError::Failed(e.to_string()))?;
        let binary = PluginBinary::read(&plugin.path, Some(&plugin.binary_sha256))
            .map_err(|e| ProbeError::Failed(e.to_string()))?;
        let probe = LoadedPlugin::load_binary(
            &self.engine,
            &self.linker,
            binary,
            config,
            &self.host_services(),
            &self.runtime_config,
        )
        .map_err(|e| ProbeError::Failed(e.to_string()))?;
        let vectors = probe
            .call_embed(local_model::probe_inputs())
            .await
            .map_err(|e| ProbeError::Failed(e.to_string()))?
            .map_err(|e| ProbeError::Failed(core_plugin_error(e).to_string()))?;
        model.dimensions = local_model::judge_probe(&vectors)?;
        Ok(model)
    }

    /// Try `model` in the background and, if it passes, make it the one search
    /// uses: saved, in place of an embeddings API, and handed to the embedder.
    /// [`Self::local_model_trial`] follows it. A large model's first load can
    /// outlast any request, so nobody waits on this.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Busy`] while another model is being tried.
    pub fn try_local_model(
        self: &Arc<Self>,
        model: LocalEmbeddingModel,
    ) -> Result<ModelTrial, ProbeError> {
        let trial = ModelTrial {
            model: model.clone(),
            phase: TrialPhase::Testing,
            error: None,
        };
        {
            let mut current = self.trial.lock().expect("registry mutex poisoned");
            if current
                .as_ref()
                .is_some_and(|trial| trial.phase == TrialPhase::Testing)
            {
                return Err(ProbeError::Busy);
            }
            *current = Some(trial.clone());
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let outcome = match this.probe_local_model(model).await {
                Ok(model) => this.adopt_local_model(model).await,
                Err(e) => Err(e.to_string()),
            };
            let mut current = this.trial.lock().expect("registry mutex poisoned");
            if let Some(trial) = current.as_mut() {
                match outcome {
                    Ok(model) => {
                        trial.model = model;
                        trial.phase = TrialPhase::Saved;
                    }
                    Err(error) => {
                        tracing::info!(%error, "embedding: model refused");
                        trial.phase = TrialPhase::Failed;
                        trial.error = Some(error);
                    }
                }
            }
        });
        Ok(trial)
    }

    /// Saves `model` as the one search uses, dropping an embeddings API.
    async fn adopt_local_model(
        &self,
        model: LocalEmbeddingModel,
    ) -> Result<LocalEmbeddingModel, String> {
        let failed = |e: &dyn std::fmt::Display| {
            tracing::warn!(error = %e, "embedding: saving the model failed");
            "the model passed, but saving it failed; see the server log".to_string()
        };
        if let Some(storage) = &self.storage {
            storage
                .set_local_embedding_model(Some(&model))
                .await
                .map_err(|e| failed(&e))?;
            storage
                .set_embedding_endpoint(None)
                .await
                .map_err(|e| failed(&e))?;
        }
        self.set_remote_embedder(None);
        self.set_local_model(Some(model.clone()))
            .await
            .map_err(|e| failed(&e))?;
        Ok(model)
    }

    /// The model being tried, or the last one since the server started.
    pub fn local_model_trial(&self) -> Option<ModelTrial> {
        self.trial.lock().expect("registry mutex poisoned").clone()
    }

    /// The active embedder plugin's own model, as its manifest describes it,
    /// and whether it can run another.
    pub fn builtin_embedding(&self) -> Option<EmbeddingClaim> {
        self.embedder_plugin()
            .and_then(|plugin| plugin.manifest.embedding.clone())
    }

    /// Taken around reading a plugin's config and loading it with that.
    pub(crate) async fn load_lock(&self) -> tokio::sync::MutexGuard<'_, ()> {
        self.load_lock.lock().await
    }

    /// `manifest`'s settings, each resolved to its value and source.
    ///
    /// # Errors
    ///
    /// Storage failing to read the settings.
    pub async fn settings(
        &self,
        manifest: &PluginManifest,
    ) -> Result<Vec<PluginSetting>, SettingsError> {
        let (admin, admin_secrets) = match &self.storage {
            Some(storage) => (
                storage.plugin_settings(&manifest.plugin_id).await?,
                storage
                    .plugin_secret_setting_keys(&manifest.plugin_id)
                    .await?,
            ),
            None => Default::default(),
        };
        Ok(settings::view(
            manifest,
            self.config.get(&manifest.plugin_id),
            &admin,
            &admin_secrets,
            &SecretStore::with_default_tiers(),
        ))
    }

    /// Set or clear several of a loaded plugin's settings at once, then
    /// reload it with them, as plugins may have read their config and
    /// secrets at start. A `None` or empty value clears the key, falling
    /// back to config.toml or a secret file, then the manifest default.
    /// Each secret written is audit-logged against `actor`, without its
    /// value.
    ///
    /// # Errors
    ///
    /// [`SettingsError::is_bad_input`] when `changes` don't fit the
    /// plugin's schema, and nothing is written. Otherwise storage or the
    /// reload failing; a failed reload keeps the values written.
    pub async fn update_settings(
        &self,
        id: &PluginId,
        changes: Vec<(String, Option<String>)>,
        actor: &str,
    ) -> Result<Plugin, SettingsError> {
        let plugin = self.get_plugin(id).ok_or(SettingsError::NotLoaded)?;
        let storage = self.storage.as_ref().ok_or(SettingsError::NoStorage)?;
        let writes = settings::plan(
            &plugin.manifest,
            self.config.get(&id.0),
            &SecretStore::with_default_tiers(),
            changes,
        )?;
        storage.update_plugin_settings(&id.0, &writes).await?;
        for write in writes.iter().filter(|w| w.secret) {
            crate::audit::secret_setting_write(&id.0, &write.key, actor, write.value.is_none());
        }
        let _loading = self.load_lock().await;
        let config = self.config_for(&plugin.manifest).await?;
        Ok(self.load_from_matching(&plugin.path, &plugin.binary_sha256, config)?)
    }

    /// The connections an administrator added to `manifest`'s plugin, each
    /// resolved for clients without its secrets' values.
    ///
    /// # Errors
    ///
    /// Storage failing to read the settings.
    pub async fn connections(
        &self,
        manifest: &PluginManifest,
    ) -> Result<Vec<settings::PluginConnection>, SettingsError> {
        let Some(storage) = &self.storage else {
            return Ok(Vec::new());
        };
        let admin = storage.plugin_settings(&manifest.plugin_id).await?;
        let secrets = storage
            .plugin_secret_setting_keys(&manifest.plugin_id)
            .await?;
        Ok(settings::connections_view(manifest, &admin, &secrets))
    }

    /// Add a connection to a loaded plugin (`id` `None`) or change one, then
    /// reload the plugin with it. Fields left out keep their value; a `None`
    /// or empty value clears one. Secret writes are audit-logged against
    /// `actor`, without their values. Returns the connection's id.
    ///
    /// # Errors
    ///
    /// [`SettingsError::is_bad_input`] when the values don't fit the
    /// plugin's connection schema, and nothing is written. Otherwise storage
    /// or the reload failing; a failed reload keeps the values written.
    pub async fn save_connection(
        &self,
        plugin: &PluginId,
        id: Option<&str>,
        name: &str,
        changes: Vec<(String, Option<String>)>,
        actor: &str,
    ) -> Result<String, SettingsError> {
        let loaded = self.get_plugin(plugin).ok_or(SettingsError::NotLoaded)?;
        let storage = self.storage.as_ref().ok_or(SettingsError::NoStorage)?;
        let _loading = self.load_lock().await;
        let admin = storage.plugin_settings(&plugin.0).await?;
        let secrets = storage.plugin_secret_setting_keys(&plugin.0).await?;
        let (id, writes) =
            settings::plan_connection(&loaded.manifest, &admin, &secrets, id, name, changes)?;
        self.write_and_reload(&loaded, &writes, actor).await?;
        Ok(id)
    }

    /// Delete connection `id` of a loaded plugin, and the secrets it held,
    /// then reload the plugin without it.
    ///
    /// # Errors
    ///
    /// [`SettingsError::UnknownConnection`] when it has no such connection;
    /// otherwise storage or the reload failing.
    pub async fn delete_connection(
        &self,
        plugin: &PluginId,
        id: &str,
        actor: &str,
    ) -> Result<(), SettingsError> {
        let loaded = self.get_plugin(plugin).ok_or(SettingsError::NotLoaded)?;
        let storage = self.storage.as_ref().ok_or(SettingsError::NoStorage)?;
        let _loading = self.load_lock().await;
        let admin = storage.plugin_settings(&plugin.0).await?;
        let writes = settings::plan_connection_delete(&loaded.manifest, &admin, id)?;
        self.write_and_reload(&loaded, &writes, actor).await
    }

    /// Write `writes` for `plugin`, audit the secrets among them, and
    /// reload it. The caller holds the load lock.
    async fn write_and_reload(
        &self,
        plugin: &LoadedPlugin,
        writes: &[noflex_storage::domain::PluginSettingWrite],
        actor: &str,
    ) -> Result<(), SettingsError> {
        let storage = self.storage.as_ref().ok_or(SettingsError::NoStorage)?;
        storage.update_plugin_settings(&plugin.id.0, writes).await?;
        for write in writes.iter().filter(|w| w.secret) {
            crate::audit::secret_setting_write(
                &plugin.id.0,
                &write.key,
                actor,
                write.value.is_none(),
            );
        }
        let config = self.config_for(&plugin.manifest).await?;
        self.load_from_matching(&plugin.path, &plugin.binary_sha256, config)?;
        Ok(())
    }

    pub(crate) fn loaded_matches(
        &self,
        id: &PluginId,
        path: &Path,
        binary_sha256: &str,
        config_toml: &str,
    ) -> bool {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        guard.get(id).is_some_and(|plugin| {
            plugin.path == path
                && plugin.binary_sha256 == binary_sha256
                && plugin.config_toml == config_toml
        })
    }

    /// Remove a plugin from the registry by ID.
    pub fn unload(&self, id: &PluginId) -> bool {
        if let Some(handles) = self
            .task_handles
            .lock()
            .expect("task handles poisoned")
            .remove(id)
        {
            for h in handles {
                h.abort();
            }
        }
        let mut guard = self.plugins.write().expect("registry mutex poisoned");
        let Some(plugin) = guard.remove(id) else {
            return false;
        };
        plugin.retire();
        if let Some(bus) = &self.events {
            bus.emit(noflex_core::DomainEvent::PluginUnloaded {
                plugin: id.0.clone(),
            });
        }
        true
    }

    /// Snapshot of all loaded plugins, in deterministic order by ID.
    pub fn snapshot(&self) -> Vec<Plugin> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        let mut v: Vec<Plugin> = guard.values().map(|p| Plugin::from(p.as_ref())).collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    /// Snapshot of all known plugins — both loaded and disabled — sorted by ID.
    pub fn all_plugins(&self) -> Vec<Plugin> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        let discovered = self.discovered.read().expect("registry mutex poisoned");
        let mut by_id: HashMap<String, Plugin> = guard
            .iter()
            .map(|(id, p)| (id.0.clone(), Plugin::from(p.as_ref())))
            .collect();
        for (id, entry) in discovered.iter() {
            if !by_id.contains_key(&id.0) && self.is_disabled(&id.0) {
                by_id.insert(
                    id.0.clone(),
                    Plugin::from_disabled(id, entry, self.is_disabled_by_config(&id.0)),
                );
            }
        }
        let mut v: Vec<Plugin> = by_id.into_values().collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }

    pub(crate) fn record_discovered(
        &self,
        id: PluginId,
        path: PathBuf,
        manifest: PluginManifest,
        binary_sha256: String,
        hooks: Option<Vec<HookKind>>,
    ) {
        let mut guard = self.discovered.write().expect("registry mutex poisoned");
        let preserved_hooks = match hooks {
            Some(hooks) => hooks,
            None => guard
                .get(&id)
                .map(|existing| existing.hooks.clone())
                .unwrap_or_default(),
        };
        guard.insert(
            id,
            DiscoveredPlugin {
                path,
                manifest,
                binary_sha256,
                hooks: preserved_hooks,
            },
        );
    }

    pub(crate) fn retain_discovered(
        &self,
        on_disk: &HashSet<PluginId>,
        failed_paths: &HashSet<PathBuf>,
    ) {
        let mut guard = self.discovered.write().expect("registry mutex poisoned");
        guard.retain(|id, entry| on_disk.contains(id) || failed_paths.contains(&entry.path));
    }

    /// Enable or disable a known plugin at runtime and persist the choice in
    /// storage. Refuses plugins disabled via server configuration.
    pub async fn set_enabled(&self, id: &PluginId, enabled: bool) -> Result<Plugin, HostError> {
        if self.is_disabled_by_config(&id.0) {
            return Err(HostError::Disabled { id: id.0.clone() });
        }
        let _loading = self.load_lock().await;
        let known = {
            let loaded = self.plugins.read().expect("registry mutex poisoned");
            if let Some(p) = loaded.get(id) {
                Some(DiscoveredPlugin {
                    path: p.path.clone(),
                    manifest: p.manifest.clone(),
                    binary_sha256: p.binary_sha256.clone(),
                    hooks: p.exported_hooks.clone(),
                })
            } else {
                self.discovered
                    .read()
                    .expect("registry mutex poisoned")
                    .get(id)
                    .cloned()
            }
        };
        let entry = known.ok_or_else(|| HostError::Unknown { id: id.0.clone() })?;

        let mut next_disabled = self
            .admin_disabled
            .read()
            .expect("registry mutex poisoned")
            .clone();
        if enabled {
            next_disabled.remove(&id.0);
        } else {
            next_disabled.insert(id.0.clone());
        }
        if let Some(storage) = &self.storage {
            let mut list: Vec<String> = next_disabled.iter().cloned().collect();
            list.sort();
            storage.set_disabled_plugins(list).await?;
        }
        *self
            .admin_disabled
            .write()
            .expect("registry mutex poisoned") = next_disabled;

        if enabled {
            if let Some(loaded) = self.get_plugin(id) {
                return Ok(Plugin::from(loaded.as_ref()));
            }
            let binary = PluginBinary::read(&entry.path, None)?;
            let config = self.config_for(binary.manifest()).await?;
            let info = self.load_binary(binary, config)?;
            if let Some(bus) = &self.lifecycle {
                bus.emit(crate::PluginLifecycleEvent::Loaded {
                    plugin_id: id.clone(),
                    binary_sha256: info.binary_sha256.clone(),
                    hooks: info.hooks.clone(),
                });
            }
            Ok(info)
        } else {
            if self.unload(id)
                && let Some(bus) = &self.lifecycle
            {
                bus.emit(crate::PluginLifecycleEvent::Unloaded {
                    plugin_id: id.clone(),
                    reason: crate::UnloadReason::AdminRequested,
                });
            }
            Ok(Plugin::from_disabled(id, &entry, false))
        }
    }

    /// Re-instantiate an enabled plugin from disk, resetting its circuit
    /// breaker and instance restart counter.
    pub async fn reload(&self, id: &PluginId) -> Result<Plugin, HostError> {
        let _loading = self.load_lock().await;
        if self.is_disabled(&id.0) {
            return Err(HostError::Disabled { id: id.0.clone() });
        }
        let path = {
            let loaded = self.plugins.read().expect("registry mutex poisoned");
            loaded.get(id).map(|p| p.path.clone()).or_else(|| {
                self.discovered
                    .read()
                    .expect("registry mutex poisoned")
                    .get(id)
                    .map(|e| e.path.clone())
            })
        }
        .ok_or_else(|| HostError::Unknown { id: id.0.clone() })?;
        let binary = PluginBinary::read(&path, None)?;
        let config = self.config_for(binary.manifest()).await?;
        let info = self.load_binary(binary, config)?;
        if let Some(bus) = &self.lifecycle {
            bus.emit(crate::PluginLifecycleEvent::Loaded {
                plugin_id: id.clone(),
                binary_sha256: info.binary_sha256.clone(),
                hooks: info.hooks.clone(),
            });
        }
        Ok(info)
    }

    /// Resolve requirements against current routes, generations and health.
    /// A plugin with an unmet required dependency remains loaded, but cannot
    /// receive delegated provider calls until its requirements are met.
    pub fn provider_dependencies(
        &self,
        id: &PluginId,
    ) -> Option<Vec<crate::ProviderDependencyStatus>> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        crate::providers::dependency_status(&guard, self.grants.current().provider_routes(), id)
    }

    /// Lookup a plugin by ID, returning a clone of the public info.
    pub fn get(&self, id: &PluginId) -> Option<Plugin> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        guard.get(id).map(|p| Plugin::from(p.as_ref()))
    }

    /// Lookup the underlying [`LoadedPlugin`] for internal dispatch use.
    /// The arc is cloned so callers can hold it across awaits without
    /// keeping the registry lock held.
    pub fn get_plugin(&self, id: &PluginId) -> Option<Arc<LoadedPlugin>> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        guard.get(id).cloned()
    }

    /// The live plugin map, shared with the domain-event dispatcher.
    pub(crate) fn plugins_handle(&self) -> Arc<RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>> {
        Arc::clone(&self.plugins)
    }

    /// Shared with the transient dispatcher to exclude opted-in topics.
    pub(crate) fn durable_subscriptions(&self) -> Arc<crate::durable_events::DurableSubscriptions> {
        Arc::clone(&self.durable_subscriptions)
    }

    /// Enqueue a dynamic payload for one of a plugin's manifest-registered
    /// background tasks — the host-side entry point for user-initiated
    /// "sync now" flows. Same rules as the guest's `host-tasks.enqueue`
    /// import: the plugin must be loaded and declare the `background`
    /// capability, and `task` must be one of its manifest `[[tasks]]`
    /// names — the scheduler drains the queue per registered name, so an
    /// unregistered name would never drain. The payload persists in
    /// storage and drains FIFO on the plugin's instance.
    pub async fn enqueue_task(
        &self,
        plugin_id: &str,
        task: &str,
        payload: Option<String>,
    ) -> Result<(), HostError> {
        let plugin = self
            .get_plugin(&PluginId(plugin_id.to_string()))
            .ok_or_else(|| HostError::Unknown {
                id: plugin_id.to_string(),
            })?;
        if !crate::manifest::declares_background(&plugin.manifest.capabilities) {
            crate::audit::task_enqueue(plugin_id, task, false);
            return Err(HostError::MissingCapability {
                id: plugin_id.to_string(),
                capability: "background",
            });
        }
        if !plugin.manifest.tasks.iter().any(|t| t.name == task) {
            crate::audit::task_enqueue(plugin_id, task, false);
            let registered = plugin
                .manifest
                .tasks
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(HostError::UnknownTask {
                id: plugin_id.to_string(),
                task: task.to_string(),
                registered,
            });
        }
        if payload
            .as_ref()
            .is_some_and(|payload| payload.len() > crate::dispatch::MAX_TASK_PAYLOAD_BYTES)
        {
            crate::audit::task_enqueue(plugin_id, task, false);
            return Err(HostError::TaskPayloadTooLarge {
                limit_bytes: crate::dispatch::MAX_TASK_PAYLOAD_BYTES,
            });
        }
        let Some(storage) = &self.storage else {
            crate::audit::task_enqueue(plugin_id, task, false);
            return Err(HostError::TaskQueueUnavailable);
        };
        let stored = crate::scheduler::encode_queued(None, payload);
        let result = storage
            .enqueue_plugin_task(plugin_id, task, stored.as_deref())
            .await;
        crate::audit::task_enqueue(plugin_id, task, result.is_ok());
        result.map_err(HostError::from)
    }

    /// Drop `user`'s background chains on `plugin_id`, as when they unlink
    /// from it: an enqueued payload of theirs that already started a chain
    /// stops, and its persisted cursor goes. Returns once no run acting for
    /// them is in flight, or after `wait` at most. A plugin that isn't
    /// loaded has no chain running; one it persisted resumes if it loads.
    pub async fn cancel_user_tasks(
        &self,
        plugin_id: &str,
        user: noflex_core::UserId,
        wait: std::time::Duration,
    ) {
        let Some(plugin) = self.get_plugin(&PluginId(plugin_id.to_string())) else {
            return;
        };
        let acks = plugin.cancel_user_tasks(user);
        drop(plugin);
        if tokio::time::timeout(wait, futures::future::join_all(acks))
            .await
            .is_err()
        {
            tracing::warn!(plugin = plugin_id, %user, "background chains still running after cancel");
        }
    }

    /// IDs of plugins exporting the given hook. Used by the dispatch logic
    /// to fan out search() calls and to drive the priority registry.
    pub fn exporters_of(&self, hook: HookKind) -> Vec<PluginId> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        guard
            .values()
            .filter(|p| p.exports(hook))
            .map(|p| p.id.clone())
            .collect()
    }

    /// The loaded plugins' manifests, highest priority first (their
    /// highest hook priority, then id), which decides whose description of
    /// a namespace or rating source shows when several give one.
    fn by_priority(&self) -> Vec<Arc<LoadedPlugin>> {
        let mut plugins = self.loaded();
        plugins.sort_by(|a, b| {
            let rank = |p: &LoadedPlugin| p.manifest.priority.values().copied().max().unwrap_or(0);
            rank(b).cmp(&rank(a)).then_with(|| a.id.0.cmp(&b.id.0))
        });
        plugins
    }

    /// The community rating sources the loaded plugins rank, in their
    /// order: what a work's single rating is taken from unless
    /// configuration names the sources itself.
    pub fn ranked_rating_sources(&self) -> Vec<String> {
        let mut ranked: Vec<(i32, String)> = Vec::new();
        for plugin in self.by_priority() {
            for source in &plugin.manifest.rating_sources {
                if source.community && !ranked.iter().any(|(_, s)| s == &source.source) {
                    ranked.push((source.rank, source.source.clone()));
                }
            }
        }
        ranked.sort_by_key(|(rank, _)| *rank);
        ranked.into_iter().map(|(_, source)| source).collect()
    }

    /// What runs the models behind `host-inference`.
    pub fn inference(&self) -> &Arc<crate::Inference> {
        &self.runtime_config.inference
    }

    /// Use an embeddings API in place of every embedder plugin, or with `None`
    /// go back to them.
    pub fn set_remote_embedder(&self, embedder: Option<Arc<RemoteEmbedder>>) {
        *self
            .remote_embedder
            .write()
            .expect("registry mutex poisoned") = embedder;
        self.inference().drop_loaded(crate::SEARCH_WORKLOAD.id);
        self.embedder_changed.notify_one();
    }

    /// Whether works' searches are embedded by a model this server runs, rather
    /// than by an embeddings API or a plugin that calls one.
    pub(crate) fn embeds_searches_here(&self) -> bool {
        self.remote_embedder().is_none()
            && self.embedder_plugin().is_some_and(|plugin| {
                crate::dispatch::has_capability(&plugin.manifest.capabilities, "inference.run")
            })
    }

    /// The embeddings API in use, if one is configured.
    pub fn remote_embedder(&self) -> Option<Arc<RemoteEmbedder>> {
        self.remote_embedder
            .read()
            .expect("registry mutex poisoned")
            .clone()
    }

    /// Signalled when the embedder in use may have changed; a permit waits if
    /// nobody is listening yet.
    pub fn embedder_changed(&self) -> Arc<Notify> {
        Arc::clone(&self.embedder_changed)
    }

    /// What the embedder in use stores vectors under: the configured embeddings
    /// API, else the `[embedding]` claim of the highest-priority loaded embedder
    /// plugin, else None. Plugin ordering follows the metadata-candidate rules
    /// (manifest `[priority]` defaults, ties by plugin id); embedders are
    /// work-kind agnostic, so the ranking is hook-level only.
    pub fn embedder_claim(&self) -> Option<EmbeddingClaim> {
        if let Some(remote) = self.remote_embedder() {
            return Some(remote.claim().clone());
        }
        self.embedder_plugin().and_then(|p| p.embedding.clone())
    }

    /// The loaded plugin serving the map behind Photos' Places, if one is:
    /// the first by plugin id, as a server has one map.
    /// The music planner to ask, if one is loaded: the first by id, as an
    /// operator runs one at most.
    pub fn music_planner_plugin(&self) -> Option<Arc<LoadedPlugin>> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        let mut planners: Vec<_> = guard
            .iter()
            .filter(|(_, p)| p.exports(HookKind::MusicPlanner))
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect();
        planners.sort_by(|a, b| a.0.cmp(&b.0));
        planners.into_iter().next().map(|(_, p)| p)
    }

    pub fn map_tiles_plugin(&self) -> Option<Arc<LoadedPlugin>> {
        let guard = self.plugins.read().expect("registry mutex poisoned");
        let mut ids: Vec<&PluginId> = guard
            .iter()
            .filter(|(_, p)| p.exports(HookKind::MapTiles))
            .map(|(id, _)| id)
            .collect();
        ids.sort();
        ids.first().and_then(|id| guard.get(*id).cloned())
    }

    /// The highest-priority loaded plugin exporting the embedder hook.
    /// Ranking comes from a [`PriorityTable`] built over manifest
    /// defaults; when no embedder declares a priority, every exporter is
    /// a candidate (mirroring `MetadataService::candidates`' fallback),
    /// ties broken by plugin id for determinism.
    fn embedder_plugin(&self) -> Option<Arc<LoadedPlugin>> {
        self.embedder_for(EmbeddingPurpose::Works)
    }

    /// [`Self::embedder_plugin`] among those embedding for `purpose`.
    fn embedder_for(&self, purpose: EmbeddingPurpose) -> Option<Arc<LoadedPlugin>> {
        let serves = |p: &LoadedPlugin| {
            p.manifest
                .embedding
                .as_ref()
                .is_some_and(|claim| claim.purpose == purpose)
        };
        let guard = self.plugins.read().expect("registry mutex poisoned");
        let table = PriorityTable::build(
            guard.iter().map(|(id, p)| (id, &p.manifest)),
            &Overrides::default(),
        );
        let mut candidates: Vec<PluginId> = table
            .ranked_hook(HookKind::Embedder)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        if candidates.is_empty() {
            candidates = guard
                .values()
                .filter(|p| p.exports(HookKind::Embedder))
                .map(|p| p.id.clone())
                .collect();
            candidates.sort();
        }
        candidates
            .into_iter()
            .filter_map(|id| guard.get(&id).cloned())
            .find(|p| serves(p))
    }

    /// The claim of the plugin embedding photo-search queries, if one is
    /// loaded. An embeddings API never stands in for it: its vectors must be
    /// the image model's, and photo searches stay on the server.
    pub fn photo_query_claim(&self) -> Option<EmbeddingClaim> {
        self.embedder_for(EmbeddingPurpose::Photos)
            .and_then(|p| p.manifest.embedding.clone())
    }

    /// The claim of the plugin embedding music's queries and tag prompts,
    /// if one is loaded. Like Photos', never an embeddings API's.
    pub fn music_query_claim(&self) -> Option<EmbeddingClaim> {
        self.embedder_for(EmbeddingPurpose::Music)
            .and_then(|p| p.manifest.embedding.clone())
    }
}

/// One completed `embed` batch: the winning plugin's claim plus one
/// vector per input, in input order. Downstream (the embedding
/// worker, the GraphQL search resolver) persists `namespace` and
/// `model_id` alongside every vector.
#[derive(Debug, Clone)]
pub struct EmbedOutcome {
    pub namespace: String,
    pub model_id: String,
    pub vectors: Vec<Vec<f32>>,
}

/// Embed a batch with the highest-priority loaded embedder plugin. Returns
/// Ok(None) when no embedder is loaded (and on empty input, which never
/// dispatches). Batches over [`MAX_EMBED_BATCH`] inputs are a host error — split them caller-side. The guest's vectors
/// are validated against its manifest claim before they reach the
/// caller (see [`LoadedPlugin::call_embed`]).
pub async fn embed_inputs(
    registry: &PluginRegistry,
    inputs: Vec<EmbedInput>,
) -> Result<Option<EmbedOutcome>, HostError> {
    if inputs.is_empty() {
        return Ok(None);
    }
    if inputs.len() > MAX_EMBED_BATCH {
        return Err(HostError::Wasm(format!(
            "embed batch of {} inputs exceeds the {MAX_EMBED_BATCH}-input cap",
            inputs.len()
        )));
    }
    if let Some(remote) = registry.remote_embedder() {
        let vectors = remote.embed(&inputs).await?;
        let claim = remote.claim();
        return Ok(Some(EmbedOutcome {
            namespace: claim.namespace.clone(),
            model_id: claim.model_id.clone(),
            vectors,
        }));
    }
    let Some(plugin) = registry.embedder_plugin() else {
        return Ok(None);
    };
    let claim = plugin.embedding.clone().ok_or_else(|| {
        HostError::Wasm(format!(
            "{}: embedder plugin has no [embedding] claim",
            plugin.id
        ))
    })?;
    let vectors = plugin
        .call_embed(inputs)
        .await?
        .map_err(|e| HostError::Plugin {
            id: plugin.id.0.clone(),
            source: core_plugin_error(e),
        })?;
    Ok(Some(EmbedOutcome {
        namespace: claim.namespace,
        model_id: claim.model_id,
        vectors,
    }))
}

/// Embed a photo-search query with the plugin whose `[embedding]` purpose
/// is `photos`. Ok(None) when none is loaded.
pub async fn embed_photo_query(
    registry: &PluginRegistry,
    query: String,
) -> Result<Option<EmbedOutcome>, HostError> {
    embed_queries_for(registry, EmbeddingPurpose::Photos, vec![query]).await
}

/// Embed music searches or tag prompts, one vector each in order, with the
/// plugin whose `[embedding]` purpose is `music`. Ok(None) when none is
/// loaded. At most 64 texts.
/// What a music planner made of a description, as the host uses it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MusicPlan {
    pub sound: String,
    pub year_from: Option<i32>,
    pub year_to: Option<i32>,
    pub genres: Vec<String>,
    pub moods: Vec<String>,
    pub styles: Vec<String>,
    pub artists: Vec<String>,
    pub exclude_artists: Vec<String>,
    pub title: String,
}

/// What the library holds for a planner to choose among, display names, most
/// common first.
#[derive(Debug, Clone, Default)]
pub struct PlanVocabulary {
    pub genres: Vec<String>,
    pub moods: Vec<String>,
    pub styles: Vec<String>,
}

/// The most of each list a planner is offered.
const MAX_PLAN_VOCABULARY: usize = 200;

/// Ask the highest-priority music planner what `prompt` means. `None` when
/// no planner is loaded; a planner that fails is an error, so the caller can
/// fall back to reading the prompt itself.
pub async fn plan_music(
    registry: &PluginRegistry,
    prompt: &str,
    vocabulary: PlanVocabulary,
) -> Result<Option<MusicPlan>, HostError> {
    let Some(plugin) = registry.music_planner_plugin() else {
        return Ok(None);
    };
    let take = |mut list: Vec<String>| {
        list.truncate(MAX_PLAN_VOCABULARY);
        list
    };
    let request =
        crate::bindings::music_planner::exports::noflex::plugin::music_planner::PlanRequest {
            prompt: prompt.to_string(),
            genres: take(vocabulary.genres),
            moods: take(vocabulary.moods),
            styles: take(vocabulary.styles),
        };
    let plan = plugin
        .call_music_plan(request)
        .await?
        .map_err(|e| HostError::Plugin {
            id: plugin.id.0.clone(),
            source: planner_error(e),
        })?;
    Ok(Some(MusicPlan {
        sound: plan.sound,
        year_from: plan.year_from,
        year_to: plan.year_to,
        genres: plan.genres,
        moods: plan.moods,
        styles: plan.styles,
        artists: plan.artists,
        exclude_artists: plan.exclude_artists,
        title: plan.title,
    }))
}

fn planner_error(
    e: crate::bindings::music_planner::noflex::plugin::types::PluginError,
) -> noflex_core::PluginError {
    use noflex_core::PluginError as Core;

    use crate::bindings::music_planner::noflex::plugin::types::PluginError as Wit;
    match e {
        Wit::Unavailable(m) => Core::Unavailable(m),
        Wit::BadInput(m) => Core::BadInput(m),
        Wit::NotFound => Core::NotFound,
        Wit::RateLimited(s) => Core::RateLimited {
            retry_after_secs: s,
        },
        Wit::Internal(m) | Wit::Trapped(m) | Wit::CapabilityDenied(m) => Core::Internal(m),
    }
}

pub async fn embed_music_texts(
    registry: &PluginRegistry,
    texts: Vec<String>,
) -> Result<Option<EmbedOutcome>, HostError> {
    if texts.len() > MAX_EMBED_BATCH {
        return Err(HostError::Wasm(format!(
            "embed batch of {} inputs exceeds the {MAX_EMBED_BATCH}-input cap",
            texts.len()
        )));
    }
    embed_queries_for(registry, EmbeddingPurpose::Music, texts).await
}

async fn embed_queries_for(
    registry: &PluginRegistry,
    purpose: EmbeddingPurpose,
    queries: Vec<String>,
) -> Result<Option<EmbedOutcome>, HostError> {
    let Some(plugin) = registry.embedder_for(purpose) else {
        return Ok(None);
    };
    let Some(claim) = plugin.manifest.embedding.clone() else {
        return Ok(None);
    };
    let vectors = plugin
        .call_embed(queries.into_iter().map(EmbedInput::Query).collect())
        .await?
        .map_err(|e| HostError::Plugin {
            id: plugin.id.0.clone(),
            source: core_plugin_error(e),
        })?;
    Ok(Some(EmbedOutcome {
        namespace: claim.namespace,
        model_id: claim.model_id,
        vectors,
    }))
}

/// Re-tag the embedder binding's `plugin-error` onto the canonical core
/// type for [`HostError::Plugin`]. Variants core lacks (trapped,
/// capability-denied) fold into `Internal`, keeping the message.
fn core_plugin_error(e: embedder_types::PluginError) -> noflex_core::PluginError {
    use embedder_types::PluginError as Wit;
    use noflex_core::PluginError as Core;
    match e {
        Wit::Unavailable(m) => Core::Unavailable(m),
        Wit::BadInput(m) => Core::BadInput(m),
        Wit::NotFound => Core::NotFound,
        Wit::RateLimited(s) => Core::RateLimited {
            retry_after_secs: s,
        },
        Wit::Internal(m) | Wit::Trapped(m) | Wit::CapabilityDenied(m) => Core::Internal(m),
    }
}

/// Fan out a `SearchQuery` (canonical core type) to every loaded plugin
/// exporting the [`HookKind::Metadata`] hook. Returns the merged list of
/// matches; on a per-plugin dispatch error the plugin is skipped and
/// the error is logged but the search continues.
///
/// Providers are queried concurrently — each plugin's single instance
/// services its own call, and plugins manage their own upstream
/// rate-limiting.
///
/// The two crates that consume this (GraphQL resolvers, the scanner)
/// both want the same fan-out semantics, so it's a free function rather
/// than a method — neither caller holds an exclusive borrow of the
/// registry at call time.
pub async fn metadata_fanout(
    registry: &PluginRegistry,
    query: &noflex_core::providers::SearchQuery,
) -> Vec<noflex_core::providers::MetadataMatch> {
    use noflex_core::providers::MetadataMatch;

    use crate::plugin_types::SearchQuery as WitSearchQuery;

    let ids = registry.exporters_of(HookKind::Metadata);
    if ids.is_empty() {
        return Vec::new();
    }
    let wit_query = WitSearchQuery {
        title: query.title.clone(),
        year: query.year,
        kind: to_wit_kind(query.kind),
        hints: query.hints.clone(),
    };
    let mut calls = Vec::new();
    for id in ids {
        let Some(plugin) = registry.get_plugin(&id) else {
            continue;
        };
        let wit_query = wit_query.clone();
        calls.push(async move { (id, plugin.call_search(wit_query).await) });
    }
    let mut out = Vec::new();
    for (id, result) in futures::future::join_all(calls).await {
        match result {
            Ok(Ok(matches)) => {
                for m in matches {
                    let Some(external_id) = from_wit_id(m.external_id) else {
                        continue;
                    };
                    out.push(MetadataMatch {
                        external_id,
                        kind: query.kind,
                        title: m.title,
                        year: m.year,
                        confidence: m.confidence,
                        provider: id.0.clone(),
                    });
                }
            }
            Ok(Err(e)) => {
                tracing::warn!(plugin = %id.0, error = ?e, "metadata fanout: plugin returned error");
            }
            Err(e) => {
                tracing::warn!(plugin = %id.0, error = %e, "metadata fanout: dispatch failed");
            }
        }
    }
    out
}

/// Retries of one candidate's `fetch` while its call queue is full, and the
/// pause before the first retry (doubled per attempt).
const OVERLOADED_RETRIES: u32 = 4;
const OVERLOADED_BACKOFF: std::time::Duration = std::time::Duration::from_millis(100);

/// Fetch full metadata for a work from the first candidate plugin that
/// succeeds. Provider-exclusive per the architecture invariants: exactly
/// one provider supplies a work's fields; the next candidate is tried
/// only when the current one's fetch() fails (dispatch error or plugin
/// error — both logged). `external_ids` are tried in order against each
/// candidate. Returns the winning plugin id and payload, or None when
/// every candidate failed for every id.
///
/// [`HostError::Overloaded`] is not a fetch failure — the fetch never ran —
/// so it does not advance to a lower-priority provider: the candidate is
/// retried with backoff, and if it stays overloaded the walk stops and
/// returns `None`, leaving the work to a later attempt rather than letting
/// a transient queue spike pick its provider. A candidate answering
/// `rate-limited` stops the walk the same way, without retries.
pub async fn metadata_fetch(
    registry: &PluginRegistry,
    candidates: &[PluginId],
    external_ids: &[noflex_core::ExternalId],
) -> Option<(PluginId, noflex_core::providers::MetadataPayload)> {
    for id in candidates {
        let Some(plugin) = registry.get_plugin(id) else {
            continue;
        };
        for external_id in external_ids {
            let wit_id = to_wit_id(external_id);
            let mut backoff = OVERLOADED_BACKOFF;
            let mut attempt = 0;
            let outcome = loop {
                match plugin.call_fetch(wit_id.clone()).await {
                    Err(HostError::Overloaded { .. }) if attempt < OVERLOADED_RETRIES => {
                        attempt += 1;
                        tokio::time::sleep(backoff).await;
                        backoff *= 2;
                    }
                    outcome => break outcome,
                }
            };
            match outcome {
                Ok(Ok(payload)) => {
                    return Some((id.clone(), metadata_payload_from_wit(payload)));
                }
                Ok(Err(crate::plugin_types::PluginError::RateLimited(retry_after_secs))) => {
                    tracing::warn!(plugin = %id.0, retry_after_secs,
                        "metadata fetch: provider rate-limited; not falling back");
                    return None;
                }
                Ok(Err(e)) => {
                    tracing::warn!(plugin = %id.0, error = ?e, "metadata fetch: plugin returned error");
                }
                Err(e @ HostError::Overloaded { .. }) => {
                    tracing::warn!(plugin = %id.0, error = %e,
                        "metadata fetch: provider stayed overloaded; not falling back");
                    return None;
                }
                Err(e) => {
                    tracing::warn!(plugin = %id.0, error = %e, "metadata fetch: dispatch failed");
                }
            }
        }
    }
    None
}

/// Convert a WIT metadata payload into the canonical core type. Shared
/// by [`metadata_fetch`] and the GraphQL `identifyWork` path, which
/// calls one provider explicitly rather than walking candidates.
pub fn metadata_payload_from_wit(
    payload: crate::plugin_metadata::MetadataPayload,
) -> noflex_core::providers::MetadataPayload {
    use noflex_core::providers::{MetadataPayload, Rating, metadata::MetadataImage};

    MetadataPayload {
        external_ids: from_wit_ids(payload.external_ids),
        title: payload.title,
        sort_title: payload.sort_title,
        original_title: payload.original_title,
        year: payload.year,
        release_date: payload.release_date,
        overview: payload.overview,
        tagline: payload.tagline,
        runtime_ms: payload.runtime_ms,
        genres: payload.genres,
        studios: payload.studios,
        people: payload
            .people
            .into_iter()
            .map(metadata_person_from_wit)
            .collect(),
        images: payload
            .images
            .into_iter()
            .map(|i| MetadataImage {
                kind: from_wit_image_kind(i.kind),
                url: i.url,
                language: i.language,
                width: i.width,
                height: i.height,
            })
            .collect(),
        rating: payload.rating,
        ratings: payload
            .ratings
            .into_iter()
            .map(|r| Rating {
                source: r.source,
                value: r.value,
                scale: r.scale,
                votes: r.votes,
            })
            .collect(),
        original_language: payload.original_language,
        origin_countries: payload.origin_countries,
        keywords: payload.keywords,
        budget_usd: payload.budget_usd,
        book: payload.book.map(from_wit_book),
        album_type: payload.album_type.map(from_wit_album_type),
        overview_source: payload.overview_source.and_then(|source| {
            noflex_core::providers::TextSource {
                name: source.name,
                url: source.url,
                license: source.license,
                license_url: source.license_url,
            }
            .sanitized()
        }),
    }
}

fn from_wit_album_type(kind: crate::plugin_types::AlbumType) -> noflex_core::AlbumType {
    use noflex_core::AlbumType;

    use crate::plugin_types::AlbumType as Wit;
    match kind {
        Wit::Album => AlbumType::Album,
        Wit::Ep => AlbumType::Ep,
        Wit::Single => AlbumType::Single,
        Wit::Compilation => AlbumType::Compilation,
        Wit::Live => AlbumType::Live,
        Wit::Soundtrack => AlbumType::Soundtrack,
        Wit::Remix => AlbumType::Remix,
        Wit::Other => AlbumType::Other,
    }
}

/// A person a metadata plugin credited or described.
pub(crate) fn metadata_person_from_wit(
    p: crate::plugin_types::MetadataPerson,
) -> noflex_core::providers::MetadataPerson {
    noflex_core::providers::MetadataPerson {
        name: p.name,
        role: p.role,
        character: p.character,
        external_ids: from_wit_ids(p.external_ids),
        details: noflex_core::providers::PersonDetails {
            biography: p.biography,
            born: p.born,
            died: p.died,
            birthplace: p.birthplace,
        },
    }
}

fn from_wit_book(book: crate::plugin_types::BookDetails) -> noflex_core::providers::BookDetails {
    use noflex_core::providers::{BookDetails, BookSeries, ChapterMark};
    BookDetails {
        subtitle: book.subtitle,
        series: book
            .series
            .into_iter()
            .map(|s| BookSeries {
                name: s.name,
                position: s.position,
                external_ids: from_wit_ids(s.external_ids),
            })
            .collect(),
        publisher: book.publisher,
        imprint: book.imprint,
        language: book.language,
        original_publication_date: book.original_publication_date,
        edition_title: book.edition_title,
        page_count: book.page_count,
        abridged: book.abridged,
        dramatized: book.dramatized,
        chapters: book
            .chapters
            .into_iter()
            .map(|c| ChapterMark {
                title: c.title,
                start_ms: c.start_ms,
                length_ms: c.length_ms,
            })
            .collect(),
        chapters_runtime_ms: book.chapters_runtime_ms,
        chapters_lead_in_ms: book.chapters_lead_in_ms,
        chapters_lead_out_ms: book.chapters_lead_out_ms,
    }
}

pub(crate) fn to_wit_kind(k: noflex_core::model::WorkKind) -> crate::plugin_types::WorkKind {
    use noflex_core::model::WorkKind;

    use crate::plugin_types::WorkKind as WitWorkKind;
    match k {
        WorkKind::Movie => WitWorkKind::Movie,
        WorkKind::Series => WitWorkKind::Series,
        WorkKind::Season => WitWorkKind::Season,
        WorkKind::Episode => WitWorkKind::Episode,
        WorkKind::Album => WitWorkKind::Album,
        WorkKind::Track => WitWorkKind::Track,
        WorkKind::Artist => WitWorkKind::Artist,
        WorkKind::AudioBook => WitWorkKind::AudioBook,
        WorkKind::Photo => WitWorkKind::Photo,
        WorkKind::Book => WitWorkKind::Book,
    }
}

/// An id a plugin answered with, as the host keeps it: normalized, or
/// `None` when it isn't one.
pub(crate) fn from_wit_id(id: crate::plugin_types::ExternalId) -> Option<noflex_core::ExternalId> {
    noflex_core::ExternalId::new(id.namespace, id.value).normalized()
}

/// [`from_wit_id`] for each of `ids`, those that aren't ids and repeats left
/// out.
pub(crate) fn from_wit_ids(
    ids: impl IntoIterator<Item = crate::plugin_types::ExternalId>,
) -> Vec<noflex_core::ExternalId> {
    noflex_core::ExternalId::normalize_all(
        ids.into_iter()
            .map(|id| noflex_core::ExternalId::new(id.namespace, id.value)),
    )
}

/// An id as plugins take it. Public so the GraphQL `identifyWork` mutation
/// can build the id for an explicit single-provider fetch.
pub fn to_wit_id(id: &noflex_core::ExternalId) -> crate::plugin_types::ExternalId {
    crate::plugin_types::ExternalId {
        namespace: id.namespace.clone(),
        value: id.value.clone(),
    }
}

fn from_wit_image_kind(k: crate::plugin_types::ImageKind) -> noflex_core::model::ImageKind {
    use noflex_core::model::ImageKind;

    use crate::plugin_types::ImageKind as WitImageKind;
    match k {
        WitImageKind::Primary => ImageKind::Primary,
        WitImageKind::Backdrop => ImageKind::Backdrop,
        WitImageKind::Banner => ImageKind::Banner,
        WitImageKind::Thumb => ImageKind::Thumb,
        WitImageKind::Logo => ImageKind::Logo,
        WitImageKind::Disc => ImageKind::Disc,
        WitImageKind::Box => ImageKind::Box,
        WitImageKind::Menu => ImageKind::Menu,
        WitImageKind::Chapter => ImageKind::Chapter,
        WitImageKind::Art => ImageKind::Art,
    }
}

impl noflex_core::Vocabulary for PluginRegistry {
    fn namespace(&self, namespace: &str) -> Option<noflex_core::IdNamespace> {
        self.by_priority()
            .iter()
            .find_map(|p| {
                p.manifest
                    .id_namespaces
                    .iter()
                    .find(|n| n.namespace == namespace)
                    .map(|n| n.described.clone())
            })
            .or_else(|| noflex_core::external_id::core_namespace(namespace))
    }

    fn rating_source(&self, source: &str) -> Option<noflex_core::RatingSourceInfo> {
        self.by_priority().iter().find_map(|p| {
            p.manifest
                .rating_sources
                .iter()
                .find(|r| r.source == source)
                .map(|r| r.shown.clone())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EngineConfig, engine::build_engine};

    #[test]
    fn empty_registry_has_no_plugins() {
        let engine = build_engine(&EngineConfig::default()).unwrap();
        let reg = PluginRegistry::new(engine).unwrap();
        assert!(reg.snapshot().is_empty());
    }
}
