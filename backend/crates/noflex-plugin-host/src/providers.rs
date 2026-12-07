// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    future::Future,
    pin::Pin,
    sync::{
        Arc, RwLock, Weak,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    task::{Context, Poll},
    time::Instant,
};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;
use wasmtime::{
    StoreContextMut,
    component::{
        Accessor, Component, HasSelf, Linker, Source, StreamConsumer, StreamReader, StreamResult,
    },
};

use crate::{
    EmbedInput, EmbeddingClaim, HookKind, HostError, LoadedPlugin, PluginCtx, PluginId,
    PluginManifest, bindings::ratings::noflex::plugin::types as ratings_types,
};

mod imports {
    wasmtime::component::bindgen!({
        path: "../noflex-plugin-wit/wit",
        world: "provider-imports",
        imports: { default: trappable },
        with: {
            "noflex:plugin/types": crate::bindings::ratings::noflex::plugin::types,
        },
    });
}

mod exports {
    wasmtime::component::bindgen!({
        path: "../noflex-plugin-wit/wit",
        world: "provider-plugin",
    });
}

use exports::exports::noflex::plugin::provider_operations::InvocationOrigin;
pub(crate) use exports::{
    ProviderPlugin, ProviderPluginPre, exports::noflex::plugin::provider_operations::Invocation,
};
pub(crate) use imports::noflex::plugin::host_providers::CallError;
use imports::noflex::plugin::host_providers::{
    self, Answer, Candidate, EmbedInput as WireEmbedInput, EmbeddingModel, EmbeddingPurpose,
    EmbeddingsAnswer, Operation, RatingsAnswer,
};

const MAX_NAME_BYTES: usize = 64;
const MAX_CONTRACTS: usize = 16;
const MAX_OPERATIONS: usize = 16;
const MAX_CANDIDATES: usize = 16;
const MAX_PAYLOAD_BYTES: usize = 64 * 1024;
const MAX_TYPED_ITEMS: usize = 32;
const MAX_VECTOR_BYTES: usize = 1024 * 1024;
const MAX_HOPS: usize = 4;
const REQUESTS_PER_CALL: u8 = 8;
const RATINGS: (&str, &str) = ("noflex/ratings", "fetch");
const EMBEDDINGS: (&str, &str) = ("noflex/text-embeddings", "embed");

/// Host-only routing grants: caller ID -> contract -> permitted provider IDs, preferred first.
pub type ProviderRoutes = HashMap<String, HashMap<String, Vec<String>>>;

/// One `[[providers]]` declaration. Versions share a schema only within a major version;
/// implementations may add compatible operations or encodings in newer minors.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderContract {
    /// Qualified schema name, e.g. `example/normalize-title`.
    pub contract: String,
    /// Exact compatibility boundary; zero is not a valid major.
    pub major: u16,
    /// Compatible revision within this major version.
    pub minor: u16,
    /// Named operations supported at this version.
    pub operations: Vec<String>,
    /// Subset whose invocations are safe to repeat after an ambiguous failure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub idempotent: Vec<String>,
}

impl ProviderContract {
    fn supports(&self, op: &Operation) -> bool {
        self.contract == op.contract
            && self.major == op.major
            && self.minor >= op.min_minor
            && self.operations.contains(&op.name)
    }
}

/// One `[[provider_dependencies]]` declaration. It never grants a route.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderDependency {
    /// Qualified contract name, including standard `noflex/…` names.
    pub contract: String,
    /// Exact compatibility boundary; omitted for a core `noflex/…` contract.
    #[serde(default)]
    pub major: u16,
    /// Lowest compatible minor.
    #[serde(default)]
    pub min_minor: u16,
    /// Operation needed at this version.
    pub operation: String,
    /// When true, do not route into this plugin as a provider until satisfied.
    #[serde(default)]
    pub required: bool,
}

impl ProviderDependency {
    fn operation(&self) -> Operation {
        Operation {
            contract: self.contract.clone(),
            major: self.major,
            min_minor: self.min_minor,
            name: self.operation.clone(),
        }
    }
}

/// Current resolution of one declared dependency, including optional ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderDependencyStatus {
    /// The declaration being resolved.
    pub dependency: ProviderDependency,
    /// Whether a live, compatible provider can be reached within the grant.
    pub resolution: ProviderDependencyResolution,
}

/// Why a dependency is or is not usable now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderDependencyResolution {
    /// The currently preferred compatible provider.
    Ready { provider: PluginId, minor: u16 },
    /// No operator route authorizes this contract.
    Denied,
    /// Granted, but no compatible provider with satisfied requirements is live.
    Unavailable,
}

fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME_BYTES
        && s.as_bytes()[0].is_ascii_lowercase()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_provider_id(id: &str) -> bool {
    id.len() <= MAX_NAME_BYTES && crate::manifest::validate_plugin_id(id).is_ok()
}

fn custom_contract(s: &str) -> bool {
    s.split_once('/').is_some_and(|(owner, name)| {
        owner != "noflex" && valid_provider_id(owner) && valid_name(name)
    })
}

/// A core contract's operation. Core contracts are typed in the WIT, so the
/// plugin API version fixes their shape and they carry no version (0.0);
/// only plugin-defined contracts, whose payloads the API can't see into,
/// version themselves.
fn standard_op((contract, name): (&str, &str)) -> Operation {
    Operation {
        contract: contract.into(),
        major: 0,
        min_minor: 0,
        name: name.into(),
    }
}

