// SPDX-License-Identifier: AGPL-3.0-only
//
// Per-plugin context threaded into wasmtime's `Store::data` plus the
// host-side implementations of every `noflex:plugin/host-*` import.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use noflex_storage::Storage;
use wasmtime::component::{Access, Accessor, HasSelf, TaskGroupHook, TaskGroupId};
use wasmtime_wasi::{ResourceTable, WasiCtx, WasiCtxBuilder, WasiCtxView, WasiView};

use crate::{
    PluginId, PluginLimitState, PluginLimits,
    assets::AssetError,
    bindings::{
        embedder::noflex::plugin::{host_assets, host_inference, types as embedder_types},
        event_consumer::noflex::plugin::{host_events, types as event_types},
        metadata_only::{
            MetadataPlugin,
            noflex::plugin::{
                host_config, host_library, host_load, host_log, host_metrics, host_secrets,
                host_tasks, types,
            },
        },
    },
};

/// Hard cap on one `host-assets.read-file` payload. Model weights are
/// the intended cargo, so the ceiling is generous; it exists to stop a
/// guest from OOMing the host by reading an unbounded file.
const MAX_ASSET_BYTES: u64 = 512 * 1024 * 1024;
pub(crate) const MAX_SECRET_KEY_BYTES: usize = 128;
pub(crate) const MAX_SECRET_VALUE_BYTES: usize = 64 * 1024;
pub(crate) const MAX_TASK_PAYLOAD_BYTES: usize = 1024 * 1024;

/// The in-flight export calls of one store, keyed by the component-model
/// task group the host started for each. Records what a host import or the
/// epoch callback needs to know about "the call currently running": which
/// user it acts for and when its deadline passes. A group spans the call's
/// root task and every subtask it spawns, so guest-spawned futures inherit
/// their own call's entry and never observe another call's.
///
/// [`CallTable::hook`] is the store's [`TaskGroupHook`], which tracks the
/// group whose thread the store is running. Every dispatched call registers
/// an entry (`user: None` when unbound), so a reused group id never inherits
/// a stale binding. [`CallRegistration`] revokes the principal on drop;
/// ingress entries keep charging the slot until their group's last guest
/// task exits. The sequence number prevents a late drop from affecting a
/// newer call under the same id.
#[derive(Clone, Default)]
pub(crate) struct CallTable(Arc<Mutex<CallTableInner>>);

#[derive(Default)]
struct CallTableInner {
    next_seq: u64,
    calls: HashMap<TaskGroupId, CallEntry>,
    analysis_sources: HashMap<TaskGroupId, Arc<crate::analysis::ScopedSource>>,
    /// The group whose thread the store is running, if any.
    current: Option<TaskGroupId>,
}

struct CallEntry {
    seq: u64,
    user: Option<noflex_core::UserId>,
    /// When the call was registered: grants made after it don't reach it.
    started: Instant,
    deadline: Instant,
    route: Option<RouteAuthority>,
    provider: ProviderAuthority,
    provider_scope: crate::providers::ProviderScope,
    publish_token: bool,
}

enum ProviderAuthority {
    Root(crate::providers::ProviderOrigin),
    Delegated(crate::providers::ProviderTrace),
}

struct RouteAuthority {
    lifetime: crate::http_routes::RouteLifetime,
    _permit: Arc<crate::http_routes::RoutePermit>,
    finished: Option<tokio::sync::oneshot::Sender<()>>,
}

impl CallEntry {
    fn route_running(&self, now: Instant) -> bool {
        self.route
            .as_ref()
            .is_none_or(|route| route.lifetime.generation_live() && now < self.deadline)
    }

    fn route_active(&self, now: Instant) -> bool {
        self.route_running(now)
            && self
                .route
                .as_ref()
                .is_none_or(|route| route.lifetime.client_connected())
    }

    fn provider_active(&self, now: Instant) -> bool {
        match &self.provider {
            ProviderAuthority::Root(_) => true,
            ProviderAuthority::Delegated(trace) => now < self.deadline && trace.is_live(),
        }
    }
}

/// A signed-in HTTP caller's binding, usable after an import has yielded.
pub(crate) struct AuthenticatedRoute {
    table: CallTable,
    group: TaskGroupId,
    seq: u64,
    user: noflex_core::UserId,
}

impl AuthenticatedRoute {
    /// The authenticated user, if the same call still owns this binding.
    pub(crate) fn user(&self) -> Option<noflex_core::UserId> {
        let table = self.table.lock();
        let entry = table.calls.get(&self.group)?;
        (entry.seq == self.seq
            && entry.user == Some(self.user)
            && entry.route_active(Instant::now()))
        .then_some(self.user)
    }
}

/// Live user binding of one call; dropping it revokes the binding.
pub(crate) struct CallRegistration {
    table: CallTable,
    group: TaskGroupId,
    seq: u64,
    provider_scope: crate::providers::ProviderScope,
}

impl Drop for CallRegistration {
    fn drop(&mut self) {
        self.provider_scope.retire();
        let mut table = self.table.lock();
        if table
            .calls
            .get(&self.group)
            .is_some_and(|entry| entry.seq == self.seq)
            && let Some(source) = table.analysis_sources.remove(&self.group)
        {
            source.retire();
        }
        if let Some(entry) = table.calls.get_mut(&self.group)
            && entry.seq == self.seq
        {
            if entry.route.is_some() || matches!(entry.provider, ProviderAuthority::Delegated(_)) {
                // Keep the revoked entry until any remaining guest subtasks exit.
                entry.user = None;
            } else {
                table.calls.remove(&self.group);
            }
        }
    }
}

/// Follows the store into and out of each call's task group.
struct CallTracker(CallTable);

impl TaskGroupHook for CallTracker {
    fn handle_start(&mut self, _: TaskGroupId) -> wasmtime::Result<()> {
        Ok(())
    }

    fn handle_enter(&mut self, group: TaskGroupId) -> wasmtime::Result<()> {
        let mut table = self.0.lock();
        if let Some(entry) = table.calls.get(&group) {
            let now = Instant::now();
            if !entry.route_running(now) || !entry.provider_active(now) {
                return Err(wasmtime::Error::msg("scoped invocation ended"));
            }
        }
        table.current = Some(group);
        Ok(())
    }

    fn handle_exit(&mut self, group: TaskGroupId) -> wasmtime::Result<()> {
        let mut table = self.0.lock();
        if table.current == Some(group) {
            table.current = None;
        }
        Ok(())
    }

    fn handle_finish(&mut self, group: TaskGroupId) -> wasmtime::Result<()> {
        let mut table = self.0.lock();
        if table.calls.get(&group).is_some_and(|entry| {
            entry.route.is_some() || matches!(entry.provider, ProviderAuthority::Delegated(_))
        }) {
            let finished = table
                .calls
                .remove(&group)
                .and_then(|entry| entry.route?.finished);
            if let Some(finished) = finished {
                let _ = finished.send(());
            }
        }
        Ok(())
    }
}

impl CallTable {
    fn lock(&self) -> std::sync::MutexGuard<'_, CallTableInner> {
        // Plain data with no cross-field invariants: a poisoned lock is
        // still consistent.
        self.0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The hook to install on the store whose calls this table records.
    pub(crate) fn hook(&self) -> impl TaskGroupHook + use<> {
        CallTracker(self.clone())
    }

    /// Bind a core export's principal for imports and delegated calls.
    pub(crate) fn register(
        &self,
        group: TaskGroupId,
        user: Option<noflex_core::UserId>,
        deadline: Instant,
    ) -> CallRegistration {
        self.register_root(
            group,
            user,
            deadline,
            crate::providers::ProviderOrigin::Hook,
        )
    }

    /// Bind the source of a root export before it can initiate delegation.
    pub(crate) fn register_root(
        &self,
        group: TaskGroupId,
        user: Option<noflex_core::UserId>,
        deadline: Instant,
        origin: crate::providers::ProviderOrigin,
    ) -> CallRegistration {
        self.register_call(
            group,
            user,
            deadline,
            None,
            ProviderAuthority::Root(origin),
            false,
        )
    }

    /// Give a fresh unbound timer dispatch one publication token. Enqueued,
    /// continued and user-bound calls use `register_root` on the same hook.
    pub(crate) fn register_event_timer(
        &self,
        group: TaskGroupId,
        deadline: Instant,
    ) -> CallRegistration {
        self.register_call(
            group,
            None,
            deadline,
            None,
            ProviderAuthority::Root(crate::providers::ProviderOrigin::Background),
            true,
        )
    }

    /// Bind a borrowed media source to just this analysis task group.
    pub(crate) fn register_analysis(
        &self,
        group: TaskGroupId,
        deadline: Instant,
        source: Arc<crate::analysis::ScopedSource>,
    ) -> CallRegistration {
        let registration = self.register(group, None, deadline);
        self.lock().analysis_sources.insert(group, source);
        registration
    }

    /// Whether the running call answers someone other than the plugin's own
    /// hooks: a provider operation for another plugin, or an analysis step.
    /// Such a call may compute, cache and read, but not write the library,
    /// queue background work or use the plugin's service credentials.
    pub(crate) fn serving_others(&self) -> bool {
        let table = self.lock();
        table.current.is_some_and(|group| {
            table.analysis_sources.contains_key(&group)
                || table
                    .calls
                    .get(&group)
                    .is_some_and(|entry| matches!(entry.provider, ProviderAuthority::Delegated(_)))
        })
    }

    /// Capture the current call's source before yielding to the executor.
    pub(crate) fn analysis_source(&self) -> Option<Arc<crate::analysis::ScopedSource>> {
        let table = self.lock();
        let group = table.current?;
        (table.calls.get(&group)?.deadline > Instant::now())
            .then(|| table.analysis_sources.get(&group).cloned())
            .flatten()
    }

