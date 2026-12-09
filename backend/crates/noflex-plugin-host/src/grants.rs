// SPDX-License-Identifier: AGPL-3.0-only
//
// What administrators let plugins do beyond what their manifests declare.
// Grants live in storage and apply live: every check reads the current
// `GrantSet`, and what holds authority over time (durable replay, analysis
// jobs, open ranges) checks again before each step. A declaration is never a
// grant: a grant is accepted only for what the plugin's manifest declares,
// and use still requires the declaration.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Instant,
};

use async_graphql::SimpleObject;
use noflex_core::{LibraryId, UserId};
use noflex_storage::{
    EventAudience, PluginGrant, Storage, StorageError, StorageResult,
    domain::{DurableTopic, LibraryKind},
};
use tokio::sync::{Mutex, watch};

use crate::{
    HookKind, LoadedPlugin, PluginId, PluginManifest, PluginRegistry,
    analysis::AnalysisGrants,
    dispatch::has_capability,
    events::{BUILTIN_VERSION, USER_TOPICS},
    providers::{self, ProviderRoutes},
};

/// The most durable (plugin, topic) pairs granted at once, each a replay worker.
pub(crate) const MAX_DURABLE_SUBSCRIPTIONS: usize = 32;

/// A kind of grant, as [`GrantSet::unchanged_since`] tracks when a plugin's
/// last widened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum GrantKind {
    UserEvents,
    PhotoPreviews,
    MediaRead,
    Analysis,
    ProviderRoute,
    PublicRoutes,
    ApiMounts,
    DurableEvents,
}

impl GrantKind {
    fn of(grant: &PluginGrant) -> Self {
        match grant {
            PluginGrant::UserEvents { .. } => Self::UserEvents,
            PluginGrant::PhotoPreviews { .. } => Self::PhotoPreviews,
            PluginGrant::MediaRead { .. } => Self::MediaRead,
            PluginGrant::Analysis { .. } => Self::Analysis,
            PluginGrant::ProviderRoute { .. } => Self::ProviderRoute,
            PluginGrant::PublicRoutes { .. } => Self::PublicRoutes,
            PluginGrant::ApiMounts { .. } => Self::ApiMounts,
            PluginGrant::DurableEvents { .. } => Self::DurableEvents,
        }
    }
}

/// Every plugin's grants as of one change. Immutable: a change publishes a
/// new set, so a check reads one consistent view.
#[derive(Debug, Default, Clone)]
pub struct GrantSet {
    user_events: HashMap<String, HashMap<String, EventAudience>>,
    photo_previews: HashMap<String, Vec<UserId>>,
    media_read: HashMap<String, Vec<LibraryId>>,
    analysis: AnalysisGrants,
    provider_routes: ProviderRoutes,
    public_routes: HashMap<String, Vec<String>>,
    api_mounts: HashMap<String, Vec<String>>,
    durable: HashMap<String, Vec<DurableTopic>>,
    /// When each plugin's grant of a kind last gained something.
    widened: HashMap<(String, GrantKind), Instant>,
}

impl GrantSet {
    fn from_rows(rows: Vec<(String, PluginGrant)>) -> Self {
        let mut set = Self::default();
        for (plugin, grant) in rows {
            set.apply(&plugin, grant);
        }
        set
    }

    /// Put `grant` in place of what `plugin` had in its slot.
    fn apply(&mut self, plugin: &str, grant: PluginGrant) {
        fn put<V>(map: &mut HashMap<String, V>, plugin: &str, value: V, empty: bool) {
            if empty {
                map.remove(plugin);
            } else {
                map.insert(plugin.to_owned(), value);
            }
        }
        let empty = grant.is_empty();
        match grant {
            PluginGrant::UserEvents { topic, users } => {
                let topics = self.user_events.entry(plugin.to_owned()).or_default();
                put(topics, &topic, users, empty);
                if topics.is_empty() {
                    self.user_events.remove(plugin);
                }
            }
            PluginGrant::PhotoPreviews { owners } => {
                put(&mut self.photo_previews, plugin, owners, empty)
            }
            PluginGrant::MediaRead { libraries } => {
                put(&mut self.media_read, plugin, libraries, empty)
            }
            PluginGrant::Analysis { libraries } => {
                put(&mut self.analysis, plugin, libraries, empty)
            }
            PluginGrant::ProviderRoute {
                contract,
                providers,
            } => {
                let contracts = self.provider_routes.entry(plugin.to_owned()).or_default();
                put(contracts, &contract, providers, empty);
                if contracts.is_empty() {
                    self.provider_routes.remove(plugin);
                }
            }
            PluginGrant::PublicRoutes { routes } => {
                put(&mut self.public_routes, plugin, routes, empty)
            }
            PluginGrant::DurableEvents { topics } => put(&mut self.durable, plugin, topics, empty),
            PluginGrant::ApiMounts { prefixes } => {
                put(&mut self.api_mounts, plugin, prefixes, empty)
            }
        }
    }