fn valid_operation(op: &Operation) -> bool {
    (custom_contract(&op.contract) && op.major != 0 && valid_name(&op.name))
        || [RATINGS, EMBEDDINGS].contains(&(op.contract.as_str(), op.name.as_str()))
            && op.major == 0
            && op.min_minor == 0
}

/// Reject unsupported, ambiguous or unbounded contract declarations.
pub(crate) fn check_manifest(m: &PluginManifest) -> Result<(), String> {
    let exports = m
        .hooks
        .iter()
        .any(|h| HookKind::parse(h) == Some(HookKind::ProviderOperations));
    if exports == m.providers.is_empty() {
        return Err(
            "[[providers]] and the provider-operations hook must be declared together".into(),
        );
    }
    if m.provider_service && !exports {
        return Err("provider_service requires the provider-operations hook".into());
    }
    if m.providers.len() > MAX_CONTRACTS || m.provider_dependencies.len() > MAX_CONTRACTS {
        return Err("too many provider contracts or dependencies".into());
    }
    let mut versions = HashSet::new();
    for p in &m.providers {
        if !custom_contract(&p.contract) || p.major == 0 {
            return Err("invalid provider contract name or major version".into());
        }
        if !versions.insert((&p.contract, p.major, p.minor)) {
            return Err("duplicate provider contract version".into());
        }
        if p.operations.is_empty()
            || p.operations.len() > MAX_OPERATIONS
            || p.operations.iter().any(|op| !valid_name(op))
            || p.operations.iter().collect::<HashSet<_>>().len() != p.operations.len()
        {
            return Err("invalid or duplicate provider operations".into());
        }
        if p.idempotent.len() > p.operations.len()
            || p.idempotent.iter().any(|op| !p.operations.contains(op))
            || p.idempotent.iter().collect::<HashSet<_>>().len() != p.idempotent.len()
        {
            return Err("idempotent must be a subset of the contract's operations".into());
        }
    }
    if !m.provider_dependencies.is_empty()
        && !crate::dispatch::has_capability(&m.capabilities, "providers.call")
    {
        return Err("provider dependencies require the providers.call capability".into());
    }
    let mut deps = HashSet::new();
    for dep in &m.provider_dependencies {
        if !valid_operation(&dep.operation())
            || !deps.insert((&dep.contract, dep.major, &dep.operation))
        {
            return Err("invalid or duplicate provider dependency".into());
        }
    }
    Ok(())
}

/// Service authority granted by a route, separate from caller attribution.
#[derive(Clone, Copy)]
pub(crate) enum ProviderService {
    /// Manifest-enabled access to provider-owned services.
    Custom,
    /// Ratings lookup, which may use the provider's egress and cache.
    Ratings,
    /// Text embeddings, which may use local models and inference.
    Embeddings,
}

impl ProviderService {
    fn supports(self, interface: &str) -> bool {
        match interface {
            "noflex:plugin/host-log@0.1.0" | "noflex:plugin/host-config@0.1.0" => true,
            "noflex:plugin/host-assets@0.1.0" | "noflex:plugin/host-inference@0.1.0" => {
                matches!(self, Self::Custom | Self::Embeddings)
            }
            "noflex:plugin/host-secrets@0.1.0"
            | "noflex:plugin/host-net@0.1.0"
            | "noflex:plugin/host-storage@0.1.0" => {
                matches!(self, Self::Custom | Self::Ratings)
            }
            _ => false,
        }
    }

    fn for_operation(op: &Operation) -> Self {
        match (op.contract.as_str(), op.name.as_str()) {
            RATINGS => Self::Ratings,
            EMBEDDINGS => Self::Embeddings,
            _ => Self::Custom,
        }
    }
}

/// No reachable task may use authority that a delegated export doesn't carry.
/// Check component imports (including other exports), not just declarations.
pub(crate) fn isolated(
    component: &Component,
    manifest: &PluginManifest,
    service: Option<ProviderService>,
) -> bool {
    // The store is shared across exports. Even a cached user credential must
    // not be reachable by the provider, hence the component-wide restriction.
    if !manifest.user_secrets_read.is_empty()
        || !manifest.user_secrets_write.is_empty()
        || crate::dispatch::has_capability(&manifest.capabilities, "storage.user")
    {
        return false;
    }
    component
        .component_type()
        .imports(component.engine())
        .all(|(name, _)| {
            name.starts_with("wasi:cli/")
                || name.starts_with("wasi:clocks/")
                || name.starts_with("wasi:filesystem/")
                || name.starts_with("wasi:random/")
                || matches!(
                    name,
                    "noflex:plugin/host-providers@0.1.0" | "noflex:plugin/types@0.1.0"
                )
                || service.is_some_and(|service| service.supports(name))
        })
}

type LivePlugins = RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>;

/// Shared routing policy, without ownership of the instances it routes to.
#[derive(Clone, Default)]
pub(crate) struct ProviderHost {
    plugins: Weak<LivePlugins>,
    routes: Arc<ProviderRoutes>,
}

impl ProviderHost {
    /// Attach the registry's current map; stores must not keep it alive.
    pub(crate) fn new(plugins: &Arc<LivePlugins>, routes: &Arc<ProviderRoutes>) -> Self {
        Self {
            plugins: Arc::downgrade(plugins),
            routes: Arc::clone(routes),
        }
    }

    /// Issue the identity of a new load, kept across instance recycling.
    pub(crate) fn generation(&self) -> ProviderContext {
        ProviderContext {
            host: self.clone(),
            live: Arc::new(AtomicBool::new(true)),
        }
    }
}