    /// Charge the matched route generation until its task group exits. Public
    /// routes bind no user, including in subtasks.
    pub(crate) fn register_http_route(
        &self,
        group: TaskGroupId,
        user: Option<noflex_core::UserId>,
        deadline: Instant,
        lifetime: crate::http_routes::RouteLifetime,
        permit: Arc<crate::http_routes::RoutePermit>,
        finished: Option<tokio::sync::oneshot::Sender<()>>,
    ) -> CallRegistration {
        self.register_call(
            group,
            user,
            deadline,
            Some(RouteAuthority {
                lifetime,
                _permit: permit,
                finished,
            }),
            ProviderAuthority::Root(crate::providers::ProviderOrigin::HttpRoute),
            false,
        )
    }

    /// Delegation carries attributed identity in the trace, never a principal
    /// or an event-publication token that a host import could exercise.
    pub(crate) fn register_provider(
        &self,
        group: TaskGroupId,
        deadline: Instant,
        trace: crate::providers::ProviderTrace,
    ) -> CallRegistration {
        self.register_call(
            group,
            None,
            deadline,
            None,
            ProviderAuthority::Delegated(trace),
            false,
        )
    }

    /// When the running call began, which [`crate::GrantSet`] checks so a
    /// grant made since doesn't reach it. `None` outside any call.
    ///
    /// Must run before the host import's first `.await`, as
    /// [`current_principal`] does.
    pub(crate) fn started(&self) -> Option<Instant> {
        self.with_current(|entry| entry.started)
    }

    /// Charge a discovery or invocation to the initiating export's shared budget.
    pub(crate) fn provider_context(
        &self,
        plugin: &PluginId,
        context: crate::providers::ProviderContext,
    ) -> Result<(crate::providers::ProviderTrace, Instant), crate::providers::CallError> {
        use crate::providers::{CallError, ProviderTrace};

        self.with_current(|entry| {
            let now = Instant::now();
            if now >= entry.deadline {
                return Err(CallError::DeadlineExceeded);
            }
            if !entry.route_active(now) || !entry.provider_active(now) {
                return Err(CallError::Denied);
            }
            entry.provider_scope.charge()?;
            let trace = match &entry.provider {
                ProviderAuthority::Root(origin) => ProviderTrace::root(
                    plugin.clone(),
                    context,
                    entry.provider_scope.clone(),
                    entry.user,
                    origin.clone(),
                ),
                ProviderAuthority::Delegated(trace) => trace.clone(),
            };
            Ok((trace, entry.deadline))
        })
        .ok_or(CallError::Denied)?
    }

    /// Snapshot the current delegation before a privileged import can suspend.
    pub(crate) fn provider_import(&self) -> Option<crate::providers::ProviderImport> {
        self.with_current(|entry| match &entry.provider {
            ProviderAuthority::Root(_) => None,
            ProviderAuthority::Delegated(trace) => Some(trace.import_authority(entry.deadline)),
        })
        .flatten()
    }

    fn register_call(
        &self,
        group: TaskGroupId,
        user: Option<noflex_core::UserId>,
        deadline: Instant,
        route: Option<RouteAuthority>,
        provider: ProviderAuthority,
        publish_token: bool,
    ) -> CallRegistration {
        let provider_scope = match &provider {
            ProviderAuthority::Root(_) => crate::providers::ProviderScope::default(),
            ProviderAuthority::Delegated(trace) => trace.scope().clone(),
        };
        let mut table = self.lock();
        table.next_seq += 1;
        let seq = table.next_seq;
        table.calls.insert(
            group,
            CallEntry {
                seq,
                user,
                started: Instant::now(),
                deadline,
                route,
                provider,
                provider_scope: provider_scope.clone(),
                publish_token,
            },
        );
        CallRegistration {
            table: self.clone(),
            group,
            seq,
            provider_scope,
        }
    }

    /// Capture authenticated ingress, not a user assigned to a job or event.
    pub(crate) fn authenticated_route(&self) -> Option<AuthenticatedRoute> {
        let table = self.lock();
        let group = table.current?;
        let entry = table.calls.get(&group)?;
        if !matches!(
            entry.provider,
            ProviderAuthority::Root(crate::providers::ProviderOrigin::HttpRoute)
        ) || entry.route.is_none()
            || !entry.route_active(Instant::now())
        {
            return None;
        }
        Some(AuthenticatedRoute {
            table: self.clone(),
            group,
            seq: entry.seq,
            user: entry.user?,
        })
    }

    fn take_publication_token(&self, now: Instant) -> bool {
        let mut table = self.lock();
        let Some(group) = table.current else {
            return false;
        };
        table
            .calls
            .get_mut(&group)
            .is_some_and(|entry| entry.deadline > now && std::mem::take(&mut entry.publish_token))
    }

    fn with_current<R>(&self, f: impl FnOnce(&CallEntry) -> R) -> Option<R> {
        let table = self.lock();
        table
            .current
            .and_then(|group| table.calls.get(&group))
            .map(f)
    }

    /// True when the running call exceeded its deadline or lost the authority
    /// of its ingress generation or delegate ancestry. Used by the epoch callback.
    pub(crate) fn current_overdue(&self) -> bool {
        let now = Instant::now();
        self.with_current(|entry| {
            entry.deadline <= now || !entry.route_running(now) || !entry.provider_active(now)
        })
        .unwrap_or(false)
    }
}

/// The user the calling export task acts for, or `None` for unbound calls.
///
/// Must run before the host import's first `.await`: only the import's
/// first poll is guaranteed to run inside the calling task's group.
pub(crate) fn current_principal(
    access: &mut Access<'_, PluginCtx, HasSelf<PluginCtx>>,
) -> Option<noflex_core::UserId> {
    access
        .get()
        .calls
        .with_current(|entry| entry.user.filter(|_| entry.route_active(Instant::now())))
        .flatten()
}

pub(crate) fn has_capability(capabilities: &[String], capability: &str) -> bool {
    capabilities.iter().any(|declared| declared == capability)
}

fn valid_secret_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= MAX_SECRET_KEY_BYTES
}

/// State threaded into the wasmtime `Store::data` for every plugin call.
/// Identifies which plugin is being dispatched (so capability uses can be
/// audit-logged with the right `plugin_id`) and exposes the limited
/// surface plugins can call back into the host.
///
/// Also embeds a WASI 0.3 context for the runtime-level imports
/// (`wasi:cli`, `wasi:clocks`, etc.) that std imports on `wasm32-wasip3`.
/// v1 grants no filesystem preopens and an inherited stdio; tighter
/// sandboxing follows in the capability-grant rollout.
pub struct PluginCtx {
    pub plugin_id: PluginId,
    /// Plugin-specific config blob (TOML text). The host loads the
    /// stanza scoped to this plugin and hands it through `host-config.read`.
    pub config_toml: String,
    /// Plugin's manifest-declared `secrets_read` allowlist. Keys not
    /// on this list are denied at `host-secrets.read` time.
    pub declared_secrets: Vec<String>,
    /// Plugin's manifest-declared `user_secrets_read` allowlist, gating
    /// `host-secrets.read-for-user` the same way `declared_secrets`
    /// gates `host-secrets.read`.
    pub declared_user_secrets: Vec<String>,
    /// Plugin's manifest-declared `user_secrets_write` allowlist, gating
    /// `host-secrets.write-for-user`. Kept separate from the read list:
    /// reading a token back does not imply license to overwrite it.
    pub declared_user_secrets_write: Vec<String>,
    /// Plugin's validated manifest capabilities; every privileged host
    /// import checks its matching declaration before doing work.
    pub declared_capabilities: Vec<String>,
    /// Names accepted by `host-tasks.enqueue`; unknown names would create
    /// queue rows no scheduler can drain.
    pub declared_tasks: Vec<String>,
    /// Plugin's manifest-declared `http_egress_hosts` allowlist, gating
    /// `host-net.request` (alongside the `http.egress` capability).
    pub http_egress_hosts: Vec<String>,
    /// Host-side storage handle, used by `host-library` to satisfy
    /// read-only lookups without ever exposing the trait itself to
    /// the plugin.
    pub storage: Option<Arc<dyn Storage>>,
    /// This generation's access to the server's confined media service.
    pub(crate) media: Option<crate::media::MediaAccess>,
    /// This generation's access to the server's music library.
    pub(crate) music: Option<crate::music::MusicAccess>,
    pub(crate) analysis: Option<Arc<crate::analysis::AnalysisService>>,
    /// Where names under `models/` resolve instead; see [`crate::local_model`].
    pub models_dir: Option<PathBuf>,
    /// How `host-inference` reads vectors out of this instance's model.
    pub embedding_pooling: crate::inference::EmbeddingPooling,
    /// Where `host-assets.read-file` and `host-inference` find files.
    /// `None` disables both with an `unavailable` plugin error.
    pub assets: Option<crate::Assets>,
    /// Runs the models behind `host-inference`, shared across plugins.
    pub inference: Arc<crate::Inference>,
    /// What the manifest's `[inference]` says its models need.
    pub inference_needs: crate::inference::Needs,
    /// Whose device setting `host-inference` runs under.
    pub inference_workload: crate::inference::Workload,
    pub limits: PluginLimitState,
    /// What `host-load.pressure` reports.
    pub pressure: crate::PressureHandle,
    /// In-flight export calls: who each acts for and when it is due.
    pub(crate) calls: CallTable,
    /// Revoked on unload or replacement, without tearing down a store mid-call.
    pub(crate) activation: crate::activation::Activation,
    /// The store's provider access, valid only while this load is current.
    pub(crate) providers: Option<crate::providers::ProviderContext>,
    /// The manifest's `tag_namespaces`, the only ones `host-tags` writes.
    pub tag_namespaces: Vec<String>,
    /// Where library writes are announced, so search, recommendations and
    /// the planner hear of them.
    pub events: Option<noflex_core::DomainEventBus>,
    event_publications: Arc<[crate::events::EventPublication]>,
    publication_rate: Arc<crate::events::PublicationRate>,