    /// Whether `grant` allows `plugin` anything it isn't allowed now.
    fn widens(&self, plugin: &str, grant: &PluginGrant) -> bool {
        fn adds<T: PartialEq>(new: &[T], old: Option<&Vec<T>>) -> bool {
            new.iter()
                .any(|item| old.is_none_or(|old| !old.contains(item)))
        }
        match grant {
            PluginGrant::UserEvents { topic, users } => {
                match (
                    users,
                    self.user_events.get(plugin).and_then(|t| t.get(topic)),
                ) {
                    (_, Some(EventAudience::Everyone)) => false,
                    (EventAudience::Everyone, _) => true,
                    (EventAudience::Users(new), Some(EventAudience::Users(old))) => {
                        adds(new, Some(old))
                    }
                    (EventAudience::Users(new), None) => !new.is_empty(),
                }
            }
            PluginGrant::PhotoPreviews { owners } => adds(owners, self.photo_previews.get(plugin)),
            PluginGrant::MediaRead { libraries } => adds(libraries, self.media_read.get(plugin)),
            PluginGrant::Analysis { libraries } => adds(libraries, self.analysis.get(plugin)),
            PluginGrant::ProviderRoute {
                contract,
                providers,
            } => adds(
                providers,
                self.provider_routes
                    .get(plugin)
                    .and_then(|c| c.get(contract)),
            ),
            PluginGrant::PublicRoutes { routes } => adds(routes, self.public_routes.get(plugin)),
            PluginGrant::DurableEvents { topics } => adds(topics, self.durable.get(plugin)),
            PluginGrant::ApiMounts { prefixes } => adds(prefixes, self.api_mounts.get(plugin)),
        }
    }

    /// Whether `plugin` may receive direct events on `topic` about `user`.
    pub fn user_event_allowed(&self, plugin: &str, topic: &str, user: UserId) -> bool {
        self.user_events
            .get(plugin)
            .and_then(|topics| topics.get(topic))
            .is_some_and(|audience| audience.includes(user))
    }

    /// Whether `plugin` may receive direct events on `topic` about everyone,
    /// which alone covers an event naming no user.
    pub fn user_event_for_everyone(&self, plugin: &str, topic: &str) -> bool {
        self.user_events
            .get(plugin)
            .and_then(|topics| topics.get(topic))
            .is_some_and(|audience| matches!(audience, EventAudience::Everyone))
    }

    /// Whether `plugin` may read `owner`'s managed Photos previews.
    pub fn photo_preview_allowed(&self, plugin: &str, owner: UserId) -> bool {
        self.photo_previews
            .get(plugin)
            .is_some_and(|owners| owners.contains(&owner))
    }

    /// The libraries `plugin` may read through `host-media`; empty denies.
    pub fn media_libraries(&self, plugin: &str) -> &[LibraryId] {
        self.media_read.get(plugin).map_or(&[], Vec::as_slice)
    }

    /// Analysis libraries by provider plugin.
    pub fn analysis(&self) -> &AnalysisGrants {
        &self.analysis
    }

    /// Every caller's provider routes.
    pub fn provider_routes(&self) -> &ProviderRoutes {
        &self.provider_routes
    }

    /// Whether `plugin`'s public route `key` may be served.
    pub fn public_route_allowed(&self, plugin: &str, key: &str) -> bool {
        self.public_routes
            .get(plugin)
            .is_some_and(|keys| keys.iter().any(|granted| granted == key))
    }

    /// Whether `plugin`'s `[api_mount]` at `prefix` may be served.
    pub fn api_mount_allowed(&self, plugin: &str, prefix: &str) -> bool {
        self.api_mounts
            .get(plugin)
            .is_some_and(|prefixes| prefixes.iter().any(|granted| granted == prefix))
    }