/// An instance's routing access, revoked when its generation leaves the live map.
#[derive(Clone)]
pub(crate) struct ProviderContext {
    host: ProviderHost,
    live: Arc<AtomicBool>,
}

impl ProviderContext {
    /// Retire this load, including queued work and descendants on other stores.
    pub(crate) fn retire(&self) {
        self.live.store(false, Ordering::Release);
    }

    fn matches(&self, plugin: &LoadedPlugin) -> bool {
        Arc::ptr_eq(&self.live, &plugin.providers.live)
    }

    fn candidates(
        &self,
        trace: &ProviderTrace,
        op: &Operation,
        explicit: Option<&str>,
        model: Option<&EmbeddingModel>,
    ) -> Result<Vec<Selection>, CallError> {
        let caller = trace.caller();
        let Some(routes) = routes_for(&self.host.routes, caller, &op.contract) else {
            return Err(CallError::Denied);
        };
        if explicit.is_some_and(|id| !routes.iter().any(|entry| entry == id)) {
            return Err(CallError::Denied);
        }
        let plugins = self.host.plugins.upgrade().ok_or(CallError::Unavailable)?;
        let live = plugins.read().map_err(|_| CallError::Unavailable)?;
        if !live.get(caller).is_some_and(|plugin| self.matches(plugin)) {
            return Err(CallError::Denied);
        }
        if !trace.is_live() {
            return Err(CallError::Unavailable);
        }
        let ready = DependencyGraph::new(&live, &self.host.routes).ready();
        let mut seen = HashSet::new();
        let mut selected = Vec::new();
        let mut reentrant = false;
        for id in routes
            .iter()
            .filter(|id| explicit.is_none_or(|wanted| wanted == *id))
        {
            if !valid_provider_id(id) || !seen.insert(id) {
                continue;
            }
            if trace.path.iter().any(|hop| &hop.id.0 == id) {
                reentrant = true;
                continue;
            }
            let Some((provider_id, plugin)) = live.get_key_value(&PluginId(id.clone())) else {
                continue;
            };
            if !ready.contains(provider_id) {
                continue;
            }
            if let Some((minor, idempotent, embedding)) = compatible(plugin, op)
                && model.is_none_or(|expected| {
                    embedding.is_some_and(|actual| same_model(actual, expected))
                })
            {
                selected.push(Selection {
                    plugin: Arc::clone(plugin),
                    candidate: Candidate {
                        plugin_id: id.clone(),
                        minor,
                        embedding: embedding.map(embedding_model),
                    },
                    idempotent,
                });
            }
        }
        if selected.is_empty() && reentrant {
            return Err(CallError::Reentrant);
        }
        Ok(selected)
    }
}

fn routes_for<'a>(
    routes: &'a ProviderRoutes,
    caller: &PluginId,
    contract: &str,
) -> Option<&'a [String]> {
    let ids = routes.get(&caller.0)?.get(contract)?;
    (!ids.is_empty()).then(|| &ids[..ids.len().min(MAX_CANDIDATES)])
}

fn compatible<'a>(
    plugin: &'a LoadedPlugin,
    op: &Operation,
) -> Option<(u16, bool, Option<&'a EmbeddingClaim>)> {
    if custom_contract(&op.contract) && plugin.exports(HookKind::ProviderOperations) {
        let best = plugin
            .manifest
            .providers
            .iter()
            .filter(|p| p.supports(op))
            .max_by_key(|p| p.minor)?;
        return Some((best.minor, best.idempotent.contains(&op.name), None));
    }
    if op.major != 0 || op.min_minor != 0 {
        return None;
    }
    match (op.contract.as_str(), op.name.as_str()) {
        RATINGS if plugin.standard_ratings => Some((0, true, None)),
        EMBEDDINGS if plugin.standard_embeddings => {
            let claim = plugin.embedding.as_ref()?;
            (claim.dimensions > 0).then_some((0, true, Some(claim)))
        }
        _ => None,
    }
}

fn embedding_model(claim: &EmbeddingClaim) -> EmbeddingModel {
    EmbeddingModel {
        namespace: claim.namespace.clone(),
        model_id: claim.model_id.clone(),
        dimensions: claim.dimensions,
        purpose: match claim.purpose {
            crate::EmbeddingPurpose::Works => EmbeddingPurpose::Works,
            crate::EmbeddingPurpose::Photos => EmbeddingPurpose::Photos,
        },
    }
}

fn same_model(a: &EmbeddingClaim, b: &EmbeddingModel) -> bool {
    a.namespace == b.namespace
        && a.model_id == b.model_id
        && a.dimensions == b.dimensions
        && matches!(
            (a.purpose, b.purpose),
            (crate::EmbeddingPurpose::Works, EmbeddingPurpose::Works)
                | (crate::EmbeddingPurpose::Photos, EmbeddingPurpose::Photos)
        )
}

fn healthy(plugin: &LoadedPlugin) -> bool {
    !plugin.instance_closed() && plugin.health.read().is_ok_and(|h| !h.circuit_open)
}

struct Selection {
    plugin: Arc<LoadedPlugin>,
    candidate: Candidate,
    idempotent: bool,
}

/// Build the required edges from the same version and route rules as dispatch.
/// Missing requirements contribute no edges, but keep their consumer unready.
struct DependencyGraph<'a> {
    plugins: &'a HashMap<PluginId, Arc<LoadedPlugin>>,
    routes: &'a ProviderRoutes,
}