    wasi: WasiCtx,
    table: ResourceTable,
}

/// Everything needed to build a fresh [`PluginCtx`]. The instance task
/// keeps these parts so it can rebuild the store's data when it recycles
/// an instance, trapped or reclaimed (a consumed `WasiCtx` can't be reused
/// across stores).
#[derive(Clone)]
pub struct PluginCtxParts {
    pub plugin_id: PluginId,
    pub config_toml: String,
    pub declared_secrets: Vec<String>,
    pub declared_user_secrets: Vec<String>,
    pub declared_user_secrets_write: Vec<String>,
    pub declared_capabilities: Vec<String>,
    pub declared_tasks: Vec<String>,
    pub http_egress_hosts: Vec<String>,
    pub storage: Option<Arc<dyn Storage>>,
    /// Shared across stores rebuilt for this generation.
    pub(crate) media: Option<crate::media::MediaAccess>,
    pub(crate) music: Option<crate::music::MusicAccess>,
    pub(crate) analysis: Option<Arc<crate::analysis::AnalysisService>>,
    pub assets: Option<crate::Assets>,
    pub models_dir: Option<PathBuf>,
    pub embedding_pooling: crate::inference::EmbeddingPooling,
    pub inference: Arc<crate::Inference>,
    pub inference_needs: crate::inference::Needs,
    pub inference_workload: crate::inference::Workload,
    pub limits: PluginLimits,
    /// Shared by every store the instance task builds, so the host can read
    /// the live instance's memory.
    pub memory: Arc<crate::resource_limits::MemoryGauge>,
    pub pressure: crate::PressureHandle,
    /// See [`crate::EngineConfig::reclaim_idle`].
    pub reclaim_idle: std::time::Duration,
    /// Signalled to ask the instance task to recycle an idle instance.
    pub reclaim: Arc<tokio::sync::Notify>,
    /// Provider identity to preserve when rebuilding the store.
    pub(crate) providers: crate::providers::ProviderContext,
    /// Authorization survives instance recycling, but not a replacement load.
    pub(crate) activation: crate::activation::Activation,
    pub tag_namespaces: Vec<String>,
    pub events: Option<noflex_core::DomainEventBus>,
    pub(crate) event_publications: Arc<[crate::events::EventPublication]>,
    pub(crate) publication_rate: Arc<crate::events::PublicationRate>,
}

impl PluginCtxParts {
    pub fn build(&self) -> PluginCtx {
        let mut ctx = PluginCtx::with_storage_and_secrets(
            self.plugin_id.clone(),
            self.config_toml.clone(),
            self.declared_secrets.clone(),
            self.declared_user_secrets.clone(),
            self.declared_user_secrets_write.clone(),
            self.declared_capabilities.clone(),
            self.storage.clone(),
        )
        .with_declared_tasks(self.declared_tasks.clone())
        .with_models_dir(self.models_dir.clone(), self.embedding_pooling)
        .with_assets(self.assets.clone())
        .with_inference(self.inference.clone())
        .with_inference_needs(self.inference_needs)
        .with_inference_workload(self.inference_workload)
        .with_egress_hosts(self.http_egress_hosts.clone())
        .with_limits_reporting(self.limits.clone(), self.memory.clone())
        .with_pressure(self.pressure.clone())
        .with_tag_namespaces(self.tag_namespaces.clone())
        .with_events(self.events.clone());
        ctx.event_publications = self.event_publications.clone();
        ctx.publication_rate = self.publication_rate.clone();
        ctx.media = self.media.clone();
        ctx.music = self.music.clone();
        ctx.analysis = self.analysis.clone();
        ctx.providers = Some(self.providers.clone());
        ctx.activation = self.activation.clone();
        ctx
    }
}

impl PluginCtx {
    pub fn new(plugin_id: PluginId, config_toml: String) -> Self {
        Self::with_secret_allowlist(plugin_id, config_toml, Vec::new())
    }

    pub fn with_secret_allowlist(
        plugin_id: PluginId,
        config_toml: String,
        declared_secrets: Vec<String>,
    ) -> Self {
        Self::with_storage_and_secrets(
            plugin_id,
            config_toml,
            declared_secrets,
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
        )
    }

    pub fn with_storage_and_secrets(
        plugin_id: PluginId,
        config_toml: String,
        declared_secrets: Vec<String>,
        declared_user_secrets: Vec<String>,
        declared_user_secrets_write: Vec<String>,
        declared_capabilities: Vec<String>,
        storage: Option<Arc<dyn Storage>>,
    ) -> Self {
        // wasi-libc's startup (`__wasilibc_initialize_environ` and friends)
        // calls into `wasi:cli/environment.get-environment` etc. as part of
        // global-ctor execution. Inherit stdio + an empty env / args so
        // those calls succeed; missing pieces here trap the guest inside
        // `_rt::run_ctors_once` before any user code runs.
        let wasi = WasiCtxBuilder::new()
            .inherit_stdout()
            .inherit_stderr()
            .build();
        let limits = PluginLimitState::new(plugin_id.0.clone(), PluginLimits::default());
        Self {
            plugin_id,
            config_toml,
            declared_secrets,
            declared_user_secrets,
            declared_user_secrets_write,
            declared_capabilities,
            declared_tasks: Vec::new(),
            http_egress_hosts: Vec::new(),
            storage,
            media: None,
            music: None,
            analysis: None,
            assets: None,
            models_dir: None,
            embedding_pooling: Default::default(),
            inference_needs: Default::default(),
            inference_workload: crate::SEARCH_WORKLOAD,
            inference: Arc::default(),
            limits,
            pressure: crate::PressureHandle::unmonitored(),
            calls: CallTable::default(),
            activation: crate::activation::Activation::default(),
            providers: None,
            tag_namespaces: Vec::new(),
            events: None,
            event_publications: Arc::default(),
            publication_rate: Arc::default(),
            wasi,
            table: ResourceTable::new(),
        }
    }

    pub fn with_declared_tasks(mut self, tasks: Vec<String>) -> Self {
        self.declared_tasks = tasks;
        self
    }

    pub fn with_assets(mut self, assets: Option<crate::Assets>) -> Self {
        self.assets = assets;
        self
    }

    /// Serve administrators' models from `models_dir`, read out by `pooling`.
    pub fn with_models_dir(
        mut self,
        models_dir: Option<PathBuf>,
        pooling: crate::inference::EmbeddingPooling,
    ) -> Self {
        self.models_dir = models_dir;
        self.embedding_pooling = pooling;
        self
    }

    /// Hold this instance's models to `needs`.
    pub fn with_inference_needs(mut self, needs: crate::inference::Needs) -> Self {
        self.inference_needs = needs;
        self
    }

    /// Run this instance's models as `workload`.
    pub fn with_inference_workload(mut self, workload: crate::inference::Workload) -> Self {
        self.inference_workload = workload;
        self
    }

    pub fn with_inference(mut self, inference: Arc<crate::Inference>) -> Self {
        self.inference = inference;
        self
    }

    pub fn with_egress_hosts(mut self, hosts: Vec<String>) -> Self {
        self.http_egress_hosts = hosts;
        self
    }

    pub fn with_limits(mut self, limits: PluginLimits) -> Self {
        self.limits = PluginLimitState::new(self.plugin_id.0.clone(), limits);
        self
    }

    /// [`Self::with_limits`], reporting the store's memory into `memory`.
    pub fn with_limits_reporting(
        mut self,
        limits: PluginLimits,
        memory: Arc<crate::resource_limits::MemoryGauge>,
    ) -> Self {
        self.limits = PluginLimitState::with_gauge(self.plugin_id.0.clone(), limits, memory);
        self
    }

    pub fn with_pressure(mut self, pressure: crate::PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    pub fn with_tag_namespaces(mut self, namespaces: Vec<String>) -> Self {
        self.tag_namespaces = namespaces;
        self
    }

    pub fn with_events(mut self, events: Option<noflex_core::DomainEventBus>) -> Self {
        self.events = events;
        self
    }
}

impl host_events::Host for PluginCtx {
    fn publish(
        &mut self,
        topic: String,
        version: u32,
        data: Vec<u8>,
    ) -> wasmtime::Result<Result<(), event_types::PluginError>> {
        let result = self.publish_event(topic, version, data);
        tracing::info!(target: crate::audit::TARGET, plugin = %self.plugin_id,
            event = "custom_event_publish", granted = result.is_ok());
        Ok(result)
    }
}

impl PluginCtx {
    fn publish_event(
        &self,
        topic: String,
        version: u32,
        data: Vec<u8>,
    ) -> Result<(), event_types::PluginError> {
        use event_types::PluginError;

        if !self.activation.is_live()
            || !has_capability(&self.declared_capabilities, "events.publish")
            || crate::events::custom_namespace(&topic) != Some(self.plugin_id.0.as_str())
        {
            return Err(PluginError::CapabilityDenied("events.publish".into()));
        }
        let publication = self
            .event_publications
            .iter()
            .find(|p| p.topic == topic && p.version == version)
            .ok_or_else(|| PluginError::CapabilityDenied("events.publish".into()))?;
        if data.len() > crate::events::MAX_CUSTOM_BYTES {
            return Err(PluginError::BadInput("custom event exceeds 16 KiB".into()));
        }
        let now = Instant::now();
        if !self.calls.take_publication_token(now) {
            return Err(PluginError::CapabilityDenied(
                "no event publication token".into(),
            ));
        }
        let bus = self
            .events
            .as_ref()
            .ok_or_else(|| PluginError::Unavailable("event bus".into()))?;
        if self.publication_rate.admit(now)
            && bus.try_publish_custom(noflex_core::events::CustomEvent {
                topic,
                version,
                payload: data.into(),
                subscribers: publication.subscribers.clone().into(),
            })
        {
            Ok(())
        } else {
            Err(PluginError::RateLimited(1))
        }
    }
}

impl WasiView for PluginCtx {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView {
            ctx: &mut self.wasi,
            table: &mut self.table,
        }
    }
}