    /// Whether `plugin` takes `topic` from the durable outbox.
    pub fn durable(&self, plugin: &str, topic: DurableTopic) -> bool {
        self.durable
            .get(plugin)
            .is_some_and(|topics| topics.contains(&topic))
    }

    /// Every durable (plugin, topic) pair.
    pub(crate) fn durable_pairs(&self) -> impl Iterator<Item = (&str, DurableTopic)> {
        self.durable
            .iter()
            .flat_map(|(plugin, topics)| topics.iter().map(move |topic| (plugin.as_str(), *topic)))
    }

    /// Whether nothing `plugin` holds of `kind` was granted after `started`,
    /// so a call begun then may still use what's granted now: a grant never
    /// widens a call already under way. Revocation needs no check here, as
    /// every use reads the current set.
    pub(crate) fn unchanged_since(&self, plugin: &str, kind: GrantKind, started: Instant) -> bool {
        self.widened
            .get(&(plugin.to_owned(), kind))
            .is_none_or(|at| *at < started)
    }

    /// `plugin`'s grants, one per slot.
    pub fn of(&self, plugin: &str) -> Vec<PluginGrant> {
        let mut grants = Vec::new();
        for (topic, users) in self.user_events.get(plugin).into_iter().flatten() {
            grants.push(PluginGrant::UserEvents {
                topic: topic.clone(),
                users: users.clone(),
            });
        }
        if let Some(owners) = self.photo_previews.get(plugin) {
            grants.push(PluginGrant::PhotoPreviews {
                owners: owners.clone(),
            });
        }
        if let Some(libraries) = self.media_read.get(plugin) {
            grants.push(PluginGrant::MediaRead {
                libraries: libraries.clone(),
            });
        }
        if let Some(libraries) = self.analysis.get(plugin) {
            grants.push(PluginGrant::Analysis {
                libraries: libraries.clone(),
            });
        }
        for (contract, providers) in self.provider_routes.get(plugin).into_iter().flatten() {
            grants.push(PluginGrant::ProviderRoute {
                contract: contract.clone(),
                providers: providers.clone(),
            });
        }
        if let Some(routes) = self.public_routes.get(plugin) {
            grants.push(PluginGrant::PublicRoutes {
                routes: routes.clone(),
            });
        }
        if let Some(prefixes) = self.api_mounts.get(plugin) {
            grants.push(PluginGrant::ApiMounts {
                prefixes: prefixes.clone(),
            });
        }
        if let Some(topics) = self.durable.get(plugin) {
            grants.push(PluginGrant::DurableEvents {
                topics: topics.clone(),
            });
        }
        grants
    }
}

/// The grants in force, shared by the registry, the server's media service
/// and whatever else checks them. Changes go to storage first, then publish
/// a new [`GrantSet`] to [`Self::current`] and every [`Self::subscribe`]r.
/// Without storage (minimal embeds, tests) grants live in memory.
pub struct PluginGrants {
    storage: Option<Arc<dyn Storage>>,
    current: watch::Sender<Arc<GrantSet>>,
    /// Serializes changes, so each publishes over the one before.
    writes: Mutex<()>,
}

impl Default for PluginGrants {
    fn default() -> Self {
        Self {
            storage: None,
            current: watch::Sender::new(Arc::default()),
            writes: Mutex::new(()),
        }
    }
}

impl PluginGrants {
    /// The grants kept in `storage`, which changes are written to.
    ///
    /// # Errors
    ///
    /// Storage failing to read them.
    pub async fn load(storage: Arc<dyn Storage>) -> StorageResult<Self> {
        let set = GrantSet::from_rows(storage.plugin_grants().await?);
        Ok(Self {
            storage: Some(storage),
            current: watch::Sender::new(Arc::new(set)),
            writes: Mutex::new(()),
        })
    }

    /// The grants in force now.
    pub fn current(&self) -> Arc<GrantSet> {
        self.current.borrow().clone()
    }

    /// Follow changes; the receiver starts at the current set.
    pub fn subscribe(&self) -> watch::Receiver<Arc<GrantSet>> {
        self.current.subscribe()
    }

    /// Replace `plugin`'s grant of `grant`'s kind, unchecked against any
    /// manifest; [`PluginRegistry::set_grant`] is the checked way in.
    ///
    /// # Errors
    ///
    /// Storage refusing the change, which then doesn't apply.
    pub async fn set(&self, plugin: &str, grant: PluginGrant) -> StorageResult<()> {
        self.set_checked(plugin, grant, |_| Ok::<_, StorageError>(()))
            .await
    }