impl<'a> DependencyGraph<'a> {
    fn new(plugins: &'a HashMap<PluginId, Arc<LoadedPlugin>>, routes: &'a ProviderRoutes) -> Self {
        Self { plugins, routes }
    }

    fn edges(
        &self,
        id: &PluginId,
        dep: &ProviderDependency,
    ) -> impl Iterator<Item = (&'a PluginId, &'a LoadedPlugin)> {
        let op = dep.operation();
        routes_for(self.routes, id, &dep.contract)
            .into_iter()
            .flatten()
            .filter(|id| valid_provider_id(id))
            .filter_map(|id| self.plugins.get_key_value(&PluginId(id.clone())))
            .filter(move |(_, p)| compatible(p, &op).is_some())
            .map(|(id, p)| (id, p.as_ref()))
    }

    fn ready(&self) -> HashSet<&'a PluginId> {
        let mut waits = HashMap::new();
        let mut blocked = HashMap::new();
        let mut ready = HashSet::new();
        let mut queue = VecDeque::new();
        for (id, p) in self.plugins.iter().filter(|(_, p)| healthy(p)) {
            let required = p
                .manifest
                .provider_dependencies
                .iter()
                .filter(|dep| dep.required);
            let count = required.clone().count();
            if count == 0 {
                ready.insert(id);
                queue.push_back(id);
                continue;
            }
            for (index, dep) in required.enumerate() {
                for (target, _) in self.edges(id, dep) {
                    waits
                        .entry(target)
                        .or_insert_with(Vec::new)
                        .push((id, index));
                }
            }
            blocked.insert(id, (count, 0u32));
        }
        while let Some(id) = queue.pop_front() {
            for (consumer, index) in waits.remove(id).into_iter().flatten() {
                if let Some((remaining, satisfied)) = blocked.get_mut(consumer)
                    && *satisfied & (1 << index) == 0
                {
                    *satisfied |= 1 << index;
                    *remaining -= 1;
                    if *remaining == 0 {
                        ready.insert(consumer);
                        queue.push_back(consumer);
                    }
                }
            }
        }
        ready
    }

    fn status(
        &self,
        caller: &LoadedPlugin,
        ready: &HashSet<&PluginId>,
    ) -> Vec<ProviderDependencyStatus> {
        caller
            .manifest
            .provider_dependencies
            .iter()
            .map(|dep| {
                let resolution = if routes_for(self.routes, &caller.id, &dep.contract).is_none() {
                    ProviderDependencyResolution::Denied
                } else if let Some((provider, plugin)) = self
                    .edges(&caller.id, dep)
                    .find(|(target, _)| *target != &caller.id && ready.contains(target))
                    && let Some((minor, _, _)) = compatible(plugin, &dep.operation())
                {
                    ProviderDependencyResolution::Ready {
                        provider: provider.clone(),
                        minor,
                    }
                } else {
                    ProviderDependencyResolution::Unavailable
                };
                ProviderDependencyStatus {
                    dependency: dep.clone(),
                    resolution,
                }
            })
            .collect()
    }
}

/// Return declared dependencies from one live registry snapshot.
pub(crate) fn dependency_status(
    plugins: &HashMap<PluginId, Arc<LoadedPlugin>>,
    routes: &ProviderRoutes,
    id: &PluginId,
) -> Option<Vec<ProviderDependencyStatus>> {
    let caller = plugins.get(id)?;
    if caller.manifest.provider_dependencies.is_empty() {
        return Some(Vec::new());
    }
    let graph = DependencyGraph::new(plugins, routes);
    Some(graph.status(caller, &graph.ready()))
}

/// Test the proposed live graph, even for currently unhealthy targets. An
/// alternate authorized provider can become preferred later without a reload.
pub(crate) fn dependency_cycle(
    plugins: &HashMap<PluginId, Arc<LoadedPlugin>>,
    routes: &ProviderRoutes,
) -> Option<String> {
    let graph = DependencyGraph::new(plugins, routes);
    let mut waiting = BTreeMap::new();
    let mut dependents = HashMap::new();
    let mut queue = VecDeque::new();
    for (id, plugin) in plugins {
        let edges = plugin
            .manifest
            .provider_dependencies
            .iter()
            .filter(|d| d.required)
            .flat_map(|dep| graph.edges(id, dep).map(|(target, _)| target));
        let mut count = 0;
        for target in edges {
            dependents.entry(target).or_insert_with(Vec::new).push(id);
            count += 1;
        }
        if count == 0 {
            queue.push_back(id);
        } else {
            waiting.insert(id, count);
        }
    }
    while let Some(id) = queue.pop_front() {
        for consumer in dependents.remove(id).into_iter().flatten() {
            if let Some(count) = waiting.get_mut(consumer) {
                *count -= 1;
                if *count == 0 {
                    waiting.remove(consumer);
                    queue.push_back(consumer);
                }
            }
        }
    }
    let mut id = *waiting.first_key_value()?.0;
    let mut path = Vec::new();
    let mut positions = HashMap::new();
    loop {
        if let Some(start) = positions.insert(id, path.len()) {
            path.push(id);
            let chain = path[start..]
                .iter()
                .map(|hop| hop.0.as_str())
                .collect::<Vec<_>>()
                .join(" -> ");
            return Some(format!("required provider dependency cycle: {chain}"));
        }
        path.push(id);
        id = graph
            .plugins
            .get(id)?
            .manifest
            .provider_dependencies
            .iter()
            .filter(|dep| dep.required)
            .flat_map(|dep| graph.edges(id, dep).map(|(target, _)| target))
            .find(|target| waiting.contains_key(target))?;
    }
}