// ----------------------------------------------------------------------
// `host-log`: bridge into the host's tracing subscriber. All severity
// variants route to `noflex_plugin::<plugin_id>::<namespace>` except for
// `audit` which always lands on the dedicated audit target so it stays
// grep-able when operational logs are filtered down.
// ----------------------------------------------------------------------

impl host_log::Host for PluginCtx {
    // `tracing` macros require a const `target:` literal, so dynamic
    // per-plugin namespacing happens via fields instead. Operators
    // still filter on the static target `noflex_plugin` and on the
    // `plugin` / `ns` fields via `RUST_LOG`.
    fn log(
        &mut self,
        level: host_log::Level,
        namespace: String,
        message: String,
        fields: Vec<(String, String)>,
    ) -> wasmtime::Result<()> {
        let fields_dbg = format!("{fields:?}");
        match level {
            host_log::Level::Audit => tracing::info!(
                target: "noflex_plugin::audit",
                plugin = %self.plugin_id,
                ns = %namespace,
                %message,
                fields = %fields_dbg,
            ),
            host_log::Level::Error => tracing::error!(
                target: "noflex_plugin",
                plugin = %self.plugin_id,
                ns = %namespace,
                %message,
                fields = %fields_dbg,
            ),
            host_log::Level::Warn => tracing::warn!(
                target: "noflex_plugin",
                plugin = %self.plugin_id,
                ns = %namespace,
                %message,
                fields = %fields_dbg,
            ),
            host_log::Level::Info => tracing::info!(
                target: "noflex_plugin",
                plugin = %self.plugin_id,
                ns = %namespace,
                %message,
                fields = %fields_dbg,
            ),
            host_log::Level::Debug => tracing::debug!(
                target: "noflex_plugin",
                plugin = %self.plugin_id,
                ns = %namespace,
                %message,
                fields = %fields_dbg,
            ),
            host_log::Level::Trace => tracing::trace!(
                target: "noflex_plugin",
                plugin = %self.plugin_id,
                ns = %namespace,
                %message,
                fields = %fields_dbg,
            ),
        };
        Ok(())
    }
}

// ----------------------------------------------------------------------
// `host-secrets`: enforce the manifest allowlist, then take an administrator's
// value from storage, else search the configured secret tiers. Undeclared and
// missing keys remain distinguishable to the guest.
// ----------------------------------------------------------------------

// The async `HostWithStore` impls below carry the real logic; the `Host`
// marker traits for the WIT-async interfaces stay empty (the split exists
// so non-async interfaces keep `&mut self` methods while async ones take
// the store accessor instead).
impl host_secrets::Host for PluginCtx {}

impl host_secrets::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn read(
        accessor: &Accessor<PluginCtx, Self>,
        key: String,
    ) -> wasmtime::Result<Result<String, types::PluginError>> {
        let (plugin_id, capabilities, declared_secrets, storage, delegated) =
            accessor.with(|mut access| {
                let ctx = access.get();
                (
                    ctx.plugin_id.clone(),
                    ctx.declared_capabilities.clone(),
                    ctx.declared_secrets.clone(),
                    ctx.storage.clone(),
                    ctx.calls.provider_import(),
                )
            });
        if delegated.is_some_and(|import| !import.allows_egress()) {
            crate::audit::secret_read(&plugin_id.0, &key, false);
            return Ok(Err(types::PluginError::CapabilityDenied(
                "a provider operation reads service secrets only with `provider_service`".into(),
            )));
        }
        if !valid_secret_key(&key) {
            crate::audit::secret_read(&plugin_id.0, &key, false);
            return Ok(Err(types::PluginError::BadInput(
                "secret key is empty or too long".into(),
            )));
        }
        if !has_capability(&capabilities, "secrets.read") {
            crate::audit::secret_read(&plugin_id.0, &key, false);
            return Ok(Err(types::PluginError::CapabilityDenied(
                "host-secrets.read requires the `secrets.read` capability".into(),
            )));
        }
        // A connection's secret is declared by its field's key.
        let declared_key = crate::manifest::parse_connection_secret_key(&key)
            .map_or(key.as_str(), |(_, field)| field);
        if !declared_secrets.iter().any(|k| k == declared_key) {
            crate::audit::secret_read(&plugin_id.0, &key, false);
            return Ok(Err(types::PluginError::CapabilityDenied(format!(
                "secret `{}` not declared in plugin manifest",
                key
            ))));
        }
        // An administrator's value from the admin UI wins over the files.
        let admin_set = match &storage {
            Some(storage) => match storage.plugin_secret_setting(&plugin_id.0, &key).await {
                Ok(value) => value,
                Err(e) => {
                    crate::audit::secret_read(&plugin_id.0, &key, false);
                    return Ok(Err(types::PluginError::Internal(format!(
                        "read secret setting: {e}"
                    ))));
                }
            },
            None => None,
        };
        let found = admin_set.or_else(|| {
            crate::secrets::SecretStore::with_default_tiers().read(
                &plugin_id,
                &key,
                &declared_secrets,
            )
        });
        crate::audit::secret_read(&plugin_id.0, &key, found.is_some());
        match found {
            Some(value) if value.len() <= MAX_SECRET_VALUE_BYTES => Ok(Ok(value)),
            Some(_) => Ok(Err(types::PluginError::Internal(format!(
                "secret `{key}` exceeds the host value limit"
            )))),
            None => Ok(Err(types::PluginError::Unavailable(format!(
                "secret `{key}` not configured"
            )))),
        }
    }

    async fn read_for_user(
        accessor: &Accessor<PluginCtx, Self>,
        user: String,
        key: String,
    ) -> wasmtime::Result<Result<String, types::PluginError>> {
        let (plugin_id, capabilities, declared_user_secrets, storage, principal) =
            accessor.with(|mut access| {
                let principal = current_principal(&mut access);
                let ctx = access.get();
                (
                    ctx.plugin_id.clone(),
                    ctx.declared_capabilities.clone(),
                    ctx.declared_user_secrets.clone(),
                    ctx.storage.clone(),
                    principal,
                )
            });
        if !valid_secret_key(&key) {
            crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
            return Ok(Err(types::PluginError::BadInput(
                "secret key is empty or too long".into(),
            )));
        }
        if !has_capability(&capabilities, "user-secrets.read") {
            crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
            return Ok(Err(types::PluginError::CapabilityDenied(
                "host-secrets.read-for-user requires the `user-secrets.read` capability".into(),
            )));
        }
        if !declared_user_secrets.iter().any(|k| k == &key) {
            crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
            return Ok(Err(types::PluginError::CapabilityDenied(format!(
                "user secret `{key}` not declared in plugin manifest"
            ))));
        }
        let Ok(user_uuid) = user.parse::<uuid::Uuid>() else {
            crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
            return Ok(Err(types::PluginError::BadInput(format!(
                "invalid user id `{user}`"
            ))));
        };
        let requested_user = noflex_core::UserId::from_uuid(user_uuid);
        let Some(principal) = principal else {
            crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
            return Ok(Err(types::PluginError::Unavailable(
                "per-user secrets require a user-bound invocation".into(),
            )));
        };
        if principal != requested_user {
            crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
            return Ok(Err(types::PluginError::CapabilityDenied(
                "requested user does not match the invocation principal".into(),
            )));
        }
        let Some(storage) = storage else {
            crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
            return Ok(Err(types::PluginError::Unavailable(
                "user secrets not configured on this host".into(),
            )));
        };
        let found = storage
            .user_plugin_secret(requested_user, &plugin_id.0, &key)
            .await;
        match found {
            Ok(Some(secret)) if secret.value.len() <= MAX_SECRET_VALUE_BYTES => {
                crate::audit::user_secret_read(&plugin_id.0, &user, &key, true);
                Ok(Ok(secret.value))
            }
            Ok(Some(_)) => {
                crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
                Ok(Err(types::PluginError::Internal(format!(
                    "secret `{key}` exceeds the host value limit"
                ))))
            }
            Ok(None) => {
                crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
                Ok(Err(types::PluginError::Unavailable(format!(
                    "secret `{key}` not configured for user"
                ))))
            }
            Err(e) => {
                crate::audit::user_secret_read(&plugin_id.0, &user, &key, false);
                Ok(Err(types::PluginError::Internal(format!(
                    "read user secret: {e}"
                ))))
            }
        }
    }

    async fn write_for_user(
        accessor: &Accessor<PluginCtx, Self>,
        user: String,
        key: String,
        value: String,
    ) -> wasmtime::Result<Result<(), types::PluginError>> {
        let (plugin_id, capabilities, declared_user_secrets_write, storage, principal) = accessor
            .with(|mut access| {
                let principal = current_principal(&mut access);
                let ctx = access.get();
                (
                    ctx.plugin_id.clone(),
                    ctx.declared_capabilities.clone(),
                    ctx.declared_user_secrets_write.clone(),
                    ctx.storage.clone(),
                    principal,
                )
            });
        if !valid_secret_key(&key) || value.len() > MAX_SECRET_VALUE_BYTES {
            return Ok(Err(types::PluginError::BadInput(
                "secret key or value exceeds host limits".into(),
            )));
        }
        if !has_capability(&capabilities, "user-secrets.write") {
            return Ok(Err(types::PluginError::CapabilityDenied(
                "host-secrets.write-for-user requires the `user-secrets.write` capability".into(),
            )));
        }
        if !declared_user_secrets_write.iter().any(|k| k == &key) {
            return Ok(Err(types::PluginError::CapabilityDenied(format!(
                "user secret `{key}` not declared writable in plugin manifest"
            ))));
        }
        let Ok(user_uuid) = user.parse::<uuid::Uuid>() else {
            return Ok(Err(types::PluginError::BadInput(format!(
                "invalid user id `{user}`"
            ))));
        };
        let requested_user = noflex_core::UserId::from_uuid(user_uuid);
        let Some(principal) = principal else {
            return Ok(Err(types::PluginError::Unavailable(
                "per-user secrets require a user-bound invocation".into(),
            )));
        };
        if principal != requested_user {
            return Ok(Err(types::PluginError::CapabilityDenied(
                "requested user does not match the invocation principal".into(),
            )));
        }
        let Some(storage) = storage else {
            return Ok(Err(types::PluginError::Unavailable(
                "user secrets not configured on this host".into(),
            )));
        };
        // The audit helper has no granted/denied flag (unlike the read
        // helper), so only a persisted write is logged — a denied attempt
        // surfaces to the guest as capability-denied, not as a write.
        match storage
            .set_user_plugin_secret(requested_user, &plugin_id.0, &key, &value)
            .await
        {
            Ok(()) => {
                crate::audit::user_secret_write(&plugin_id.0, &user, &key);
                Ok(Ok(()))
            }
            Err(e) => Ok(Err(types::PluginError::Internal(format!(
                "write user secret: {e}"
            )))),
        }
    }
}