    /// [`Self::set`] once `check` accepts the set the change would make,
    /// judged with no other change in between.
    async fn set_checked<E: From<StorageError>>(
        &self,
        plugin: &str,
        grant: PluginGrant,
        check: impl FnOnce(&GrantSet) -> Result<(), E>,
    ) -> Result<(), E> {
        let _write = self.writes.lock().await;
        let mut next = (*self.current()).clone();
        let widens = next.widens(plugin, &grant);
        let kind = GrantKind::of(&grant);
        next.apply(plugin, grant.clone());
        check(&next)?;
        if let Some(storage) = &self.storage {
            storage.set_plugin_grant(plugin, &grant).await?;
        }
        if widens {
            next.widened
                .insert((plugin.to_owned(), kind), Instant::now());
        }
        self.current.send_replace(Arc::new(next));
        Ok(())
    }

    /// Read the grants back from storage, after a user or library they may
    /// name was deleted. A reload only ever narrows them.
    ///
    /// # Errors
    ///
    /// Storage failing to read them; the current set stays.
    pub async fn reload(&self) -> StorageResult<()> {
        let Some(storage) = &self.storage else {
            return Ok(());
        };
        let _write = self.writes.lock().await;
        let mut next = GrantSet::from_rows(storage.plugin_grants().await?);
        next.widened = self.current().widened.clone();
        self.current.send_replace(Arc::new(next));
        Ok(())
    }
}

/// Why [`PluginRegistry::set_grant`] refused a grant.
#[derive(Debug, thiserror::Error)]
pub enum GrantError {
    /// The plugin isn't loaded, so there's no manifest to check against.
    #[error("the plugin isn't loaded")]
    NotLoaded,
    /// What the grant names isn't something the plugin may be granted.
    #[error("{0}")]
    Invalid(String),
    /// A user or library it names doesn't exist.
    #[error("a user or library it names doesn't exist")]
    UnknownTarget,
    #[error("storage: {0}")]
    Storage(StorageError),
}

impl From<StorageError> for GrantError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::Constraint(_) => Self::UnknownTarget,
            other => Self::Storage(other),
        }
    }
}

impl GrantError {
    /// Whether the administrator's request was at fault, so the message is
    /// theirs to read.
    pub fn is_bad_input(&self) -> bool {
        !matches!(self, Self::Storage(_))
    }
}

impl PluginRegistry {
    /// The grants this registry checks, shared with whatever else checks them.
    pub fn grants(&self) -> &Arc<PluginGrants> {
        &self.grants
    }

    /// Replace `id`'s grant of `grant`'s kind, once its manifest declares
    /// what the grant names. It applies at once: new work sees it, work
    /// already under way never gains from it, and a revocation stops new
    /// work. An empty grant revokes, loaded or not.
    ///
    /// # Errors
    ///
    /// [`GrantError::is_bad_input`] for a grant the plugin can't be given;
    /// otherwise storage failing, and the grant is unchanged.
    pub async fn set_grant(&self, id: &PluginId, grant: PluginGrant) -> Result<(), GrantError> {
        if grant.is_empty() {
            return self.grants.set(&id.0, grant).await.map_err(Into::into);
        }
        let plugin = self.get_plugin(id).ok_or(GrantError::NotLoaded)?;
        check_declared(&plugin, &grant)?;
        if let PluginGrant::MediaRead { libraries } | PluginGrant::Analysis { libraries } = &grant {
            self.check_libraries(libraries).await?;
        }
        let plugins = self.plugins_handle();
        self.grants
            .set_checked(&id.0, grant, |next| {
                let pairs = next.durable_pairs().count();
                if pairs > MAX_DURABLE_SUBSCRIPTIONS {
                    return Err(GrantError::Invalid(format!(
                        "at most {MAX_DURABLE_SUBSCRIPTIONS} topics can be delivered durably across all plugins"
                    )));
                }
                let live = plugins.read().expect("registry lock poisoned");
                match providers::dependency_cycle(&live, next.provider_routes()) {
                    Some(cycle) => Err(GrantError::Invalid(cycle)),
                    None => Ok(()),
                }
            })
            .await
    }