/// Lifetime of an export, shared by all subtasks and delegated descendants.
#[derive(Clone)]
pub(crate) struct ProviderScope {
    live: Arc<AtomicBool>,
    budget: Arc<AtomicU8>,
}

impl Default for ProviderScope {
    fn default() -> Self {
        Self {
            live: Arc::new(AtomicBool::new(true)),
            budget: Arc::new(AtomicU8::new(REQUESTS_PER_CALL)),
        }
    }
}

impl ProviderScope {
    /// Start a child lifetime without minting another request budget.
    pub(crate) fn child(&self) -> Self {
        Self {
            live: Arc::new(AtomicBool::new(true)),
            budget: Arc::clone(&self.budget),
        }
    }

    /// Revoke any work whose ancestry includes this export.
    pub(crate) fn retire(&self) {
        self.live.store(false, Ordering::Release);
    }

    /// Charge discovery, invocation and actual retry attempts to the root.
    pub(crate) fn charge(&self) -> Result<(), CallError> {
        if !self.live.load(Ordering::Acquire) {
            return Err(CallError::Denied);
        }
        self.budget
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(1)
            })
            .map(|_| ())
            .map_err(|_| CallError::LimitExceeded)
    }
}

#[derive(Clone)]
struct Hop {
    id: PluginId,
    context: ProviderContext,
    scope: ProviderScope,
}

/// The export whose work initiated this delegation chain.
#[derive(Debug, Clone)]
pub(crate) enum ProviderOrigin {
    /// A normal hook call.
    Hook,
    /// An authenticated ingress handler.
    HttpRoute,
    /// An event delivery, with a host occurrence ID only for a singleton.
    Event(Option<String>),
    /// Scheduled or enqueued background work.
    Background,
}

impl ProviderOrigin {
    fn kind(&self) -> InvocationOrigin {
        match self {
            Self::Hook => InvocationOrigin::Hook,
            Self::HttpRoute => InvocationOrigin::HttpRoute,
            Self::Event(_) => InvocationOrigin::Event,
            Self::Background => InvocationOrigin::Background,
        }
    }

    fn event_id(&self) -> Option<&str> {
        match self {
            Self::Event(id) => id.as_deref(),
            _ => None,
        }
    }
}

/// Host-authored provenance. User identity is attribution, not authority.
#[derive(Clone)]
pub(crate) struct ProviderTrace {
    path: Vec<Hop>,
    user: Option<noflex_core::UserId>,
    origin: ProviderOrigin,
    service: Option<ProviderService>,
}

impl ProviderTrace {
    /// Seed the ancestry when a non-provider export first uses provider routing.
    pub(crate) fn root(
        id: PluginId,
        context: ProviderContext,
        scope: ProviderScope,
        user: Option<noflex_core::UserId>,
        origin: ProviderOrigin,
    ) -> Self {
        Self {
            path: vec![Hop { id, context, scope }],
            user,
            origin,
            service: None,
        }
    }

    fn caller(&self) -> &PluginId {
        &self.tail().id
    }

    fn tail(&self) -> &Hop {
        &self.path[self.path.len() - 1]
    }

    /// Check atomic retirement without taking the registry lock from a store.
    pub(crate) fn is_live(&self) -> bool {
        self.path.iter().all(|hop| {
            hop.context.live.load(Ordering::Acquire) && hop.scope.live.load(Ordering::Acquire)
        })
    }

    /// Capture delegated authority before a host import starts asynchronous work.
    pub(crate) fn import_authority(&self, deadline: Instant) -> ProviderImport {
        ProviderImport {
            trace: self.clone(),
            deadline,
        }
    }

    /// The delegated call's scope, which the CallTable retires when it ends.
    pub(crate) fn scope(&self) -> &ProviderScope {
        &self.tail().scope
    }
}

/// Authorization for one privileged delegated import, captured on entry.
pub(crate) struct ProviderImport {
    trace: ProviderTrace,
    /// Absolute deadline of this hop, including time already spent in its ancestors.
    pub(crate) deadline: Instant,
}

impl ProviderImport {
    /// Verify every ancestor is still live and within its deadline.
    pub(crate) fn is_live(&self) -> bool {
        Instant::now() < self.deadline && self.trace.is_live()
    }

    /// Egress may use only the provider's public allowlist.
    pub(crate) fn allows_egress(&self) -> bool {
        self.is_live()
            && matches!(
                self.trace.service,
                Some(ProviderService::Custom | ProviderService::Ratings)
            )
    }

    /// Only a standard text embedding operation may use the legacy model helper.
    pub(crate) fn allows_embed_tokens(&self) -> bool {
        self.is_live() && matches!(self.trace.service, Some(ProviderService::Embeddings))
    }
}

/// A queue entry carries the live ancestry and the parent's absolute deadline.
pub(crate) struct Delegation {
    parent: ProviderTrace,
    target: PluginId,
    destination: ProviderContext,
    service: ProviderService,
    /// Includes time spent receiving the request and waiting for the target.
    pub(crate) deadline: Instant,
}

impl Delegation {
    /// Check immediately before the export starts (and again before delivering its answer).
    pub(crate) fn is_current(&self) -> bool {
        self.parent.is_live() && self.destination.live.load(Ordering::Acquire)
    }