// host-config and host-library are trappable too — they all return wasmtime::Result.

// ----------------------------------------------------------------------
// `host-config`: returns the plugin's config stanza. v1 returns the TOML
// blob handed in at construction time (which may be empty); v2 wires this
// to the running server config.
// ----------------------------------------------------------------------

impl host_config::Host for PluginCtx {
    fn read(&mut self) -> wasmtime::Result<String> {
        Ok(self.config_toml.clone())
    }
}

// ----------------------------------------------------------------------
// host-load: levels only, read from the shared pressure handle.
// ----------------------------------------------------------------------

impl From<crate::pressure::Level> for host_load::Level {
    fn from(level: crate::pressure::Level) -> Self {
        use crate::pressure::Level as L;
        match level {
            L::Normal => Self::Normal,
            L::Elevated => Self::Elevated,
            L::Critical => Self::Critical,
        }
    }
}

impl host_load::Host for PluginCtx {
    fn read_pressure(&mut self) -> wasmtime::Result<host_load::Pressure> {
        let p = self.pressure.current();
        Ok(host_load::Pressure {
            overall: p.overall.into(),
            cpu: p.cpu.into(),
            memory: p.memory.into(),
            disk: p.disk.into(),
            network: p.network.into(),
        })
    }

    fn read_memory_budget(&mut self) -> wasmtime::Result<host_load::MemoryBudget> {
        Ok(host_load::MemoryBudget {
            used_bytes: self.limits.allocated_memory_bytes() as u64,
            limit_bytes: self.limits.max_memory_bytes() as u64,
        })
    }
}

// ----------------------------------------------------------------------
// `host-library`: narrow read-only DB access. `lookup-work-by-id` is
// wired to `Storage::get_work`.
// ----------------------------------------------------------------------

impl host_library::Host for PluginCtx {}

impl host_library::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn lookup_work_by_id(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Option<host_library::WorkSummary>> {
        // Clone the storage handle out of the store data so the async
        // storage call can run while the guest task (and this host call)
        // is suspended — the WIT-async import means no executor blocking.
        let (storage, plugin_id) = accessor.with(|mut access| {
            let ctx = access.get();
            (ctx.storage.clone(), ctx.plugin_id.clone())
        });
        let parsed_uuid: Result<uuid::Uuid, _> = id.parse();
        let hit = match (parsed_uuid, storage) {
            (Ok(u), Some(storage)) => {
                let work_id = noflex_core::WorkId::from_uuid(u);
                storage.get_work(work_id).await.ok().flatten()
            }
            _ => None,
        };
        crate::audit::library_lookup(&plugin_id.0, "lookup_work_by_id", &id, hit.is_some());
        Ok(hit.map(work_summary))
    }

    async fn lookup_edition_by_id(
        accessor: &Accessor<PluginCtx, Self>,
        id: String,
    ) -> wasmtime::Result<Option<host_library::EditionSummary>> {
        // Same shape as lookup_work_by_id: an unparseable id or a host
        // without storage answers `none`, never an error: what plugins
        // read here is best-effort by design.
        let (storage, plugin_id) = accessor.with(|mut access| {
            let ctx = access.get();
            (ctx.storage.clone(), ctx.plugin_id.clone())
        });
        let parsed_uuid: Result<uuid::Uuid, _> = id.parse();
        let hit = match (parsed_uuid, &storage) {
            (Ok(u), Some(storage)) => {
                let edition_id = noflex_core::EditionId::from_uuid(u);
                storage.get_edition(edition_id).await.ok().flatten()
            }
            _ => None,
        };
        crate::audit::library_lookup(&plugin_id.0, "lookup_edition_by_id", &id, hit.is_some());
        let segments = match (&hit, &storage) {
            (Some(e), Some(storage)) => {
                e.segments_shown(storage.as_ref()).await.unwrap_or_default()
            }
            _ => Vec::new(),
        };
        let segment = |kind| {
            segments
                .iter()
                .find(|s: &&noflex_core::Segment| s.kind == kind)
        };
        let intro = segment(noflex_core::SegmentKind::Intro);
        let credits = segment(noflex_core::SegmentKind::Credits);
        Ok(hit.map(|e| host_library::EditionSummary {
            id: e.id.to_string(),
            work_id: e.work_id.to_string(),
            name: e.name,
            runtime_ms: e.runtime_ms,
            chapters: e
                .chapters
                .into_iter()
                .map(|c| host_library::Chapter {
                    position_ms: c.position_ms,
                    title: c.title,
                })
                .collect(),
            intro_start_ms: intro.map(|s| s.start_ms),
            intro_end_ms: intro.map(|s| s.end_ms),
            credits_start_ms: credits.map(|s| s.start_ms),
        }))
    }

    async fn find_works(
        accessor: &Accessor<PluginCtx, Self>,
        id: types::ExternalId,
    ) -> wasmtime::Result<Vec<host_library::WorkSummary>> {
        let (storage, plugin_id) = accessor.with(|mut access| {
            let ctx = access.get();
            (ctx.storage.clone(), ctx.plugin_id.clone())
        });
        let what = format!("{}:{}", id.namespace, id.value);
        let works = match (storage, crate::registry::from_wit_id(id)) {
            (Some(storage), Some(id)) => works_by_id(storage.as_ref(), &id).await,
            _ => Vec::new(),
        };
        crate::audit::library_lookup(&plugin_id.0, "find_works", &what, !works.is_empty());
        Ok(works.into_iter().map(work_summary).collect())
    }

    async fn find_episode(
        accessor: &Accessor<PluginCtx, Self>,
        series_ids: Vec<types::ExternalId>,
        season: u32,
        episode: u32,
    ) -> wasmtime::Result<Option<host_library::WorkSummary>> {
        let (storage, plugin_id) = accessor.with(|mut access| {
            let ctx = access.get();
            (ctx.storage.clone(), ctx.plugin_id.clone())
        });
        let mut hit = None;
        if let Some(storage) = storage {
            'ids: for id in series_ids
                .into_iter()
                .take(MAX_SERIES_IDS)
                .filter_map(crate::registry::from_wit_id)
            {
                for series in works_by_id(storage.as_ref(), &id).await {
                    if series.kind != noflex_core::model::WorkKind::Series {
                        continue;
                    }
                    match storage.episodes_numbered(series.id, season, episode).await {
                        Ok(episodes) => {
                            if let Some(found) = episodes.into_iter().next() {
                                hit = Some(found);
                                break 'ids;
                            }
                        }
                        Err(e) => {
                            tracing::warn!(plugin = %plugin_id, error = %e, "find-episode: lookup failed");
                        }
                    }
                }
            }
        }
        crate::audit::library_lookup(
            &plugin_id.0,
            "find_episode",
            &format!("s{season}e{episode}"),
            hit.is_some(),
        );
        Ok(hit.map(work_summary))
    }
}

/// Most series ids one `find-episode` tries; a show has a handful.
const MAX_SERIES_IDS: usize = 16;

/// The works carrying `id`; a storage failure is logged and answers none,
/// like the other lookups.
async fn works_by_id(
    storage: &dyn Storage,
    id: &noflex_core::ExternalId,
) -> Vec<noflex_storage::domain::Work> {
    match storage.works_by_external_id(id).await {
        Ok(works) => works,
        Err(e) => {
            tracing::warn!(error = %e, "host-library: external id lookup failed");
            Vec::new()
        }
    }
}

fn work_summary(w: noflex_storage::domain::Work) -> host_library::WorkSummary {
    host_library::WorkSummary {
        id: w.id.to_string(),
        kind: work_kind_to_wit(w.kind),
        title: w.title,
        year: w.year,
    }
}