    /// Refuse a Photos library: its files are its owner's alone.
    async fn check_libraries(&self, libraries: &[LibraryId]) -> Result<(), GrantError> {
        let Some(storage) = &self.storage else {
            return Ok(());
        };
        for id in libraries {
            let library = storage
                .get_library(*id)
                .await?
                .ok_or(GrantError::UnknownTarget)?;
            if library.kind == LibraryKind::Photos {
                return Err(GrantError::Invalid(
                    "a Photos library can't be granted to a plugin".into(),
                ));
            }
        }
        Ok(())
    }

    /// What `manifest`'s plugin can be granted, and what it has.
    pub fn access(&self, manifest: &PluginManifest) -> PluginAccess {
        let grants = self.grants.current();
        let id = manifest.plugin_id.as_str();
        let loaded = self.get_plugin(&PluginId(id.to_owned()));
        let exports = |hook| loaded.as_ref().is_some_and(|plugin| plugin.exports(hook));
        let consumes = |topic: &str| {
            exports(HookKind::EventConsumer) && manifest.receives_event(topic, BUILTIN_VERSION)
        };
        let declares = |capability| has_capability(&manifest.capabilities, capability);

        let granted_events = grants.user_events.get(id);
        let user_events = USER_TOPICS
            .iter()
            .filter(|topic| {
                consumes(topic)
                    || granted_events.is_some_and(|granted| granted.contains_key(**topic))
            })
            .map(|topic| {
                let audience = granted_events.and_then(|granted| granted.get(*topic));
                PluginEventAccess {
                    topic: (*topic).to_owned(),
                    everyone: matches!(audience, Some(EventAudience::Everyone)),
                    users: match audience {
                        Some(EventAudience::Users(users)) => users.clone(),
                        _ => Vec::new(),
                    },
                }
            })
            .collect();

        let libraries = |declared: bool, granted: Option<&Vec<LibraryId>>| {
            declared.then(|| PluginLibraryAccess {
                libraries: granted.cloned().unwrap_or_default(),
            })
        };

        let provider_routes = if declares("providers.call") {
            let live = self.loaded();
            let mut contracts: Vec<(String, bool)> = manifest
                .provider_dependencies
                .iter()
                .map(|dep| (dep.contract.clone(), dep.required))
                .collect();
            let mut add = |contract: &str| {
                if !contracts.iter().any(|(known, _)| known == contract) {
                    contracts.push((contract.to_owned(), false));
                }
            };
            for contract in grants
                .provider_routes
                .get(id)
                .into_iter()
                .flatten()
                .map(|(c, _)| c)
            {
                add(contract);
            }
            for plugin in live.iter().filter(|plugin| plugin.id.0 != id) {
                for contract in providers::served_contracts(plugin) {
                    add(&contract);
                }
            }
            contracts
                .into_iter()
                .map(|(contract, required)| PluginProviderRoute {
                    candidates: live
                        .iter()
                        .filter(|plugin| {
                            plugin.id.0 != id
                                && providers::served_contracts(plugin).contains(&contract)
                        })
                        .map(|plugin| plugin.id.0.clone())
                        .collect(),
                    providers: grants
                        .provider_routes
                        .get(id)
                        .and_then(|routes| routes.get(&contract))
                        .cloned()
                        .unwrap_or_default(),
                    declared: manifest
                        .provider_dependencies
                        .iter()
                        .any(|dep| dep.contract == contract),
                    required,
                    contract,
                })
                .collect()
        } else {
            Vec::new()
        };

        PluginAccess {
            user_events,
            media_read: libraries(declares("media.read"), grants.media_read.get(id)),
            photo_previews: declares("photos.preview").then(|| PluginOwnerAccess {
                owners: grants.photo_previews.get(id).cloned().unwrap_or_default(),
            }),
            analysis: libraries(
                !manifest.analysis.is_empty() && exports(HookKind::AnalysisProvider),
                grants.analysis.get(id),
            ),
            provider_routes,
            public_routes: manifest
                .routes
                .iter()
                .filter(|route| route.public)
                .map(|route| PluginPublicRoute {
                    key: route.key.clone(),
                    method: route.method.clone(),
                    path: route.path.clone(),
                    per_user: route.per_user,
                    granted: grants.public_route_allowed(id, &route.key),
                })
                .collect(),
            api_mount: manifest
                .api_mount
                .as_ref()
                .filter(|_| exports(HookKind::ApiMount))
                .map(|mount| PluginApiMount {
                    prefix: mount.prefix.clone(),
                    granted: grants.api_mount_allowed(id, &mount.prefix),
                }),
            durable_events: DurableTopic::ALL
                .into_iter()
                .filter(|topic| consumes(topic.as_str()))
                .map(|topic| PluginDurableTopic {
                    topic: topic.as_str().to_owned(),
                    granted: grants.durable(id, topic),
                })
                .collect(),
        }
    }
}