    /// Dependencies may have changed while work was queued.
    pub(crate) fn is_ready(&self) -> bool {
        if !self.is_current() {
            return false;
        }
        let Some(plugins) = self.destination.host.plugins.upgrade() else {
            return false;
        };
        let Ok(plugins) = plugins.read() else {
            return false;
        };
        plugins.get(&self.target).is_some_and(|plugin| {
            self.destination.matches(plugin)
                && (plugin
                    .manifest
                    .provider_dependencies
                    .iter()
                    .all(|d| !d.required)
                    || DependencyGraph::new(&plugins, &self.destination.host.routes)
                        .ready()
                        .contains(&self.target))
        })
    }

    /// Append the target to the trace only when it starts executing.
    pub(crate) fn trace(self) -> ProviderTrace {
        let mut trace = self.parent;
        let scope = trace.scope().child();
        trace.service = Some(self.service);
        trace.path.push(Hop {
            id: self.target,
            context: self.destination,
            scope,
        });
        trace
    }
}

/// An opaque custom operation routed through the normal instance queue.
pub(crate) struct ProviderCall {
    /// Host-authored authority and attribution for the dispatch.
    pub(crate) delegation: Delegation,
    /// Request bound to the selected provider.
    pub(crate) request: Invocation,
}

/// Register the standalone imports, without changing existing guest worlds.
pub(crate) fn add_to_linker(linker: &mut Linker<PluginCtx>) -> wasmtime::Result<()> {
    host_providers::add_to_linker::<_, HasSelf<PluginCtx>>(linker, |ctx| ctx)
}

struct Caller {
    trace: ProviderTrace,
    deadline: Instant,
}

fn caller(
    accessor: &Accessor<PluginCtx>,
    op: &Operation,
    explicit: Option<&str>,
) -> Result<Caller, CallError> {
    accessor.with(|mut access| {
        let ctx = access.get();
        if !crate::dispatch::has_capability(&ctx.declared_capabilities, "providers.call") {
            return Err(CallError::Denied);
        }
        if !valid_operation(op) || explicit.is_some_and(|id| !valid_provider_id(id)) {
            return Err(CallError::InvalidRequest);
        }
        let context = ctx.providers.clone().ok_or(CallError::Denied)?;
        let (trace, deadline) = ctx.calls.provider_context(&ctx.plugin_id, context)?;
        Ok(Caller { trace, deadline })
    })
}

impl Caller {
    fn candidates(
        &self,
        op: &Operation,
        explicit: Option<&str>,
        model: Option<&EmbeddingModel>,
    ) -> Result<Vec<Selection>, CallError> {
        self.trace
            .tail()
            .context
            .candidates(&self.trace, op, explicit, model)
    }

    async fn dispatch<T, Fut>(
        &self,
        op: &Operation,
        explicit: Option<&str>,
        model: Option<&EmbeddingModel>,
        fallback: bool,
        mut invoke: impl FnMut(Arc<LoadedPlugin>, &Candidate, Delegation) -> Fut,
    ) -> Result<(Candidate, T), CallError>
    where
        Fut: Future<Output = Result<T, CallError>>,
    {
        if self.trace.path.len() > MAX_HOPS {
            return Err(CallError::LimitExceeded);
        }
        let selected = self.candidates(op, explicit, model)?;
        let mut previous = None;
        for Selection {
            plugin,
            candidate,
            idempotent,
        } in selected
        {
            if previous.is_some() {
                if !idempotent {
                    continue;
                }
                self.trace.scope().charge()?;
            }
            if Instant::now() >= self.deadline {
                return Err(CallError::DeadlineExceeded);
            }
            let delegation = Delegation {
                parent: self.trace.clone(),
                target: plugin.id.clone(),
                destination: plugin.providers.clone(),
                service: ProviderService::for_operation(op),
                deadline: self.deadline,
            };
            let target = delegation.destination.clone();
            tracing::info!(target: crate::audit::TARGET, event = "provider_dispatch",
                plugin = %self.trace.caller(), origin_plugin = %self.trace.path[0].id,
                origin = ?self.trace.origin.kind(), event_id = self.trace.origin.event_id(),
                provider = %plugin.id, contract = op.contract, operation = op.name);
            let result = if delegation.is_current() {
                tokio::time::timeout_at(
                    tokio::time::Instant::from_std(self.deadline),
                    invoke(plugin, &candidate, delegation),
                )
                .await
                .map_err(|_| CallError::DeadlineExceeded)?
            } else {
                Err(CallError::Unavailable)
            };
            if Instant::now() >= self.deadline {
                return Err(CallError::DeadlineExceeded);
            }
            if !self.trace.is_live() {
                return Err(CallError::Unavailable);
            }
            let result = if target.live.load(Ordering::Acquire) {
                result
            } else {
                Err(CallError::Unavailable)
            };
            match result {
                Ok(value) => return Ok((candidate, value)),
                Err(error)
                    if explicit.is_none()
                        && fallback
                        && idempotent
                        && matches!(error, CallError::Unavailable | CallError::Failed) =>
                {
                    previous = Some(error)
                }
                Err(error) => return Err(error),
            }
        }
        Err(previous.unwrap_or(CallError::Unavailable))
    }
}

impl host_providers::Host for PluginCtx {}

impl host_providers::HostWithStore<PluginCtx> for HasSelf<PluginCtx> {
    async fn discover(
        accessor: &Accessor<PluginCtx, Self>,
        op: Operation,
    ) -> wasmtime::Result<Result<Vec<Candidate>, CallError>> {
        let result = caller(accessor, &op, None).and_then(|caller| {
            caller
                .candidates(&op, None, None)
                .map(|providers| providers.into_iter().map(|p| p.candidate).collect())
        });
        audit(accessor, "discover", &result, 0);
        Ok(result)
    }