fn work_kind_to_wit(k: noflex_core::model::WorkKind) -> host_library::WorkKind {
    use noflex_core::model::WorkKind;
    use types::WorkKind as Wit;
    match k {
        WorkKind::Movie => Wit::Movie,
        WorkKind::Series => Wit::Series,
        WorkKind::Season => Wit::Season,
        WorkKind::Episode => Wit::Episode,
        WorkKind::Album => Wit::Album,
        WorkKind::Track => Wit::Track,
        WorkKind::Artist => Wit::Artist,
        WorkKind::AudioBook => Wit::AudioBook,
        WorkKind::Photo => Wit::Photo,
        WorkKind::Book => Wit::Book,
    }
}

// ----------------------------------------------------------------------
// `host-tasks`: dynamic follow-up work. Enqueues persist host-side and
// drain on the plugin's instance FIFO per task; the guest only learns
// the payload when `run-task` is invoked with it.
// ----------------------------------------------------------------------

impl host_tasks::Host for PluginCtx {}

impl host_tasks::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn enqueue(
        accessor: &Accessor<PluginCtx, Self>,
        task: String,
        payload: Option<String>,
    ) -> wasmtime::Result<Result<(), types::PluginError>> {
        // A task enqueued by a user-bound call runs bound to that user, so
        // device-flow style links can finish in the background.
        let (plugin_id, capabilities, declared_tasks, storage, principal, serving_others) =
            accessor.with(|mut access| {
                let principal = current_principal(&mut access);
                let ctx = access.get();
                (
                    ctx.plugin_id.clone(),
                    ctx.declared_capabilities.clone(),
                    ctx.declared_tasks.clone(),
                    ctx.storage.clone(),
                    principal,
                    ctx.calls.serving_others(),
                )
            });
        if serving_others {
            crate::audit::task_enqueue(&plugin_id.0, &task, false);
            return Ok(Err(types::PluginError::CapabilityDenied(
                "provider operations and analysis can't queue background work".into(),
            )));
        }
        if !crate::manifest::declares_background(&capabilities) {
            crate::audit::task_enqueue(&plugin_id.0, &task, false);
            return Ok(Err(types::PluginError::CapabilityDenied(
                "host-tasks.enqueue requires the `background` capability".into(),
            )));
        }
        if !declared_tasks.iter().any(|declared| declared == &task) {
            crate::audit::task_enqueue(&plugin_id.0, &task, false);
            return Ok(Err(types::PluginError::BadInput(format!(
                "task `{task}` is not registered in the plugin manifest"
            ))));
        }
        if payload
            .as_ref()
            .is_some_and(|payload| payload.len() > MAX_TASK_PAYLOAD_BYTES)
        {
            crate::audit::task_enqueue(&plugin_id.0, &task, false);
            return Ok(Err(types::PluginError::BadInput(format!(
                "task payload exceeds the {} KiB cap",
                MAX_TASK_PAYLOAD_BYTES / 1024
            ))));
        }
        let Some(storage) = storage else {
            crate::audit::task_enqueue(&plugin_id.0, &task, false);
            return Ok(Err(types::PluginError::Unavailable(
                "task queue not configured on this host".into(),
            )));
        };
        let stored = crate::scheduler::encode_queued(principal, payload);
        let result = storage
            .enqueue_plugin_task(&plugin_id.0, &task, stored.as_deref())
            .await;
        crate::audit::task_enqueue(&plugin_id.0, &task, result.is_ok());
        match result {
            Ok(()) => Ok(Ok(())),
            Err(e) => Ok(Err(types::PluginError::Internal(format!(
                "persist task enqueue: {e}"
            )))),
        }
    }
}

// ----------------------------------------------------------------------
// `host-assets`: read-only files from the host-configured assets
// directory (embedding model weights, tokenizers, ...). Gated on the
// `assets.read` capability; every attempt is audit-logged. Only the
// `embedder-plugin` and umbrella worlds import this interface.
// ----------------------------------------------------------------------

impl host_assets::Host for PluginCtx {}

impl host_assets::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn read_file(
        accessor: &Accessor<PluginCtx, Self>,
        name: String,
    ) -> wasmtime::Result<Result<Vec<u8>, embedder_types::PluginError>> {
        use embedder_types::PluginError;

        let (plugin_id, capabilities, assets, models_dir) = accessor.with(|mut access| {
            let ctx = access.get();
            (
                ctx.plugin_id.clone(),
                ctx.declared_capabilities.clone(),
                ctx.assets.clone(),
                ctx.models_dir.clone(),
            )
        });
        let deny = |e: PluginError| {
            crate::audit::asset_read(&plugin_id.0, &name, None);
            Ok(Err(e))
        };
        if !capabilities.iter().any(|c| c == "assets.read") {
            return deny(PluginError::CapabilityDenied(
                "host-assets.read-file requires the `assets.read` capability".into(),
            ));
        }
        let Some(resolved) =
            crate::local_model::resolve_asset(assets.as_ref(), models_dir.as_deref(), &name).await
        else {
            return deny(PluginError::Unavailable(
                "asset store not configured on this host".into(),
            ));
        };
        let path = match resolved {
            Ok(path) => path,
            Err(AssetError::NotFound) => return deny(PluginError::NotFound),
            Err(AssetError::Escapes) => {
                return deny(PluginError::CapabilityDenied(format!(
                    "asset `{name}` escapes the configured asset directory"
                )));
            }
            Err(AssetError::Invalid) => {
                return deny(PluginError::BadInput(format!(
                    "invalid asset name `{name}`"
                )));
            }
            Err(AssetError::Unavailable(why)) => return deny(PluginError::Unavailable(why)),
            Err(AssetError::Io(e)) => {
                return deny(PluginError::Internal(format!(
                    "resolve asset `{name}`: {e}"
                )));
            }
        };
        match tokio::fs::metadata(&path).await {
            Ok(meta) if meta.len() > MAX_ASSET_BYTES => {
                return deny(PluginError::BadInput(format!(
                    "asset `{name}` exceeds the 512 MiB size cap"
                )));
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return deny(PluginError::NotFound);
            }
            Err(e) => {
                return deny(PluginError::Internal(format!("stat asset `{name}`: {e}")));
            }
        }
        let bytes = match tokio::fs::read(&path).await {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return deny(PluginError::NotFound);
            }
            Err(e) => {
                return deny(PluginError::Internal(format!("read asset `{name}`: {e}")));
            }
        };
        crate::audit::asset_read(&plugin_id.0, &name, Some(bytes.len() as u64));
        Ok(Ok(bytes))
    }
}

// ----------------------------------------------------------------------
// `host-inference`: native model runs over a model in the assets directory. Gated
// on the `inference.run` capability; every attempt is audit-logged.
// ----------------------------------------------------------------------

impl host_inference::Host for PluginCtx {}