/// Refuse a grant for anything `plugin`'s manifest doesn't declare.
fn check_declared(plugin: &LoadedPlugin, grant: &PluginGrant) -> Result<(), GrantError> {
    let manifest = &plugin.manifest;
    let declares = |capability| has_capability(&manifest.capabilities, capability);
    let consumes = |topic: &str| {
        plugin.exports(HookKind::EventConsumer) && manifest.receives_event(topic, BUILTIN_VERSION)
    };
    let refuse = |what: String| Err(GrantError::Invalid(what));
    match grant {
        PluginGrant::UserEvents { topic, .. } => {
            if !USER_TOPICS.contains(&topic.as_str()) {
                return refuse(format!("`{topic}` isn't an event about a user"));
            }
            if !consumes(topic) {
                return refuse(format!("the plugin doesn't consume `{topic}`"));
            }
        }
        PluginGrant::PhotoPreviews { .. } if !declares("photos.preview") => {
            return refuse("the plugin doesn't declare `photos.preview`".into());
        }
        PluginGrant::MediaRead { .. } if !declares("media.read") => {
            return refuse("the plugin doesn't declare `media.read`".into());
        }
        PluginGrant::Analysis { .. }
            if manifest.analysis.is_empty() || !plugin.exports(HookKind::AnalysisProvider) =>
        {
            return refuse("the plugin doesn't analyse media".into());
        }
        PluginGrant::ProviderRoute {
            contract,
            providers: ids,
        } => {
            if !declares("providers.call") {
                return refuse("the plugin doesn't declare `providers.call`".into());
            }
            if !providers::valid_contract(contract) {
                return refuse(format!("`{contract}` isn't a contract name"));
            }
            if ids.len() > providers::MAX_CANDIDATES {
                return refuse(format!(
                    "a route takes at most {} providers",
                    providers::MAX_CANDIDATES
                ));
            }
            if let Some(id) = ids
                .iter()
                .find(|id| !providers::valid_provider_id(id) || **id == plugin.id.0)
            {
                return refuse(format!("`{id}` can't serve this plugin"));
            }
        }
        PluginGrant::PublicRoutes { routes } => {
            let public: HashSet<_> = manifest
                .routes
                .iter()
                .filter(|route| route.public)
                .map(|route| route.key.as_str())
                .collect();
            if let Some(key) = routes.iter().find(|key| !public.contains(key.as_str())) {
                return refuse(format!("`{key}` isn't one of the plugin's public routes"));
            }
        }
        PluginGrant::ApiMounts { prefixes } => {
            let declared = manifest
                .api_mount
                .as_ref()
                .filter(|_| plugin.exports(HookKind::ApiMount))
                .map(|mount| mount.prefix.as_str());
            if let Some(prefix) = prefixes.iter().find(|p| Some(p.as_str()) != declared) {
                return refuse(format!("the plugin doesn't mount an API at `/{prefix}`"));
            }
        }
        PluginGrant::DurableEvents { topics } => {
            if let Some(topic) = topics.iter().find(|topic| !consumes(topic.as_str())) {
                return refuse(format!("the plugin doesn't consume `{}`", topic.as_str()));
            }
        }
        _ => {}
    }
    Ok(())
}

/// What a plugin can be granted beyond its manifest, and what it has: only
/// what the manifest declares is offered.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginAccess {
    /// Direct events about users, one per such topic the plugin consumes.
    pub user_events: Vec<PluginEventAccess>,
    /// Libraries whose files it may read, when it declares `media.read`.
    pub media_read: Option<PluginLibraryAccess>,
    /// Owners whose Photos previews it may read for them, when it declares
    /// `photos.preview`.
    pub photo_previews: Option<PluginOwnerAccess>,
    /// Libraries its `[[analysis]]` claims may analyse, when it has any.
    pub analysis: Option<PluginLibraryAccess>,
    /// The providers its calls may reach per contract, when it declares
    /// `providers.call`: the contracts it depends on, those other loaded
    /// plugins serve, and any it's granted.
    pub provider_routes: Vec<PluginProviderRoute>,
    /// Its routes declared `public = true`, served without signing in only
    /// when granted.
    pub public_routes: Vec<PluginPublicRoute>,
    /// Its `[api_mount]`, served at the server's root only when granted.
    pub api_mount: Option<PluginApiMount>,
    /// The topics it consumes that can be delivered from the durable outbox,
    /// retried and replayed after downtime, rather than live.
    pub durable_events: Vec<PluginDurableTopic>,
}