    async fn invoke(
        accessor: &Accessor<PluginCtx, Self>,
        op: Operation,
        provider_id: Option<String>,
        payload: StreamReader<u8>,
    ) -> wasmtime::Result<Result<Answer, CallError>> {
        let result = forward(accessor, op, provider_id.as_deref(), payload, false).await;
        audit(
            accessor,
            "invoke",
            &result,
            result.as_ref().map_or(0, |a| a.payload.len()),
        );
        Ok(result)
    }

    async fn invoke_fallback(
        accessor: &Accessor<PluginCtx, Self>,
        op: Operation,
        payload: StreamReader<u8>,
    ) -> wasmtime::Result<Result<Answer, CallError>> {
        let result = forward(accessor, op, None, payload, true).await;
        audit(
            accessor,
            "invoke-fallback",
            &result,
            result.as_ref().map_or(0, |a| a.payload.len()),
        );
        Ok(result)
    }

    async fn fetch_ratings(
        accessor: &Accessor<PluginCtx, Self>,
        ids: Vec<ratings_types::ExternalId>,
        kind: ratings_types::WorkKind,
        provider_id: Option<String>,
        fallback: bool,
    ) -> wasmtime::Result<Result<RatingsAnswer, CallError>> {
        let result = ratings(accessor, ids, kind, provider_id.as_deref(), fallback).await;
        audit(accessor, "fetch-ratings", &result, 0);
        Ok(result)
    }

    async fn embed_text(
        accessor: &Accessor<PluginCtx, Self>,
        model: EmbeddingModel,
        inputs: Vec<WireEmbedInput>,
        provider_id: Option<String>,
        fallback: bool,
    ) -> wasmtime::Result<Result<EmbeddingsAnswer, CallError>> {
        let result = embeddings(accessor, model, inputs, provider_id.as_deref(), fallback).await;
        audit(accessor, "embed-text", &result, 0);
        Ok(result)
    }
}

async fn forward(
    accessor: &Accessor<PluginCtx>,
    op: Operation,
    explicit: Option<&str>,
    payload: StreamReader<u8>,
    fallback: bool,
) -> Result<Answer, CallError> {
    let payload = payload.guard(accessor);
    let caller = caller(accessor, &op, explicit)?;
    if !custom_contract(&op.contract) {
        return Err(CallError::InvalidRequest);
    }
    if caller.candidates(&op, explicit, None)?.is_empty() {
        return Err(CallError::Unavailable);
    }
    let payload = tokio::time::timeout_at(
        tokio::time::Instant::from_std(caller.deadline),
        collect(accessor, payload.into_stream()),
    )
    .await
    .map_err(|_| CallError::DeadlineExceeded)??;
    // Resolve again after streaming: the preferred generation might have changed.
    let (provider, payload) = caller
        .dispatch(
            &op,
            explicit,
            None,
            fallback,
            |plugin, candidate, delegation| {
                let request = Invocation {
                    contract: op.contract.clone(),
                    major: op.major,
                    minor: candidate.minor,
                    operation: op.name.clone(),
                    caller_plugin: caller.trace.caller().0.clone(),
                    origin_plugin: caller.trace.path[0].id.0.clone(),
                    origin: caller.trace.origin.kind(),
                    origin_event_id: caller.trace.origin.event_id().map(str::to_owned),
                    user_id: caller.trace.user.map(|u| u.to_string()),
                    payload: payload.clone(),
                };
                let queued = plugin.enqueue_provider(ProviderCall {
                    delegation,
                    request,
                });
                async move {
                    queued
                        .map_err(dispatch_error)?
                        .await
                        .map_err(|_| CallError::Failed)?
                        .map_err(dispatch_error)?
                }
            },
        )
        .await?;
    Ok(Answer { provider, payload })
}

async fn ratings(
    accessor: &Accessor<PluginCtx>,
    ids: Vec<ratings_types::ExternalId>,
    kind: ratings_types::WorkKind,
    explicit: Option<&str>,
    fallback: bool,
) -> Result<RatingsAnswer, CallError> {
    let op = standard_op(RATINGS);
    let caller = caller(accessor, &op, explicit)?;
    if ids.len() > MAX_TYPED_ITEMS || ids.iter().any(|id| id.value.len() > MAX_NAME_BYTES * 4) {
        return Err(CallError::PayloadTooLarge);
    }
    let (provider, ratings) = caller
        .dispatch(&op, explicit, None, fallback, |plugin, _, delegation| {
            let ids = ids.clone();
            async move {
                let ratings = plugin
                    .ratings_dispatch(ids, kind, Some(delegation))
                    .await
                    .map_err(dispatch_error)?
                    .map_err(plugin_error)?;
                if ratings.len() > MAX_TYPED_ITEMS
                    || ratings.iter().any(|r| r.source.len() > MAX_NAME_BYTES)
                {
                    return Err(CallError::PayloadTooLarge);
                }
                let mut sources = HashSet::new();
                if ratings.iter().any(|r| {
                    r.source.is_empty()
                        || !r
                            .source
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                        || !sources.insert(&r.source)
                        || !r.value.is_finite()
                        || !r.scale.is_finite()
                        || r.scale <= 0.0
                        || r.value < 0.0
                        || r.value > r.scale
                }) {
                    return Err(CallError::Failed);
                }
                Ok(ratings)
            }
        })
        .await?;
    Ok(RatingsAnswer { provider, ratings })
}