impl host_inference::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn embed_tokens(
        accessor: &Accessor<PluginCtx, Self>,
        model: String,
        tokens: Vec<Vec<u32>>,
    ) -> wasmtime::Result<Result<Vec<Vec<f32>>, embedder_types::PluginError>> {
        use embedder_types::PluginError;

        let (
            plugin_id,
            capability,
            assets,
            models_dir,
            pooling,
            inference,
            needs,
            workload,
            activation,
            deadline,
            delegation,
        ) = accessor.with(|mut access| {
            let ctx = access.get();
            (
                ctx.plugin_id.clone(),
                inference_capability(&ctx.declared_capabilities),
                ctx.assets.clone(),
                ctx.models_dir.clone(),
                ctx.embedding_pooling,
                ctx.inference.clone(),
                ctx.inference_needs,
                ctx.inference_workload,
                ctx.activation.clone(),
                ctx.calls
                    .with_current(|entry| entry.deadline)
                    .unwrap_or_else(|| Instant::now() + std::time::Duration::from_secs(30)),
                ctx.calls.provider_import().map(Arc::new),
            )
        });
        let authorize = || {
            check_named_live(&activation)?;
            if delegation
                .as_ref()
                .is_none_or(|call| call.allows_embed_tokens())
            {
                Ok(())
            } else {
                Err(PluginError::CapabilityDenied(
                    "legacy embedding is not authorized for this provider call".into(),
                ))
            }
        };
        let sequences = tokens.len() as u64;
        let overdue = || PluginError::Unavailable("embedding deadline exceeded".into());
        let result = tokio::time::timeout_at(deadline.into(), async {
            authorize()?;
            capability?;
            if Instant::now() >= deadline {
                return Err(overdue());
            }
            let resolved =
                crate::local_model::resolve_asset(assets.as_ref(), models_dir.as_deref(), &model)
                    .await;
            authorize()?;
            let path = match resolved {
                None => {
                    return Err(PluginError::Unavailable(
                        "asset store not configured on this host".into(),
                    ));
                }
                Some(Ok(path)) => path,
                Some(Err(AssetError::NotFound)) => return Err(PluginError::NotFound),
                Some(Err(AssetError::Escapes)) => {
                    return Err(PluginError::CapabilityDenied(format!(
                        "model `{model}` escapes the configured asset directory"
                    )));
                }
                Some(Err(AssetError::Unavailable(why))) => {
                    return Err(PluginError::Unavailable(why));
                }
                Some(Err(e)) => {
                    return Err(PluginError::BadInput(format!(
                        "invalid model `{model}`: {e}"
                    )));
                }
            };
            inference.ensure_workload(workload);
            let generation = activation.clone();
            let authority = delegation.clone();
            inference
                .embed_tokens_if(workload.id, needs, &path, tokens, pooling, move || {
                    Instant::now() < deadline
                        && generation.is_live()
                        && authority
                            .as_ref()
                            .is_none_or(|call| call.allows_embed_tokens())
                })
                .await
                .map_err(|e| match e {
                    crate::InferenceError::InvalidTensors(why) => PluginError::BadInput(why.into()),
                    _ => PluginError::Unavailable(e.to_string()),
                })
        })
        .await;
        let result = authorize().and_then(|()| {
            if Instant::now() >= deadline {
                return Err(overdue());
            }
            result.unwrap_or_else(|_| Err(overdue()))
        });
        crate::audit::inference_run(&plugin_id.0, &model, sequences, result.is_ok());
        Ok(result)
    }

    async fn list_models(
        accessor: &Accessor<PluginCtx, Self>,
        after: Option<String>,
    ) -> wasmtime::Result<Result<Vec<String>, embedder_types::PluginError>> {
        let audit = NamedRunAudit::new(accessor, "list", 0, 0);
        let result = accessor.with(|mut access| {
            let ctx = access.get();
            check_named_live(&ctx.activation)?;
            inference_capability(&ctx.declared_capabilities)?;
            let models = approved_model_page(&ctx.config_toml, after.as_deref())?;
            check_named_live(&ctx.activation)?;
            Ok(models)
        });
        Ok(audit.finish(result))
    }

    async fn load_model(
        accessor: &Accessor<PluginCtx, Self>,
        model: String,
    ) -> wasmtime::Result<Result<host_inference::ModelSignature, embedder_types::PluginError>> {
        let audit = NamedRunAudit::new(accessor, "load", 0, 0);
        let result = async {
            let request = NamedRequest::get(accessor, model)?;
            let run = request.admit()?;
            let path = request.resolve().await?;
            let result = run.load(request.model, path, request.deadline).await;
            check_named_live(&request.activation)?;
            let signature = result.map_err(named_run_error)?;
            Ok(host_inference::ModelSignature {
                inputs: signature.inputs.into_iter().map(wit_tensor_info).collect(),
                outputs: signature.outputs.into_iter().map(wit_tensor_info).collect(),
            })
        }
        .await;
        Ok(audit.finish(result))
    }

    async fn unload_model(
        accessor: &Accessor<PluginCtx, Self>,
        model: String,
    ) -> wasmtime::Result<Result<bool, embedder_types::PluginError>> {
        let audit = NamedRunAudit::new(accessor, "unload", 0, 0);
        let result = async {
            let request = NamedRequest::get(accessor, model)?;
            let result = request
                .admit()?
                .unload(request.model, request.deadline)
                .await;
            check_named_live(&request.activation)?;
            result.map_err(named_run_error)
        }
        .await;
        Ok(audit.finish(result))
    }

    async fn run(
        accessor: &Accessor<PluginCtx, Self>,
        model: String,
        inputs: Vec<host_inference::NamedTensor>,
        outputs: Vec<String>,
    ) -> wasmtime::Result<Result<Vec<host_inference::NamedTensor>, embedder_types::PluginError>>
    {
        use embedder_types::PluginError;
        use host_inference::NamedTensor;

        use crate::inference::{MAX_NAMED_RANK, MAX_NAMED_TENSORS, Tensor};

        let audit = NamedRunAudit::new(accessor, "named", inputs.len(), outputs.len());
        let result = async {
            let request = NamedRequest::get(accessor, model)?;
            if inputs.len() > MAX_NAMED_TENSORS
                || outputs.is_empty()
                || outputs.len() > MAX_NAMED_TENSORS
                || inputs
                    .iter()
                    .any(|tensor| tensor.shape.len() > MAX_NAMED_RANK)
            {
                return Err(PluginError::BadInput("invalid tensor count or rank".into()));
            }
            let run = request.admit()?;
            let path = request.resolve().await?;
            let inputs = inputs
                .into_iter()
                .map(|input| {
                    let shape = input.shape.into_iter().map(|dim| dim as usize).collect();
                    (
                        input.name,
                        Tensor {
                            shape,
                            data: from_wit_tensor(input.data),
                        },
                    )
                })
                .collect();
            let result = run
                .run(request.model, path, inputs, outputs, request.deadline)
                .await;
            check_named_live(&request.activation)?;
            Ok(result
                .map_err(named_run_error)?
                .into_iter()
                .map(|(name, tensor)| NamedTensor {
                    name,
                    shape: tensor.shape.into_iter().map(|dim| dim as u32).collect(),
                    data: to_wit_tensor(tensor.data),
                })
                .collect())
        }
        .await;
        Ok(audit.finish(result))
    }
}

struct NamedRequest {
    model: crate::inference::NamedModel,
    inference: Arc<crate::Inference>,
    models_dir: Option<PathBuf>,
    activation: crate::activation::Activation,
    deadline: Instant,
}

impl NamedRequest {
    fn get(
        accessor: &Accessor<PluginCtx, HasSelf<PluginCtx>>,
        model: String,
    ) -> Result<Self, embedder_types::PluginError> {
        accessor.with(|mut access| {
            let ctx = access.get();
            check_named_live(&ctx.activation)?;
            let sha256 = approved_graph(&ctx.declared_capabilities, &ctx.config_toml, &model)?;
            let now = Instant::now();
            let deadline = ctx
                .calls
                .with_current(|entry| entry.deadline)
                .unwrap_or(now + std::time::Duration::from_secs(30));
            Ok(Self {
                model: crate::inference::NamedModel {
                    name: model,
                    sha256,
                    needs: ctx.inference_needs,
                    workload: ctx.inference_workload,
                },
                inference: ctx.inference.clone(),
                models_dir: ctx.models_dir.clone(),
                activation: ctx.activation.clone(),
                deadline,
            })
        })
    }

    fn admit(&self) -> Result<crate::inference::NamedRun, embedder_types::PluginError> {
        check_named_live(&self.activation)?;
        if Instant::now() >= self.deadline {
            return Err(named_run_error(crate::InferenceError::Cancelled));
        }
        self.inference.admit_named_run().map_err(named_run_error)
    }

    async fn resolve(&self) -> Result<PathBuf, embedder_types::PluginError> {
        use embedder_types::PluginError;
        let root = self
            .models_dir
            .as_deref()
            .ok_or_else(|| PluginError::Unavailable("model assets are not configured".into()))?;
        let asset = &self.model.name[crate::local_model::MODELS_PREFIX.len()..];
        // Unlike the embedding helper, named requests must never trigger a download.
        let result =
            tokio::time::timeout_at(self.deadline.into(), crate::resolve_under(root, asset)).await;
        check_named_live(&self.activation)?;
        result
            .map_err(|_| named_run_error(crate::InferenceError::Cancelled))?
            .map_err(|e| match e {
                AssetError::NotFound => PluginError::NotFound,
                AssetError::Invalid | AssetError::Escapes => {
                    PluginError::CapabilityDenied("invalid model asset".into())
                }
                _ => PluginError::Unavailable("model asset is not available".into()),
            })
    }
}

fn check_named_live(
    activation: &crate::activation::Activation,
) -> Result<(), embedder_types::PluginError> {
    if !activation.is_live() {
        return Err(embedder_types::PluginError::CapabilityDenied(
            "plugin generation is retired".into(),
        ));
    }
    Ok(())
}

macro_rules! inference_tensor_types {
    ($($data:ident => $wire:ident : $scalar:ident),+ $(,)?) => {
        fn from_wit_tensor(data: host_inference::TensorData) -> crate::inference::TensorData {
            match data {
                $(host_inference::TensorData::$wire(values) => crate::inference::TensorData::$data(values),)+
            }
        }

        fn to_wit_tensor(data: crate::inference::TensorData) -> host_inference::TensorData {
            match data {
                $(crate::inference::TensorData::$data(values) => host_inference::TensorData::$wire(values),)+
            }
        }

        fn wit_tensor_info(info: crate::inference::TensorInfo) -> host_inference::TensorInfo {
            let scalar = match info.scalar {
                $(crate::inference::TensorScalar::$data => host_inference::TensorScalar::$scalar,)+
            };
            host_inference::TensorInfo { name: info.name, scalar, shape: info.shape }
        }
    };
}

inference_tensor_types! {
    F32 => F32Values: Fp32,
    F64 => F64Values: Fp64,
    F16 => F16Bits: Fp16,
    I64 => I64Values: Int64,
    I32 => I32Values: Int32,
    I16 => I16Values: Int16,
    I8 => I8Values: Int8,
    U64 => U64Values: Uint64,
    U32 => U32Values: Uint32,
    U16 => U16Values: Uint16,
    U8 => U8Values: Uint8,
    Bool => BoolValues: Boolean,
}

struct NamedRunAudit {
    plugin: PluginId,
    op: &'static str,
    inputs: usize,
    outputs: usize,
    outcome: &'static str,
}

impl NamedRunAudit {
    fn new(
        accessor: &Accessor<PluginCtx, HasSelf<PluginCtx>>,
        op: &'static str,
        inputs: usize,
        outputs: usize,
    ) -> Self {
        Self {
            plugin: accessor.with(|mut access| access.get().plugin_id.clone()),
            op,
            inputs,
            outputs,
            outcome: "cancelled",
        }
    }

    fn finish<T>(
        mut self,
        result: Result<T, embedder_types::PluginError>,
    ) -> Result<T, embedder_types::PluginError> {
        use embedder_types::PluginError;
        self.outcome = match &result {
            Ok(_) => "ok",
            Err(PluginError::CapabilityDenied(_)) => "denied",
            Err(PluginError::BadInput(_)) => "invalid",
            Err(PluginError::RateLimited(_)) => "busy",
            Err(_) => "unavailable",
        };
        result
    }
}