/// An API a plugin serves at the server's `/{prefix}/` for apps outside
/// NoFlex.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginApiMount {
    pub prefix: String,
    pub granted: bool,
}

/// Whose direct events on one topic a plugin receives.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginEventAccess {
    pub topic: String,
    /// Every user's, those created later included; `users` is then empty.
    pub everyone: bool,
    pub users: Vec<UserId>,
}

/// Libraries granted for one purpose.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginLibraryAccess {
    pub libraries: Vec<LibraryId>,
}

/// Owners whose Photos previews a plugin may read, acting for them.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginOwnerAccess {
    pub owners: Vec<UserId>,
}

/// The providers a plugin's calls on one contract may reach.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginProviderRoute {
    pub contract: String,
    /// Whether the manifest lists it in `[[provider_dependencies]]`.
    pub declared: bool,
    /// Whether the plugin serves no provider calls until it's routed.
    pub required: bool,
    /// Granted, preferred first.
    pub providers: Vec<String>,
    /// Loaded plugins that serve the contract, any of which may be granted.
    pub candidates: Vec<String>,
}

/// One public route and whether it's served.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginPublicRoute {
    pub key: String,
    pub method: String,
    /// Under `/api/plugins/<plugin id>/`.
    pub path: String,
    /// Whether it's served only through each user's own secret URL, which
    /// every signed-in user can make once it's granted.
    pub per_user: bool,
    pub granted: bool,
}

/// One durable-capable topic and whether it's delivered durably.
#[derive(Debug, Clone, SimpleObject)]
pub struct PluginDurableTopic {
    pub topic: String,
    pub granted: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widening_is_only_what_adds() {
        let plugin = "p";
        let user = UserId::new();
        let mut set = GrantSet::default();
        let events = |users| PluginGrant::UserEvents {
            topic: "work-played".into(),
            users,
        };
        assert!(set.widens(plugin, &events(EventAudience::Users(vec![user]))));
        assert!(!set.widens(plugin, &events(EventAudience::Users(vec![]))));
        set.apply(plugin, events(EventAudience::Users(vec![user])));
        assert!(!set.widens(plugin, &events(EventAudience::Users(vec![user]))));
        assert!(set.widens(plugin, &events(EventAudience::Everyone)));
        set.apply(plugin, events(EventAudience::Everyone));
        assert!(!set.widens(plugin, &events(EventAudience::Users(vec![UserId::new()]))));

        let route = |providers: &[&str]| PluginGrant::ProviderRoute {
            contract: "example/x".into(),
            providers: providers.iter().map(|p| (*p).to_owned()).collect(),
        };
        set.apply(plugin, route(&["a", "b"]));
        assert!(
            !set.widens(plugin, &route(&["b", "a"])),
            "reordering adds nothing"
        );
        assert!(set.widens(plugin, &route(&["b", "c"])));
    }

    #[tokio::test]
    async fn a_call_never_gains_what_was_granted_after_it_began() {
        let grants = PluginGrants::default();
        let library = LibraryId::new();
        let before = Instant::now();
        grants
            .set(
                "p",
                PluginGrant::MediaRead {
                    libraries: vec![library],
                },
            )
            .await
            .expect("grant");
        let current = grants.current();
        assert_eq!(current.media_libraries("p"), [library]);
        assert!(!current.unchanged_since("p", GrantKind::MediaRead, before));
        assert!(current.unchanged_since("p", GrantKind::PublicRoutes, before));
        let after = Instant::now();
        assert!(current.unchanged_since("p", GrantKind::MediaRead, after));

        // Narrowing leaves a call begun before it free to use what's left.
        grants
            .set("p", PluginGrant::MediaRead { libraries: vec![] })
            .await
            .expect("revoke");
        let current = grants.current();
        assert!(current.media_libraries("p").is_empty());
        assert!(current.unchanged_since("p", GrantKind::MediaRead, after));
    }
}