async fn embeddings(
    accessor: &Accessor<PluginCtx>,
    model: EmbeddingModel,
    inputs: Vec<WireEmbedInput>,
    explicit: Option<&str>,
    fallback: bool,
) -> Result<EmbeddingsAnswer, CallError> {
    let op = standard_op(EMBEDDINGS);
    let caller = caller(accessor, &op, explicit)?;
    if inputs.is_empty()
        || model.dimensions == 0
        || model.namespace.is_empty()
        || model.model_id.is_empty()
    {
        return Err(CallError::InvalidRequest);
    }
    if inputs.len() > MAX_TYPED_ITEMS
        || inputs
            .len()
            .saturating_mul(model.dimensions as usize)
            .saturating_mul(size_of::<f32>())
            > MAX_VECTOR_BYTES
        || inputs
            .iter()
            .map(|input| match input {
                WireEmbedInput::Query(text) => text.len(),
                WireEmbedInput::Document(doc) => doc.title.len().saturating_add(doc.text.len()),
            })
            .fold(0usize, usize::saturating_add)
            > MAX_PAYLOAD_BYTES
        || model.namespace.len() > MAX_PAYLOAD_BYTES
        || model.model_id.len() > MAX_PAYLOAD_BYTES
    {
        return Err(CallError::PayloadTooLarge);
    }
    let inputs: Vec<_> = inputs
        .into_iter()
        .map(|input| match input {
            WireEmbedInput::Query(text) => EmbedInput::Query(text),
            WireEmbedInput::Document(doc) => EmbedInput::Document(crate::EmbedDocument {
                title: doc.title,
                text: doc.text,
            }),
        })
        .collect();
    let (provider, vectors) = caller
        .dispatch(
            &op,
            explicit,
            Some(&model),
            fallback,
            |plugin, _, delegation| {
                let inputs = inputs.clone();
                async move {
                    let vectors = plugin
                        .embed_dispatch(inputs, Some(delegation))
                        .await
                        .map_err(dispatch_error)?
                        .map_err(plugin_error)?;
                    if vectors.iter().flatten().any(|v| !v.is_finite()) {
                        return Err(CallError::Failed);
                    }
                    Ok(vectors)
                }
            },
        )
        .await?;
    Ok(EmbeddingsAnswer { provider, vectors })
}

fn dispatch_error(error: HostError) -> CallError {
    match error {
        HostError::DeadlineExceeded { .. } => CallError::DeadlineExceeded,
        HostError::Overloaded { .. } | HostError::Unhealthy { .. } => CallError::Unavailable,
        _ => CallError::Failed,
    }
}

fn plugin_error(error: impl Into<crate::plugin_types::PluginError>) -> CallError {
    use crate::plugin_types::PluginError;
    match error.into() {
        PluginError::Unavailable(_) | PluginError::RateLimited(_) => CallError::Unavailable,
        PluginError::BadInput(_) => CallError::InvalidRequest,
        PluginError::CapabilityDenied(_) => CallError::Denied,
        _ => CallError::Failed,
    }
}

fn audit<T>(
    accessor: &Accessor<PluginCtx>,
    event: &str,
    result: &Result<T, CallError>,
    bytes: usize,
) {
    if !matches!(result, Err(CallError::LimitExceeded)) {
        accessor.with(|mut access| {
            tracing::info!(target: crate::audit::TARGET, plugin = %access.get().plugin_id, event, error = ?result.as_ref().err(), bytes, "provider capability");
        });
    }
}

/// A capped collector checks guest slices before copying them into host memory.
pub(crate) async fn collect(
    accessor: &Accessor<PluginCtx>,
    stream: StreamReader<u8>,
) -> Result<Vec<u8>, CallError> {
    let (tx, rx) = oneshot::channel();
    accessor
        .with(|access| {
            stream.pipe(
                access,
                Collector {
                    tx: Some(tx),
                    buf: Vec::new(),
                },
            )
        })
        .map_err(|_| CallError::Failed)?;
    rx.await.map_err(|_| CallError::Failed)?
}

struct Collector {
    tx: Option<oneshot::Sender<Result<Vec<u8>, CallError>>>,
    buf: Vec<u8>,
}

impl Drop for Collector {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Ok(std::mem::take(&mut self.buf)));
        }
    }
}

impl StreamConsumer<PluginCtx> for Collector {
    type Item = u8;

    fn poll_consume(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        store: StoreContextMut<PluginCtx>,
        source: Source<'_, u8>,
        _: bool,
    ) -> Poll<wasmtime::Result<StreamResult>> {
        let this = self.get_mut();
        if this.tx.as_ref().is_none_or(oneshot::Sender::is_closed) {
            return Poll::Ready(Ok(StreamResult::Dropped));
        }
        let mut source = source.as_direct(store);
        let chunk = match source.remaining() {
            Ok(chunk) => chunk,
            Err(error) => {
                if let Some(tx) = this.tx.take() {
                    let _ = tx.send(Err(CallError::Failed));
                }
                return Poll::Ready(Err(error));
            }
        };
        if chunk.len() > MAX_PAYLOAD_BYTES - this.buf.len() {
            if let Some(tx) = this.tx.take() {
                let _ = tx.send(Err(CallError::PayloadTooLarge));
            }
            return Poll::Ready(Ok(StreamResult::Dropped));
        }
        let n = chunk.len();
        this.buf.extend_from_slice(chunk);
        source.mark_read(n);
        Poll::Ready(Ok(StreamResult::Completed))
    }
}