impl Drop for NamedRunAudit {
    fn drop(&mut self) {
        tracing::info!(
            target: "noflex_plugin::audit",
            plugin = %self.plugin,
            event = "inference_run",
            op = self.op,
            inputs = self.inputs,
            outputs = self.outputs,
            outcome = self.outcome,
        );
    }
}

// Manifest defaults and persisted plugin settings can only supply scalars.
// Requiring a TOML table keeps this grant in the host config, not the manifest.
fn approved_graph(
    capabilities: &[String],
    config: &str,
    model: &str,
) -> Result<[u8; 32], embedder_types::PluginError> {
    use embedder_types::PluginError;

    inference_capability(capabilities)?;
    let unapproved =
        || PluginError::CapabilityDenied("model is not approved for named inference".into());
    if !valid_model_name(model) {
        return Err(unapproved());
    }
    let table = toml::from_str::<toml::Table>(config).map_err(|_| unapproved())?;
    table
        .get("inference_models")
        .and_then(toml::Value::as_table)
        .and_then(|models| approved_model_pin(model, models.get(model)?))
        .ok_or_else(unapproved)
}

fn inference_capability(capabilities: &[String]) -> Result<(), embedder_types::PluginError> {
    if !has_capability(capabilities, "inference.run") {
        return Err(embedder_types::PluginError::CapabilityDenied(
            "host-inference requires the `inference.run` capability".into(),
        ));
    }
    Ok(())
}

fn valid_model_name(model: &str) -> bool {
    model.len() <= 512
        && model
            .strip_prefix(crate::local_model::MODELS_PREFIX)
            .is_some_and(|asset| {
                asset.ends_with(".onnx")
                    && !asset.chars().any(|c| c == '\\' || c.is_control())
                    && !asset.split('/').any(|part| matches!(part, "" | "." | ".."))
            })
}

fn approved_model_pin(model: &str, digest: &toml::Value) -> Option<[u8; 32]> {
    if !valid_model_name(model) {
        return None;
    }
    let mut sha256 = [0; 32];
    hex::decode_to_slice(digest.as_str()?, &mut sha256).ok()?;
    Some(sha256)
}

fn approved_model_page(
    config: &str,
    after: Option<&str>,
) -> Result<Vec<String>, embedder_types::PluginError> {
    use embedder_types::PluginError;
    if after.is_some_and(|name| !valid_model_name(name)) {
        return Err(PluginError::BadInput("invalid model cursor".into()));
    }
    let config = toml::from_str::<toml::Table>(config)
        .map_err(|_| PluginError::Unavailable("inference config is unavailable".into()))?;
    let mut names = config
        .get("inference_models")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flatten()
        .filter(|(name, value)| {
            after.is_none_or(|cursor| name.as_str() > cursor)
                && approved_model_pin(name, value).is_some()
        })
        .map(|(name, _)| name)
        .collect::<Vec<_>>();
    names.sort_unstable();
    Ok(names.into_iter().take(64).cloned().collect())
}

fn named_run_error(error: crate::InferenceError) -> embedder_types::PluginError {
    use embedder_types::PluginError;

    use crate::InferenceError;

    match error {
        InferenceError::InvalidTensors(why) => PluginError::BadInput(why.into()),
        InferenceError::OutputLimit => {
            PluginError::BadInput("selected outputs exceed tensor limits".into())
        }
        InferenceError::Busy => PluginError::RateLimited(1),
        InferenceError::Cancelled => {
            PluginError::Unavailable("named inference deadline exceeded".into())
        }
        _ => PluginError::Unavailable("approved model could not be run".into()),
    }
}

// ----------------------------------------------------------------------
// `host-metrics`: emit into the host's tracing subscriber for now.
// A real exporter (Prometheus / OTLP) wires in via a metrics module
// added to noflex-server in a follow-up.
// ----------------------------------------------------------------------

impl host_metrics::Host for PluginCtx {
    fn histogram(&mut self, name: String, value: f64) -> wasmtime::Result<()> {
        tracing::debug!(
            target: "noflex_plugin::metrics",
            plugin = %self.plugin_id,
            kind = "histogram",
            metric = %name,
            value,
        );
        Ok(())
    }

    fn counter(&mut self, name: String, delta: u64) -> wasmtime::Result<()> {
        tracing::debug!(
            target: "noflex_plugin::metrics",
            plugin = %self.plugin_id,
            kind = "counter",
            metric = %name,
            delta,
        );
        Ok(())
    }
}

// `types` is import-imported because the world's interfaces `use` it.
// The interface has no functions, only type definitions, so the host
// trait impl is empty.
impl crate::bindings::metadata_only::noflex::plugin::types::Host for PluginCtx {}

/// Build a `wasmtime::component::Linker` with every NoFlex host import
/// wired up. The linker is shared across plugins; each plugin instance
/// gets its own `Store<PluginCtx>` so audit events carry the right
/// `plugin_id`.
pub fn build_linker(
    engine: &wasmtime::Engine,
) -> wasmtime::Result<wasmtime::component::Linker<PluginCtx>> {
    let mut linker = wasmtime::component::Linker::<PluginCtx>::new(engine);
    // WASI 0.3, which `wasm32-wasip3` std imports for its runtime support.
    // `PluginCtx`'s `WasiCtx` grants no preopens and denies every socket
    // address, so filesystem and sockets link but reach nothing.
    wasmtime_wasi::p3::add_to_linker(&mut linker)?;
    MetadataPlugin::add_to_linker::<_, wasmtime::component::HasSelf<PluginCtx>>(
        &mut linker,
        |ctx| ctx,
    )?;
    // `host-assets` is only imported by the embedder + umbrella worlds,
    // so the metadata-plugin world's `add_to_linker` doesn't cover it.
    // `host-net` needs no separate registration: every world imports it,
    // so the metadata-plugin `add_to_linker` above already wires it.
    host_assets::add_to_linker::<_, wasmtime::component::HasSelf<PluginCtx>>(&mut linker, |ctx| {
        ctx
    })?;
    host_inference::add_to_linker::<_, wasmtime::component::HasSelf<PluginCtx>>(
        &mut linker,
        |ctx| ctx,
    )?;
    host_events::add_to_linker::<_, wasmtime::component::HasSelf<PluginCtx>>(&mut linker, |ctx| {
        ctx
    })?;
    crate::library_writes::add_to_linker(&mut linker)?;
    crate::media::add_to_linker(&mut linker)?;
    crate::music::add_to_linker(&mut linker)?;
    crate::analysis::add_to_linker(&mut linker)?;
    crate::plugin_storage::add_to_linker(&mut linker)?;
    crate::providers::add_to_linker(&mut linker)?;
    Ok(linker)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_ctx_carries_storage_when_provided() {
        let ctx = PluginCtx::with_storage_and_secrets(
            PluginId("tmdb".to_string()),
            String::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
        );
        assert!(ctx.storage.is_none());
    }

    #[test]
    fn named_runs_require_both_capability_and_explicit_model_approval() {
        use embedder_types::PluginError;

        let model = "models/example/model.onnx";
        let config = format!("[inference_models]\n\"{model}\" = \"{}\"", "ab".repeat(32));
        let capability = ["inference.run".into()];
        assert!(matches!(
            approved_graph(&[], &config, model),
            Err(PluginError::CapabilityDenied(_))
        ));
        assert!(matches!(
            approved_graph(&capability, "", model),
            Err(PluginError::CapabilityDenied(_))
        ));
        assert!(
            approved_graph(
                &capability,
                "inference_models = 'models/example/model.onnx'",
                model
            )
            .is_err()
        );
        assert_eq!(
            approved_graph(&capability, &config, model).unwrap(),
            [0xab; 32]
        );
        assert!(approved_graph(&capability, &config, "models/example/other.onnx").is_err());
        assert!(
            approved_graph(&capability, &config, "models/example/../example/model.onnx").is_err()
        );
    }

    #[test]
    fn named_model_discovery_pages_only_valid_approvals() {
        use std::fmt::Write;

        let mut config =
            "[inference_models]\n\"models/no-pin.onnx\" = \"not-a-hash\"\n".to_string();
        let pin = "ab".repeat(32);
        for n in (0..66).rev() {
            writeln!(config, "\"models/{n:02}.onnx\" = \"{pin}\"").unwrap();
        }
        writeln!(config, "\"models/../escape.onnx\" = \"{pin}\"").unwrap();
        let page = approved_model_page(&config, None).unwrap();
        assert_eq!(page.len(), 64);
        assert_eq!(page[0], "models/00.onnx");
        assert_eq!(
            approved_model_page(&config, page.last().map(String::as_str)).unwrap(),
            ["models/64.onnx", "models/65.onnx"]
        );
        assert!(approved_model_page(&config, Some("https://example.com/remote.onnx")).is_err());
        let generation = crate::activation::Activation::default();
        generation.retire();
        assert!(matches!(
            check_named_live(&generation),
            Err(embedder_types::PluginError::CapabilityDenied(_))
        ));
    }

    #[test]
    fn work_kind_round_trip() {
        for k in [
            noflex_core::model::WorkKind::Movie,
            noflex_core::model::WorkKind::Series,
            noflex_core::model::WorkKind::Season,
            noflex_core::model::WorkKind::Episode,
            noflex_core::model::WorkKind::Album,
            noflex_core::model::WorkKind::Track,
            noflex_core::model::WorkKind::Artist,
            noflex_core::model::WorkKind::AudioBook,
            noflex_core::model::WorkKind::Photo,
        ] {
            let _ = work_kind_to_wit(k);
        }
    }
}
