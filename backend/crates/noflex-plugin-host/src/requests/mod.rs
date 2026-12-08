// SPDX-License-Identifier: AGPL-3.0-only
//
// Viewers' requests for titles outside the library. NoFlex owns them end to
// end: who may ask, approval, quotas and the audit trail are the server's,
// whichever acquisition service fetches the title. A service only ever
// receives approved requests, and only NoFlex's library says a request is
// playable.

mod edit;
pub mod lifecycle;
pub mod policy;
mod watchlist;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex},
    time::Instant,
};

use noflex_core::{
    DomainEventBus, ExternalId, MediaRequestId, NotificationId, UserId, Vocabulary, WorkId,
    WorkKind,
    events::{DomainEvent, RequestAction},
};
use noflex_storage::{
    Storage, StorageError,
    domain::{User, Work},
    query::ListWorksQuery,
    requests::{
        MediaRequest, Notification, NotificationKind, RequestDownload, RequestEvent,
        RequestFieldChange, RequestFilter, RequestOptions, RequestOrigin, RequestQuality,
        RequestStatus,
    },
};
use time::OffsetDateTime;
use tokio::sync::{Notify, broadcast};

pub use self::{
    edit::{ChosenOption, RequestChanges, RequestTarget, RequestUpdate},
    policy::{AcquisitionRoute, RequestPolicy, RequestSettings},
    watchlist::{NewWatchlistItem, PREFERENCES_KEY, RequestPreferences},
};
use self::{
    lifecycle::{
        Ask, Availability, covers, has_all, identity, season_target, series_availability,
        status_for, sync_interval, with_library,
    },
    policy::{RouteQuery, routes},
};
use crate::{
    HookKind, MetadataService, PluginId, ProviderError,
    catalog::{Catalog, ImageRef},
    integration_hooks::{AcquisitionAnswer, AcquisitionOp, acq},
    registry::to_wit_kind,
    segment_providers::{provider_error, to_wit_ids},
};

/// Why a request couldn't be made or changed. Every message is written for
/// the viewer who tried.
#[derive(Debug, thiserror::Error)]
pub enum RequestError {
    #[error("Requests are turned off on this server")]
    Disabled,
    #[error("{0}")]
    NotAllowed(String),
    #[error("You’ve reached your limit of {limit} requests every {days} days")]
    QuotaReached { limit: u32, days: u32 },
    #[error("It’s already in the library")]
    AlreadyAvailable,
    #[error("This title can’t be requested: nothing identifies it")]
    NoIdentity,
    #[error("Request not found")]
    NotFound,
    #[error("{0}")]
    InvalidInput(String),
    #[error(transparent)]
    Storage(#[from] StorageError),
}

/// What a viewer asks for.
#[derive(Debug, Clone, Default)]
pub struct NewRequest {
    pub kind: Option<WorkKind>,
    pub external_ids: Vec<ExternalId>,
    pub title: String,
    pub year: Option<i32>,
    pub quality: RequestQuality,
    pub seasons: Vec<u32>,
    pub episodes: Vec<noflex_storage::requests::EpisodeNumber>,
    pub monitor_future: bool,
    pub comment: Option<String>,
    /// The poster discovery offered for it, kept in the image cache when
    /// the request is made.
    pub poster: Option<ImageRef>,
    /// A poster already kept in the image cache, by its file name there.
    pub kept_poster: Option<String>,
    pub anime: bool,
    pub language: Option<String>,
    pub library_id: Option<noflex_core::LibraryId>,
    /// Choices of how the service fetches it; only a user with the
    /// advanced permission's are kept.
    pub options: Option<RequestOptions>,
    /// Where it was asked: in NoFlex, or by adding it to the watchlist.
    pub origin: RequestOrigin,
}

/// One of an acquisition plugin's connections, and what it says it is.
#[derive(Debug, Clone)]
pub struct AcquisitionConnection {
    pub plugin_id: String,
    pub plugin_name: String,
    pub connection_id: String,
    pub name: String,
    /// Whether it's a 4K or an anime server, as it describes itself.
    pub quality_4k: bool,
    pub anime: bool,
    pub info: Result<acq::ConnectionInfo, ProviderError>,
}

/// How long a connection's description is trusted for routing.
const DESCRIBE_TTL: std::time::Duration = std::time::Duration::from_secs(10 * 60);
/// How long a request's aired episode counts are trusted before discovery
/// is asked again.
const AIRED_TTL: time::Duration = time::Duration::hours(6);
/// Where kept posters of titles outside the library live, under the image
/// cache.
pub const TITLE_ART_DIR: &str = "title-art";
/// Failed submissions or syncs in a row before a request fails for good.
const MAX_ATTEMPTS: u32 = 8;

/// Serialises read-decide-write on one request across the reconciler and
/// administrators' actions.
#[derive(Default)]
struct Locks(Mutex<HashMap<MediaRequestId, Arc<tokio::sync::Mutex<()>>>>);

impl Locks {
    async fn hold(&self, id: MediaRequestId) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut map = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            map.retain(|_, l| Arc::strong_count(l) > 1);
            map.entry(id).or_default().clone()
        };
        lock.lock_owned().await
    }
}

pub struct RequestService {
    storage: Arc<dyn Storage>,
    metadata: Arc<MetadataService>,
    catalog: Arc<Catalog>,
    locks: Locks,
    described: Mutex<HashMap<(String, String), (Instant, acq::ConnectionInfo)>>,
    image_dir: Option<std::path::PathBuf>,
    mirrored_at: Mutex<HashMap<(String, String), OffsetDateTime>>,
    wake: Arc<Notify>,
    changes: broadcast::Sender<RequestChange>,
    events: Option<DomainEventBus>,
}

/// What changed, for live views.
#[derive(Debug, Clone, Copy)]
pub enum RequestChange {
    Request(MediaRequestId),
    Notification(UserId),
}

fn now() -> OffsetDateTime {
    OffsetDateTime::now_utc()
}

impl RequestService {
    pub fn new(
        storage: Arc<dyn Storage>,
        metadata: Arc<MetadataService>,
        catalog: Arc<Catalog>,
    ) -> Self {
        Self {
            storage,
            metadata,
            catalog,
            locks: Locks::default(),
            described: Mutex::default(),
            image_dir: None,
            mirrored_at: Mutex::default(),
            wake: Arc::new(Notify::new()),
            changes: broadcast::channel(256).0,
            events: None,
        }
    }

    /// Announce every transition on `bus` as `request-changed`, for
    /// plugins.
    #[must_use]
    pub fn with_events(mut self, bus: DomainEventBus) -> Self {
        self.events = Some(bus);
        self
    }

    /// Keep posters under `dir` (the image cache), in [`TITLE_ART_DIR`].
    #[must_use]
    pub fn with_image_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.image_dir = dir;
        self
    }

    /// The display name of the loaded plugin `id`; `None` once it's gone.
    pub fn plugin_name(&self, id: &str) -> Option<String> {
        self.metadata
            .registry()
            .get_plugin(&PluginId(id.to_string()))
            .map(|p| p.manifest.display_name.clone())
    }

    /// What the loaded plugins say of id namespaces.
    fn vocabulary(&self) -> &dyn Vocabulary {
        self.metadata.registry().as_ref()
    }

    /// The normalized ids that name the title itself, in the caller's order.
    pub fn title_identity(&self, ids: &[ExternalId]) -> Vec<ExternalId> {
        identity(Some(self.vocabulary()), ids)
    }

    /// The file a kept poster named `name` is at, when posters are kept and
    /// `name` is one this service wrote.
    pub fn poster_path(&self, name: &str) -> Option<std::path::PathBuf> {
        let safe = !name.is_empty()
            && name.len() <= 80
            && name
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b'.' || b.is_ascii_lowercase());
        (safe && !name.starts_with('.'))
            .then_some(self.image_dir.as_ref())
            .flatten()
            .map(|dir| dir.join(TITLE_ART_DIR).join(name))
    }

    /// Download `image` from the provider that offered it into the image
    /// cache and return its file name there: the hash of its bytes, so the
    /// same poster is kept once. `None` when posters aren't kept or the
    /// provider can't give it now; the request is made without one.
    pub async fn keep_poster(&self, image: &ImageRef) -> Option<String> {
        let dir = self.image_dir.as_ref()?.join(TITLE_ART_DIR);
        let (_, bytes) = match self.catalog.image(image, false).await {
            Ok(found) => found,
            Err(error) => {
                tracing::debug!(provider = %image.provider, %error, "requests: poster not kept");
                return None;
            }
        };
        let ext = crate::metadata_service::sniff_image(&bytes)?;
        let digest = {
            use sha2::Digest as _;
            let hash = sha2::Sha256::digest(&bytes);
            hash.iter()
                .take(16)
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        };
        let name = format!("{digest}.{ext}");
        let path = dir.join(&name);
        if tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Some(name);
        }
        let tmp = dir.join(format!(".{name}.{}", uuid::Uuid::now_v7().simple()));
        let written = async {
            tokio::fs::create_dir_all(&dir).await?;
            tokio::fs::write(&tmp, &bytes).await?;
            tokio::fs::rename(&tmp, &path).await
        }
        .await;
        match written {
            Ok(()) => Some(name),
            Err(error) => {
                let _ = tokio::fs::remove_file(&tmp).await;
                tracing::warn!(%error, "requests: poster not written");
                None
            }
        }
    }

    /// Notified whenever there's work for the reconciler.
    pub fn wake(&self) -> Arc<Notify> {
        self.wake.clone()
    }

    /// Requests and notifications as they change.
    pub fn subscribe(&self) -> broadcast::Receiver<RequestChange> {
        self.changes.subscribe()
    }

    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.catalog
    }

    pub fn storage(&self) -> &Arc<dyn Storage> {
        &self.storage
    }

    // ---- Settings -------------------------------------------------------

    /// # Errors
    /// Storage failing.
    pub async fn settings(&self) -> Result<RequestSettings, StorageError> {
        Ok(self
            .storage
            .integration_setting(policy::SETTINGS_KEY)
            .await?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default())
    }

    /// # Errors
    /// Storage failing.
    pub async fn save_settings(&self, settings: &RequestSettings) -> Result<(), StorageError> {
        let raw =
            serde_json::to_string(settings).map_err(|e| StorageError::Backend(Box::new(e)))?;
        self.storage
            .set_integration_setting(policy::SETTINGS_KEY, &raw)
            .await?;
        self.wake.notify_one();
        Ok(())
    }

    /// # Errors
    /// Storage failing.
    pub async fn routes(&self) -> Result<Vec<AcquisitionRoute>, StorageError> {
        Ok(self
            .storage
            .integration_setting(policy::ROUTES_KEY)
            .await?
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default())
    }

    /// # Errors
    /// [`RequestError::InvalidInput`] for a route naming no loaded
    /// acquisition plugin; storage failing.
    pub async fn save_routes(&self, routes: &[AcquisitionRoute]) -> Result<(), RequestError> {
        for r in routes {
            if r.name.trim().is_empty() {
                return Err(RequestError::InvalidInput(
                    "Every route needs a name".into(),
                ));
            }
            let exports = self
                .metadata
                .registry()
                .get_plugin(&PluginId(r.plugin_id.clone()))
                .is_some_and(|p| p.exports(HookKind::Acquisition));
            if !exports {
                return Err(RequestError::InvalidInput(format!(
                    "Route “{}” names a service that isn’t installed",
                    r.name
                )));
            }
        }
        let raw = serde_json::to_string(routes).map_err(|e| StorageError::Backend(Box::new(e)))?;
        self.storage
            .set_integration_setting(policy::ROUTES_KEY, &raw)
            .await?;
        Ok(())
    }

    /// What `user` may discover and request.
    ///
    /// # Errors
    /// Storage failing.
    pub async fn policy_for(&self, user: &User) -> Result<RequestPolicy, StorageError> {
        let settings = self.settings().await?;
        if user.is_admin {
            // Administrators may do anything, but discovery off is off for
            // everyone: it's what keeps browsing from reaching providers.
            return Ok(RequestPolicy {
                discover: settings.discovery_enabled,
                ..RequestPolicy::privileged()
            });
        }
        let mut policy = settings.defaults.clone();
        if let Some(over) = self.storage.user_request_policy(user.id).await? {
            policy = policy.with(&over);
        }
        if !settings.discovery_enabled {
            policy.discover = false;
        }
        if !settings.requests_enabled {
            policy.request_movies = false;
            policy.request_series = false;
            policy.auto_request_watchlist = false;
        }
        if user.role == noflex_core::UserRole::Guest {
            policy.report_problems = false;
        }
        Ok(policy)
    }

    // ---- Connections ----------------------------------------------------

    /// Every connection of every loaded acquisition plugin, described.
    pub async fn connections(&self, fresh: bool) -> Vec<AcquisitionConnection> {
        let registry = self.metadata.registry().clone();
        let mut out = Vec::new();
        for id in registry.exporters_of(HookKind::Acquisition) {
            let Some(plugin) = registry.get_plugin(&id) else {
                continue;
            };
            let Ok(connections) = registry.connections(&plugin.manifest).await else {
                continue;
            };
            for c in connections {
                let info = self.describe(&id.0, &c.id, fresh).await;
                let (quality_4k, anime) = info
                    .as_ref()
                    .map_or((false, false), |i| (i.quality_4k, i.anime));
                out.push(AcquisitionConnection {
                    plugin_id: id.0.clone(),
                    plugin_name: plugin.manifest.display_name.clone(),
                    connection_id: c.id.clone(),
                    name: c.name.clone(),
                    quality_4k,
                    anime,
                    info,
                });
            }
        }
        out
    }

    async fn describe(
        &self,
        plugin: &str,
        connection: &str,
        fresh: bool,
    ) -> Result<acq::ConnectionInfo, ProviderError> {
        let key = (plugin.to_string(), connection.to_string());
        if !fresh
            && let Some((at, info)) = lock(&self.described).get(&key)
            && at.elapsed() < DESCRIBE_TTL
        {
            return Ok(info.clone());
        }
        match self
            .call(plugin, connection, AcquisitionOp::Describe)
            .await?
        {
            AcquisitionAnswer::Info(info) => {
                lock(&self.described).insert(key, (Instant::now(), info.clone()));
                Ok(info)
            }
            _ => Err(ProviderError::Failed("unexpected answer".into())),
        }
    }

    async fn call(
        &self,
        plugin: &str,
        connection: &str,
        op: AcquisitionOp,
    ) -> Result<AcquisitionAnswer, ProviderError> {
        let loaded = self
            .metadata
            .registry()
            .get_plugin(&PluginId(plugin.to_string()))
            .filter(|p| p.exports(HookKind::Acquisition))
            .ok_or_else(|| ProviderError::Unavailable(format!("{plugin} isn’t installed")))?;
        match loaded.call_acquisition(connection.to_string(), op).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(e)) => Err(provider_error(e)),
            Err(e) => Err(ProviderError::from(e)),
        }
    }

    // ---- Making and deciding requests -----------------------------------

    /// Make a request for `user`, or join the open one for the same title
    /// and quality. Returns the request and whether it was joined.
    ///
    /// There's one open request per title and quality. One that already
    /// asks for everything `input` does is joined. One that asks for less
    /// (fewer seasons, or not those still to come) is joined and widened to
    /// what both want, when that needs no fresh approval: it's still
    /// pending, or `user`'s requests are approved as they're made.
    /// Otherwise a request of their own waits for approval, and approving
    /// it widens the open one and folds it in ([`Self::approve`]). A
    /// request is only ever widened: a part never absorbs the whole.
    ///
    /// # Errors
    /// [`RequestError`] when the user may not request it, has reached their
    /// quota, or the library already plays it.
    pub async fn create(
        &self,
        user: &User,
        input: NewRequest,
    ) -> Result<(MediaRequest, bool), RequestError> {
        self.create_as(user, user, input).await
    }

    /// Make a request on `requester`'s behalf, as `admin` chose it: it's the
    /// requester's (theirs to follow, and they're told what happens to it),
    /// decided as the administrator's own requests are, and it charges no
    /// quota of theirs.
    ///
    /// # Errors
    /// [`RequestError::NotAllowed`] unless `admin` is an administrator and
    /// `requester` may request at all; otherwise as [`Self::create`].
    pub async fn create_for(
        &self,
        admin: &User,
        requester: &User,
        input: NewRequest,
    ) -> Result<(MediaRequest, bool), RequestError> {
        if !admin.is_admin {
            return Err(RequestError::NotAllowed(
                "Only an administrator can request for someone else".into(),
            ));
        }
        if requester.role == noflex_core::UserRole::Guest {
            return Err(RequestError::NotAllowed(
                "Guests can’t have titles requested for them".into(),
            ));
        }
        self.create_as(admin, requester, input).await
    }

    /// A request for `requester`, allowed, approved and counted as `actor`
    /// decides.
    async fn create_as(
        &self,
        actor: &User,
        requester: &User,
        input: NewRequest,
    ) -> Result<(MediaRequest, bool), RequestError> {
        let user = actor;
        let kind = input
            .kind
            .filter(|k| matches!(k, WorkKind::Movie | WorkKind::Series))
            .ok_or_else(|| {
                RequestError::InvalidInput("Only films and series can be requested".into())
            })?;
        let settings = self.settings().await?;
        if !settings.requests_enabled && !user.is_admin {
            return Err(RequestError::Disabled);
        }
        let policy = self.policy_for(user).await?;
        if !policy.may_request(kind, input.quality) {
            return Err(RequestError::NotAllowed(match (kind, input.quality) {
                (_, RequestQuality::Uhd) if policy.may_request(kind, RequestQuality::Standard) => {
                    "You can’t request 4K".into()
                }
                (WorkKind::Movie, _) => "You can’t request films".into(),
                _ => "You can’t request series".into(),
            }));
        }
        let external_ids = noflex_core::ExternalId::normalize_all(input.external_ids.clone());
        let ids = identity(Some(self.vocabulary()), &external_ids);
        if ids.is_empty() {
            return Err(RequestError::NoIdentity);
        }
        if kind == WorkKind::Movie && (!input.seasons.is_empty() || !input.episodes.is_empty()) {
            return Err(RequestError::InvalidInput("A film has no seasons".into()));
        }
        let mut seasons = input.seasons.clone();
        seasons.sort_unstable();
        seasons.dedup();

        // One open request per title and quality: someone already asking
        // for it is joined, and widened to what this user wants too where
        // that needs no fresh approval: it still waits for a decision, or
        // this user's requests are approved as they're made. Widening
        // only ever grows a request, so nothing either asked for is lost.
        let ask = Ask {
            seasons: seasons.clone(),
            episodes: input.episodes.clone(),
            monitor_future: input.monitor_future,
        };
        let auto = policy.auto_approves(kind, input.quality);
        let widens = |r: &MediaRequest| r.status == RequestStatus::Pending || auto;
        let mut open: Vec<MediaRequest> = self
            .storage
            .open_media_requests(kind, &ids)
            .await?
            .into_iter()
            .filter(|r| r.quality == input.quality)
            .collect();
        open.sort_by_key(|r| r.created_at);
        let covering = open
            .iter()
            .find(|r| covers(r, &seasons, &input.episodes))
            .cloned();
        if let Some(existing) = &covering
            && (has_all(existing, &ask) || !widens(existing))
        {
            // Seasons still to come that would need approving aren't worth
            // a second request for everything else: they join as it is.
            self.join(existing, requester).await?;
            return Ok((existing.clone(), true));
        }

        // Asking for what already plays is a mistake, not a request. How
        // many episodes have aired is kept with it from the start, so it
        // never turns available on a guess.
        let mut probe = MediaRequest {
            kind,
            quality: input.quality,
            seasons: seasons.clone(),
            episodes: input.episodes.clone(),
            external_ids: external_ids.clone(),
            ..blank(kind)
        };
        self.refresh_aired(&mut probe).await;
        let (availability, _) = self.library_availability(&probe).await;
        if availability == Availability::Full {
            return Err(RequestError::AlreadyAvailable);
        }

        if let Some(limit) = policy.quota(kind) {
            let since = now() - time::Duration::days(i64::from(policy.quota_days));
            let used = self
                .storage
                .count_user_requests(requester.id, kind, since)
                .await?;
            if used >= limit {
                return Err(RequestError::QuotaReached {
                    limit,
                    days: policy.quota_days,
                });
            }
        }

        if let Some(existing) = covering.or_else(|| open.first().cloned())
            && widens(&existing)
        {
            match self.widen(actor, requester, existing.id, &ask).await {
                Ok(Some(widened)) => return Ok((widened, true)),
                Ok(None) => {}
                // Its service refused the change: asked separately instead.
                Err(RequestError::InvalidInput(error)) => {
                    tracing::info!(request = %existing.id, %error,
                        "requests: couldn't widen the open request; asking separately");
                }
                Err(error) => return Err(error),
            }
        }

        let (title, offered) = self.title_for(kind, &ids, &input.title).await;
        let poster = match (
            input.kept_poster.clone(),
            input.poster.as_ref().or(offered.as_ref()),
        ) {
            (Some(kept), _) => Some(kept),
            (None, Some(image)) => self.keep_poster(image).await,
            (None, None) => None,
        };
        let at = now();
        let request = MediaRequest {
            id: MediaRequestId::new(),
            title,
            year: input.year,
            external_ids,
            aired: probe.aired,
            aired_checked_at: probe.aired_checked_at,
            quality: input.quality,
            seasons,
            episodes: input.episodes,
            monitor_future: input.monitor_future,
            status: if auto {
                RequestStatus::Approved
            } else {
                RequestStatus::Pending
            },
            origin: input.origin,
            requested_by: Some(requester.id),
            made_by: (actor.id != requester.id).then_some(actor.id),
            created_at: at,
            updated_at: at,
            decided_by: auto.then_some(user.id),
            decided_at: auto.then_some(at),
            // Requested for them, the history says who decided: a note
            // about approving itself would read as the administrator's word.
            decision_note: (auto && actor.id == requester.id)
                .then(|| "Approved automatically".to_string()),
            comment: input
                .comment
                .map(|c| c.trim().chars().take(1000).collect::<String>())
                .filter(|c| !c.is_empty()),
            poster,
            anime: input.anime,
            language: input.language,
            library_id: input.library_id,
            options: if policy.advanced {
                input.options.unwrap_or_default()
            } else {
                RequestOptions::default()
            },
            next_sync_at: auto.then_some(at),
            ..blank(kind)
        };
        self.storage.upsert_media_request(&request).await?;
        self.event(
            &request,
            Some(user.id),
            "created",
            None,
            Some(request.status),
        )
        .await;
        if auto {
            self.wake.notify_one();
        } else {
            self.notify_admins(&request, NotificationKind::RequestPending)
                .await;
        }
        if request.made_by.is_some() {
            let by = actor.display_name.as_deref().unwrap_or(&actor.username);
            self.notify(
                requester.id,
                &request,
                NotificationKind::RequestApproved,
                Some(format!("{by} requested it for you")),
            )
            .await;
        }
        self.changed(request.id);
        Ok((request, false))
    }

    /// `requester` follows `existing` as one of its askers, unless it's
    /// theirs.
    async fn join(&self, existing: &MediaRequest, requester: &User) -> Result<(), RequestError> {
        if existing.requested_by != Some(requester.id)
            && self
                .storage
                .add_request_watcher(existing.id, requester.id)
                .await?
        {
            self.event(existing, Some(requester.id), "joined", None, None)
                .await;
        }
        Ok(())
    }

    /// Approve a request, after an administrator's `changes`, and hand it
    /// to acquisition. A pending request mirrored from a service is
    /// approved there too. A rejected or cancelled one is reopened; one
    /// that would then duplicate an open request joins that request
    /// instead, which is what's returned. A pending one asked in NoFlex
    /// for a title another open request is already fetching at the same
    /// quality is folded into that one, widened to what it asks for too,
    /// and that's what's returned.
    ///
    /// # Errors
    /// [`RequestError::NotFound`]; [`RequestError::InvalidInput`] for a
    /// request already approved, or a change the service refuses.
    pub async fn approve(
        &self,
        admin: &User,
        id: MediaRequestId,
        changes: Option<RequestChanges>,
        note: Option<String>,
    ) -> Result<MediaRequest, RequestError> {
        let _held = self.locks.hold(id).await;
        let mut r = self.get(id).await?;
        if !matches!(
            r.status,
            RequestStatus::Pending | RequestStatus::Rejected | RequestStatus::Cancelled
        ) {
            return Err(RequestError::InvalidInput(
                "Only a pending, rejected or cancelled request can be approved".into(),
            ));
        }
        if let Some(changes) = changes
            && let edit::Edited::Merged(into) = self
                .edit_locked(admin, &mut r, changes, None, edit::Merging::IntoDuplicate)
                .await?
        {
            return Ok(*into);
        }
        let from = r.status;
        if from == RequestStatus::Pending
            && r.origin != RequestOrigin::Upstream
            && let Some(into) = self.fold_into_open(admin, &mut r, note.as_deref()).await?
        {
            return Ok(into);
        }
        if from != RequestStatus::Pending {
            // Reopening: it mustn't become a second open request for the
            // same title and quality.
            if let Some(into) = self
                .merge_if_duplicate(admin, &mut r, None, note.as_deref())
                .await?
            {
                return Ok(into);
            }
        }
        let upstream_decides = r.origin == RequestOrigin::Upstream
            && from == RequestStatus::Pending
            && self.serves(&r).await;
        if upstream_decides {
            let (plugin, connection, upstream) = upstream_of(&r)?;
            self.call(
                &plugin,
                &connection,
                AcquisitionOp::Decide {
                    upstream_ref: upstream,
                    approve: true,
                },
            )
            .await
            .map_err(|e| RequestError::InvalidInput(format!("The service refused: {e}")))?;
            r.status = RequestStatus::Submitted;
        } else {
            if r.origin == RequestOrigin::Upstream && from == RequestStatus::Pending {
                // The service it was asked in is gone: NoFlex takes it over
                // and hands it to whichever service the routes pick.
                r.origin = RequestOrigin::Noflex;
                r.plugin_id = None;
                r.connection_id = None;
                r.options = RequestOptions::default();
                edit::clear_upstream(&mut r);
            }
            if from != RequestStatus::Pending {
                // What it was handed over as is withdrawn or gone: it's
                // handed over afresh, as NoFlex's own.
                r.origin = RequestOrigin::Noflex;
                edit::clear_upstream(&mut r);
            }
            r.status = RequestStatus::Approved;
        }
        r.attempts = 0;
        r.message = None;
        r.decided_by = Some(admin.id);
        r.decided_at = Some(now());
        r.decision_note = note.filter(|n| !n.trim().is_empty());
        r.next_sync_at = Some(now());
        r.updated_at = now();
        self.storage.upsert_media_request(&r).await?;
        self.event(&r, Some(admin.id), "approved", Some(from), Some(r.status))
            .await;
        self.notify_requesters(&r, NotificationKind::RequestApproved, None)
            .await;
        self.wake.notify_one();
        self.changed(r.id);
        Ok(r)
    }

    /// Reject a pending request, saying why.
    ///
    /// # Errors
    /// [`RequestError::NotFound`]; [`RequestError::InvalidInput`] unless it's pending.
    pub async fn reject(
        &self,
        admin: &User,
        id: MediaRequestId,
        note: Option<String>,
    ) -> Result<MediaRequest, RequestError> {
        let _held = self.locks.hold(id).await;
        let mut r = self.get(id).await?;
        if r.status != RequestStatus::Pending {
            return Err(RequestError::InvalidInput(
                "Only a pending request can be rejected".into(),
            ));
        }
        // A service that's gone can't be told; the decision is NoFlex's.
        if r.origin == RequestOrigin::Upstream && self.serves(&r).await {
            let (plugin, connection, upstream) = upstream_of(&r)?;
            self.call(
                &plugin,
                &connection,
                AcquisitionOp::Decide {
                    upstream_ref: upstream,
                    approve: false,
                },
            )
            .await
            .map_err(|e| RequestError::InvalidInput(format!("The service refused: {e}")))?;
        }
        let from = r.status;
        r.status = RequestStatus::Rejected;
        r.decided_by = Some(admin.id);
        r.decided_at = Some(now());
        r.decision_note = note.filter(|n| !n.trim().is_empty());
        r.next_sync_at = None;
        r.updated_at = now();
        self.storage.upsert_media_request(&r).await?;
        self.event(&r, Some(admin.id), "rejected", Some(from), Some(r.status))
            .await;
        self.notify_requesters(
            &r,
            NotificationKind::RequestRejected,
            r.decision_note.clone(),
        )
        .await;
        self.changed(r.id);
        Ok(r)
    }

    /// Withdraw a request. Its requester or an administrator may; when
    /// others also asked for it, the requester steps out and the next of
    /// them takes it over instead. Upstream, the service stops acquiring
    /// it, and never deletes what it already has.
    ///
    /// # Errors
    /// [`RequestError::NotFound`] for a request the user can't see;
    /// [`RequestError::InvalidInput`] once it's over.
    pub async fn cancel(
        &self,
        user: &User,
        id: MediaRequestId,
    ) -> Result<MediaRequest, RequestError> {
        let _held = self.locks.hold(id).await;
        let mut r = self.get(id).await?;
        let watchers = self.storage.request_watchers(id).await?;
        let own = r.requested_by == Some(user.id);
        if !own && !user.is_admin {
            return Err(RequestError::NotFound);
        }
        if r.status.is_final() {
            return Err(RequestError::InvalidInput(
                "The request is already over".into(),
            ));
        }
        if own
            && !user.is_admin
            && let Some(next) = watchers.first()
        {
            r.requested_by = Some(*next);
            r.updated_at = now();
            self.storage.upsert_media_request(&r).await?;
            self.event(&r, Some(user.id), "left", None, None).await;
            self.changed(r.id);
            return Ok(r);
        }
        let from = r.status;
        if let (Some(plugin), Some(connection), Some(_)) = (
            r.plugin_id.clone(),
            r.connection_id.clone(),
            r.upstream_ref.clone(),
        ) && self.serves(&r).await
            && let Err(error) = self
                .call(
                    &plugin,
                    &connection,
                    AcquisitionOp::Cancel(status_query(&r)),
                )
                .await
        {
            r.message = Some(format!("The service didn’t stop: {error}"));
        }
        r.status = RequestStatus::Cancelled;
        r.next_sync_at = None;
        r.updated_at = now();
        self.storage.upsert_media_request(&r).await?;
        self.event(&r, Some(user.id), "cancelled", Some(from), Some(r.status))
            .await;
        self.changed(r.id);
        Ok(r)
    }

    /// Try a failed request again: search again where the service has it,
    /// otherwise submit it afresh (idempotently).
    ///
    /// # Errors
    /// [`RequestError::NotFound`]; [`RequestError::InvalidInput`] unless it failed.
    pub async fn retry(
        &self,
        admin: &User,
        id: MediaRequestId,
    ) -> Result<MediaRequest, RequestError> {
        let _held = self.locks.hold(id).await;
        let mut r = self.get(id).await?;
        if r.status != RequestStatus::Failed {
            return Err(RequestError::InvalidInput(
                "Only a failed request can be retried".into(),
            ));
        }
        let from = r.status;
        r.attempts = 0;
        r.message = None;
        if r.plugin_id.is_some() && !self.serves(&r).await {
            // Its service is gone: the routes pick another, afresh.
            r.origin = RequestOrigin::Noflex;
            r.plugin_id = None;
            r.connection_id = None;
            r.options = RequestOptions {
                values: Vec::new(),
                ..r.options.clone()
            };
            edit::clear_upstream(&mut r);
        }
        if let (Some(plugin), Some(connection), Some(_)) = (
            r.plugin_id.clone(),
            r.connection_id.clone(),
            r.upstream_ref.clone(),
        ) {
            match self
                .call(&plugin, &connection, AcquisitionOp::Retry(status_query(&r)))
                .await
            {
                Ok(AcquisitionAnswer::Status(status)) => self.apply_status(&mut r, &status),
                Ok(_) => r.status = RequestStatus::Searching,
                Err(_) => {
                    r.status = RequestStatus::Approved;
                    r.upstream_ref = None;
                }
            }
        } else {
            r.status = RequestStatus::Approved;
        }
        r.next_sync_at = Some(now());
        r.updated_at = now();
        self.storage.upsert_media_request(&r).await?;
        self.event(&r, Some(admin.id), "retried", Some(from), Some(r.status))
            .await;
        self.wake.notify_one();
        self.changed(r.id);
        Ok(r)
    }

    async fn get(&self, id: MediaRequestId) -> Result<MediaRequest, RequestError> {
        self.storage
            .get_media_request(id)
            .await?
            .ok_or(RequestError::NotFound)
    }

    // ---- Reconciling ----------------------------------------------------

    /// Submit what's approved and sync what's in flight, as far as is due.
    /// Returns how many requests it looked at.
    pub async fn reconcile_due(&self) -> usize {
        let due = match self.storage.media_requests_due(now(), 100).await {
            Ok(due) => due,
            Err(error) => {
                tracing::warn!(%error, "requests: listing due requests failed");
                return 0;
            }
        };
        let count = due.len();
        // In-flight requests on one connection are asked about in one call.
        let mut by_connection: HashMap<(String, String), Vec<MediaRequestId>> = HashMap::new();
        for r in due {
            match r.status {
                RequestStatus::Approved => self.submit(r.id).await,
                s if s.is_in_flight() || s == RequestStatus::Failed => {
                    match (&r.plugin_id, &r.connection_id, &r.upstream_ref) {
                        (Some(p), Some(c), Some(_)) => by_connection
                            .entry((p.clone(), c.clone()))
                            .or_default()
                            .push(r.id),
                        _ => self.sync_library(r.id).await,
                    }
                }
                _ => self.sync_library(r.id).await,
            }
        }
        for ((plugin, connection), ids) in by_connection {
            self.sync_upstream(&plugin, &connection, &ids).await;
        }
        count
    }

    /// Recheck what the library plays for every open request, after a scan.
    pub async fn reconcile_library(&self) {
        let mut cursor = None;
        loop {
            let page = match self
                .storage
                .list_media_requests(&RequestFilter {
                    statuses: RequestStatus::ALL
                        .into_iter()
                        .filter(|s| !s.is_final() && *s != RequestStatus::Pending)
                        .collect(),
                    limit: 100,
                    cursor: cursor.take(),
                    ..Default::default()
                })
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "requests: listing open requests failed");
                    return;
                }
            };
            for r in &page.items {
                self.sync_library(r.id).await;
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
    }

    async fn submit(&self, id: MediaRequestId) {
        let _held = self.locks.hold(id).await;
        let Ok(mut r) = self.get(id).await else {
            return;
        };
        if r.status != RequestStatus::Approved {
            return;
        }
        // It may have arrived on its own while waiting.
        self.refresh_aired(&mut r).await;
        let (availability, work) = self.library_availability(&r).await;
        if availability == Availability::Full {
            self.finish_available(&mut r, work).await;
            return;
        }
        let from = r.status;
        let Some((plugin, connection, options)) = self.route_for(&r).await else {
            r.message = Some("No acquisition service is set up for this request".into());
            self.back_off(&mut r).await;
            return;
        };
        let submission = self.submission(&r, &options).await;
        r.plugin_id = Some(plugin.clone());
        r.connection_id = Some(connection.clone());
        r.options = options;
        match self
            .call(
                &plugin,
                &connection,
                AcquisitionOp::Submit(Box::new(submission)),
            )
            .await
        {
            Ok(AcquisitionAnswer::Status(status)) => {
                r.attempts = 0;
                r.message = None;
                self.apply_status(&mut r, &status);
                if r.status == RequestStatus::Approved {
                    r.status = RequestStatus::Submitted;
                }
                r.last_synced_at = Some(now());
                r.next_sync_at = Some(now() + sync_interval(r.status));
                r.updated_at = now();
                if self.storage.upsert_media_request(&r).await.is_ok() {
                    self.event(&r, None, "submitted", Some(from), Some(r.status))
                        .await;
                    self.changed(r.id);
                }
            }
            Ok(_) => {
                r.message = Some("The service answered something unexpected".into());
                self.back_off(&mut r).await;
            }
            Err(error) => {
                r.message = Some(error.to_string());
                if matches!(error, ProviderError::Failed(_) | ProviderError::NotFound) {
                    self.fail(&mut r, from).await;
                } else {
                    self.back_off(&mut r).await;
                }
            }
        }
    }

    /// `r` as a service takes it, acquired with `options`.
    async fn submission(
        &self,
        r: &MediaRequest,
        options: &RequestOptions,
    ) -> acq::AcquisitionSubmission {
        let requester = match r.requested_by {
            Some(user) => self.storage.get_user(user).await.ok().flatten(),
            None => None,
        };
        acq::AcquisitionSubmission {
            request_id: r.id.to_string(),
            target: target_of(r),
            seasons: r.seasons.clone(),
            episodes: r
                .episodes
                .iter()
                .map(|e| acq::EpisodeRef {
                    season: e.season,
                    episode: e.episode,
                })
                .collect(),
            options: acquisition_options(r, options),
            requested_by: requester.map(|u| acq::Requester {
                user_id: u.id.to_string(),
                name: u.display_name.clone().unwrap_or_else(|| u.username.clone()),
                username: u.username,
                email: None,
            }),
        }
    }

    async fn sync_upstream(&self, plugin: &str, connection: &str, ids: &[MediaRequestId]) {
        let mut requests = Vec::new();
        for id in ids {
            if let Ok(r) = self.get(*id).await {
                requests.push(r);
            }
        }
        let queries: Vec<acq::StatusQuery> = requests.iter().map(status_query).collect();
        let answer = self
            .call(plugin, connection, AcquisitionOp::Status(queries))
            .await;
        for (i, r) in requests.into_iter().enumerate() {
            let _held = self.locks.hold(r.id).await;
            let Ok(mut r) = self.get(r.id).await else {
                continue;
            };
            let from = r.status;
            match &answer {
                Ok(AcquisitionAnswer::Statuses(statuses)) if i < statuses.len() => {
                    r.attempts = 0;
                    self.apply_status(&mut r, &statuses[i]);
                    r.last_synced_at = Some(now());
                }
                Ok(_) => {}
                Err(error) => {
                    // A service that's down keeps what the request said.
                    r.message = Some(format!("Couldn’t reach the service: {error}"));
                    r.attempts = r.attempts.saturating_add(1);
                }
            }
            self.refresh_aired(&mut r).await;
            let (availability, work) = self.library_availability(&r).await;
            if availability == Availability::Full {
                self.finish_available(&mut r, work).await;
                continue;
            }
            r.status = with_library(r.status, availability);
            r.work_id = work.or(r.work_id);
            r.next_sync_at = Some(now() + sync_interval(r.status).max(backoff(r.attempts)));
            r.updated_at = now();
            if self.storage.upsert_media_request(&r).await.is_ok() && r.status != from {
                self.event(&r, None, "status", Some(from), Some(r.status))
                    .await;
                match r.status {
                    RequestStatus::PartiallyAvailable => {
                        self.notify_requesters(
                            &r,
                            NotificationKind::RequestPartiallyAvailable,
                            None,
                        )
                        .await;
                    }
                    RequestStatus::Failed => {
                        self.notify_requesters(
                            &r,
                            NotificationKind::RequestFailed,
                            r.message.clone(),
                        )
                        .await;
                    }
                    _ => {}
                }
                self.changed(r.id);
            }
        }
    }

    async fn sync_library(&self, id: MediaRequestId) {
        let _held = self.locks.hold(id).await;
        let Ok(mut r) = self.get(id).await else {
            return;
        };
        if r.status.is_final() {
            return;
        }
        let aired = self.refresh_aired(&mut r).await;
        let (availability, work) = self.library_availability(&r).await;
        if availability == Availability::Full {
            self.finish_available(&mut r, work).await;
            return;
        }
        let from = r.status;
        r.status = with_library(r.status, availability);
        r.work_id = work.or(r.work_id);
        r.next_sync_at = (!matches!(r.status, RequestStatus::Pending | RequestStatus::Failed))
            .then(|| now() + sync_interval(r.status));
        if r.status != from || r.next_sync_at.is_some() || aired {
            r.updated_at = now();
            if self.storage.upsert_media_request(&r).await.is_ok() && r.status != from {
                self.event(&r, None, "status", Some(from), Some(r.status))
                    .await;
                self.changed(r.id);
            }
        }
    }

    fn apply_status(&self, r: &mut MediaRequest, s: &acq::AcquisitionStatus) {
        r.upstream_ref = Some(s.upstream_ref.clone())
            .filter(|u| !u.is_empty())
            .or(r.upstream_ref.take());
        if s.upstream_url
            .as_deref()
            .is_some_and(|u| u.starts_with("http"))
        {
            r.upstream_url = s.upstream_url.clone();
        }
        r.upstream_state = Some(format!("{:?}", s.state).to_lowercase());
        r.status = status_for(s.state, r.status);
        r.monitored = !matches!(s.state, acq::AcquisitionState::Missing);
        r.progress = s.progress.filter(|p| (0.0..=1.0).contains(p));
        r.downloads = s
            .downloads
            .iter()
            .take(50)
            .map(|d| RequestDownload {
                title: d.title.clone(),
                progress: d.progress.clamp(0.0, 1.0),
                size_bytes: d.size_bytes,
                remaining_bytes: d.remaining_bytes,
                eta_seconds: d.eta_seconds,
                message: d.message.clone(),
                failed: d.failed,
                season: d.season,
                episode: d.episode,
            })
            .collect();
        r.message = s.message.clone().or_else(|| {
            matches!(s.state, acq::AcquisitionState::Missing)
                .then(|| "The service no longer has it".to_string())
        });
    }

    async fn finish_available(&self, r: &mut MediaRequest, work: Option<WorkId>) {
        let from = r.status;
        r.status = RequestStatus::Available;
        r.work_id = work.or(r.work_id);
        r.next_sync_at = None;
        r.progress = None;
        r.downloads.clear();
        r.updated_at = now();
        if self.storage.upsert_media_request(r).await.is_ok() {
            self.event(r, None, "available", Some(from), Some(r.status))
                .await;
            self.notify_requesters(r, NotificationKind::RequestAvailable, None)
                .await;
            self.changed(r.id);
        }
    }

    async fn back_off(&self, r: &mut MediaRequest) {
        r.attempts = r.attempts.saturating_add(1);
        if r.attempts >= MAX_ATTEMPTS {
            let from = r.status;
            self.fail(r, from).await;
            return;
        }
        r.next_sync_at = Some(now() + backoff(r.attempts));
        r.updated_at = now();
        if self.storage.upsert_media_request(r).await.is_ok() {
            self.changed(r.id);
        }
    }

    async fn fail(&self, r: &mut MediaRequest, from: RequestStatus) {
        r.status = RequestStatus::Failed;
        r.next_sync_at = r
            .upstream_ref
            .is_some()
            .then(|| now() + time::Duration::hours(6));
        r.updated_at = now();
        if self.storage.upsert_media_request(r).await.is_ok() {
            self.event(r, None, "failed", Some(from), Some(r.status))
                .await;
            self.notify_requesters(r, NotificationKind::RequestFailed, r.message.clone())
                .await;
            self.notify_admins(r, NotificationKind::RequestFailed).await;
            self.changed(r.id);
        }
    }

    /// Whether `r`'s service is still set up: its plugin loaded and its
    /// connection still configured, whether or not it answers right now.
    pub(super) async fn serves(&self, r: &MediaRequest) -> bool {
        match (&r.plugin_id, &r.connection_id) {
            (Some(plugin), Some(connection)) => self.has_connection(plugin, connection).await,
            _ => false,
        }
    }

    pub(super) async fn has_connection(&self, plugin: &str, connection: &str) -> bool {
        let registry = self.metadata.registry();
        let Some(loaded) = registry
            .get_plugin(&PluginId(plugin.to_string()))
            .filter(|p| p.exports(HookKind::Acquisition))
        else {
            return false;
        };
        registry
            .connections(&loaded.manifest)
            .await
            .is_ok_and(|list| list.iter().any(|c| c.id == connection))
    }

    /// Where `r` goes: where it went before while that service is still set
    /// up; else the first route that takes it and whose connection is set
    /// up and can serve it; else the first connection that serves its kind,
    /// quality and ids, anime connections first for anime. A route or
    /// target naming a plugin or connection that's gone is passed over.
    async fn route_for(&self, r: &MediaRequest) -> Option<(String, String, RequestOptions)> {
        let connections = self.connections(false).await;
        if let (Some(p), Some(c)) = (&r.plugin_id, &r.connection_id)
            && connections
                .iter()
                .any(|x| &x.plugin_id == p && &x.connection_id == c)
        {
            return Some((p.clone(), c.clone(), r.options.clone()));
        }
        // Options chosen for a connection that's gone named things there.
        let chosen = if r.plugin_id.is_some() {
            RequestOptions {
                values: Vec::new(),
                ..r.options.clone()
            }
        } else {
            r.options.clone()
        };
        let ids = identity(Some(self.vocabulary()), &r.external_ids);
        let uhd = r.quality == RequestQuality::Uhd;
        // A route is the administrator's word on quality; a guess picks a
        // connection set up for it. Either needs one that can find the title.
        let can_serve = |c: &AcquisitionConnection, guess: bool| match &c.info {
            Ok(info) => {
                info.kinds.contains(&to_wit_kind(r.kind))
                    && (!guess
                        || info.capabilities.contains(acq::Capabilities::QUALITY_4K)
                        || c.quality_4k == uhd)
                    && (info.namespaces.is_empty()
                        || ids.iter().any(|id| info.namespaces.contains(&id.namespace)))
            }
            // A route's service that's down keeps its requests waiting for
            // it; a guess never picks one.
            Err(_) => !guess,
        };
        let all_routes = self.routes().await.unwrap_or_default();
        let q = RouteQuery {
            kind: r.kind,
            quality: r.quality,
            anime: r.anime,
            language: r.language.as_deref(),
            library: r.library_id,
            user: r.requested_by,
        };
        for route in routes(&all_routes, &q) {
            let Some(c) = connections
                .iter()
                .find(|c| c.plugin_id == route.plugin_id && c.connection_id == route.connection_id)
            else {
                continue;
            };
            if can_serve(c, false) {
                return Some((
                    route.plugin_id.clone(),
                    route.connection_id.clone(),
                    route.options_with(Some(&chosen)),
                ));
            }
        }
        let mut candidates: Vec<&AcquisitionConnection> =
            connections.iter().filter(|c| can_serve(c, true)).collect();
        candidates.sort_by_key(|c| c.anime != r.anime);
        candidates
            .into_iter()
            .next()
            .map(|c| (c.plugin_id.clone(), c.connection_id.clone(), chosen))
    }

    /// How much of `r` the library plays, and the work that holds it. A
    /// 4K request counts only what plays in 4K.
    pub async fn library_availability(&self, r: &MediaRequest) -> (Availability, Option<WorkId>) {
        let Some(work) = self.library_work(r.kind, &r.external_ids).await else {
            return (Availability::None, None);
        };
        let uhd = r.quality == RequestQuality::Uhd;
        if r.kind == WorkKind::Movie {
            let full = !uhd || self.plays_in_uhd(work).await;
            return (
                if full {
                    Availability::Full
                } else {
                    Availability::None
                },
                Some(work),
            );
        }
        let local = self.episodes_held(work, uhd).await;
        let mut wanted = r.seasons.clone();
        for e in &r.episodes {
            if !wanted.contains(&e.season) {
                wanted.push(e.season);
            }
        }
        if !r.episodes.is_empty() && r.seasons.is_empty() {
            let have = r
                .episodes
                .iter()
                .filter(|e| local.get(&e.season).is_some_and(|s| s.contains(&e.episode)))
                .count();
            let availability = match have {
                0 => Availability::None,
                n if n == r.episodes.len() => Availability::Full,
                _ => Availability::Partial,
            };
            return (availability, Some(work));
        }
        (series_availability(&wanted, &local, &r.aired), Some(work))
    }

    /// The top-level library work of `kind` carrying any id `ids` identify
    /// the title by, in whatever namespace.
    pub async fn library_work(&self, kind: WorkKind, ids: &[ExternalId]) -> Option<WorkId> {
        for id in self.title_identity(ids) {
            let Ok(works) = self.storage.works_by_external_id(&id).await else {
                continue;
            };
            if let Some(work) = works
                .into_iter()
                .find(|w| w.kind == kind && w.parent_id.is_none())
            {
                return Some(work.id);
            }
        }
        None
    }

    /// `ids`, with every id the library's top-level works of `kind` carry
    /// when they carry any of them: what to find the title by elsewhere
    /// when a client knows it by fewer ids than the library does.
    pub async fn with_library_ids(&self, kind: WorkKind, ids: &[ExternalId]) -> Vec<ExternalId> {
        let mut all = ExternalId::normalize_all(ids.iter().cloned());
        for id in identity(Some(self.vocabulary()), ids) {
            let Ok(works) = self.storage.works_by_external_id(&id).await else {
                continue;
            };
            for work in works
                .into_iter()
                .filter(|w| w.kind == kind && w.parent_id.is_none())
            {
                for id in ExternalId::normalize_all(work.external_ids) {
                    if !all.contains(&id) {
                        all.push(id);
                    }
                }
            }
        }
        all
    }

    /// The aired counts an open request for the series known by `ids` last
    /// stored, by season: what [`lifecycle::season_targets`] falls back on where the
    /// provider doesn't count.
    pub async fn stored_aired(&self, ids: &[ExternalId]) -> BTreeMap<u32, u32> {
        let ids = identity(Some(self.vocabulary()), ids);
        if ids.is_empty() {
            return BTreeMap::new();
        }
        self.storage
            .open_media_requests(WorkKind::Series, &ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|r| r.aired)
            .find(|aired| !aired.is_empty())
            .unwrap_or_default()
    }

    /// Season number → episode numbers the library holds of `series`.
    pub async fn local_episodes(&self, series: WorkId) -> BTreeMap<u32, BTreeSet<u32>> {
        self.episodes_held(series, false).await
    }

    /// Whether any version of `work` is 4K: 3,200 pixels wide or more, so
    /// a scope crop (3840×1600) counts.
    async fn plays_in_uhd(&self, work: WorkId) -> bool {
        let Ok(editions) = self.storage.editions_for_work(work).await else {
            return false;
        };
        for edition in editions {
            let Ok(files) = self.storage.media_files_for_edition(edition.id).await else {
                continue;
            };
            if files.iter().any(|f| {
                f.probe
                    .pointer("/video/width")
                    .and_then(serde_json::Value::as_u64)
                    .is_some_and(|w| w >= 3200)
            }) {
                return true;
            }
        }
        false
    }

    /// [`Self::local_episodes`], counting only episodes that play in 4K
    /// when `uhd`. The scanner files episodes under their season, not the
    /// series, so each season is read in turn; one filed straight under the
    /// series counts too.
    async fn episodes_held(&self, series: WorkId, uhd: bool) -> BTreeMap<u32, BTreeSet<u32>> {
        let mut episodes = Vec::new();
        for child in self
            .children(series, vec![WorkKind::Season, WorkKind::Episode])
            .await
        {
            if child.kind == WorkKind::Season {
                for e in self.children(child.id, vec![WorkKind::Episode]).await {
                    episodes.push((e, child.index_number));
                }
            } else {
                episodes.push((child, None));
            }
        }
        let mut local: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for (e, season_number) in episodes {
            let (Some(season), Some(first)) = (e.parent_index.or(season_number), e.index_number)
            else {
                continue;
            };
            if uhd && !self.plays_in_uhd(e.id).await {
                continue;
            }
            let last = e.index_end.unwrap_or(first).max(first);
            let set = local.entry(u32::try_from(season).unwrap_or(0)).or_default();
            for n in first..=last {
                if let Ok(n) = u32::try_from(n) {
                    set.insert(n);
                }
            }
        }
        local
    }

    /// `parent`'s direct children of `kinds`; what a storage error hides
    /// counts as missing.
    async fn children(&self, parent: WorkId, kinds: Vec<WorkKind>) -> Vec<Work> {
        let mut out = Vec::new();
        let mut cursor = None;
        loop {
            let Ok(page) = self
                .storage
                .list_works(&ListWorksQuery {
                    parent: Some(parent),
                    kinds: kinds.clone(),
                    limit: 500,
                    cursor: cursor.take(),
                    ..Default::default()
                })
                .await
            else {
                break;
            };
            out.extend(page.items);
            if !page.has_next {
                break;
            }
            cursor = page.end_cursor;
        }
        out
    }

    /// Bring `r`'s aired episode counts up to date through whichever
    /// discovery provider knows one of its ids, once they're older than
    /// [`AIRED_TTL`]: the seasons it asks for, or every season but specials.
    /// What it had stays when no provider can say. Returns whether `r`
    /// changed, which the caller stores.
    pub(super) async fn refresh_aired(&self, r: &mut MediaRequest) -> bool {
        if r.kind != WorkKind::Series || (r.seasons.is_empty() && !r.episodes.is_empty()) {
            return false;
        }
        if r.aired_checked_at.is_some_and(|at| now() - at < AIRED_TTL) {
            return false;
        }
        let ids = identity(Some(self.vocabulary()), &r.external_ids);
        let Ok((series, details)) = self
            .catalog
            .details_by_any(WorkKind::Series, &ids, None)
            .await
        else {
            return false;
        };
        let mut wanted = r.seasons.clone();
        for e in &r.episodes {
            if !wanted.contains(&e.season) {
                wanted.push(e.season);
            }
        }
        if wanted.is_empty() {
            wanted = details
                .seasons
                .iter()
                .map(|s| s.number)
                .filter(|n| *n != 0)
                .collect();
        }
        let mut aired = BTreeMap::new();
        for number in wanted {
            let known = r.aired.get(&number).copied();
            let target = match self.catalog.season(&series, number, None).await {
                Ok(season) => season_target(season.aired, known, season.episode_count),
                Err(_) => known,
            };
            if let Some(target) = target {
                aired.insert(number, target);
            }
        }
        r.aired_checked_at = Some(now());
        r.aired = aired;
        true
    }

    /// The title to keep for a request named `given`: itself, else what a
    /// discovery provider calls it, else its first id as clients label it.
    /// Never empty. Returns the title, and the poster discovery offered with
    /// it when it was asked.
    async fn title_for(
        &self,
        kind: WorkKind,
        ids: &[ExternalId],
        given: &str,
    ) -> (String, Option<ImageRef>) {
        let given = given.trim();
        if !given.is_empty() {
            return (given.chars().take(300).collect(), None);
        }
        if let Ok((_, details)) = self.catalog.details_by_any(kind, ids, None).await
            && !details.item.title.trim().is_empty()
        {
            return (details.item.title, details.item.poster);
        }
        let named = ids.first().map(|id| {
            let shown = noflex_core::ExternalIdView::new(
                id,
                noflex_core::IdSubject::Work(kind),
                Some(self.vocabulary()),
            );
            format!("{} {}", shown.label, shown.value)
        });
        (named.unwrap_or_else(|| "Untitled".to_string()), None)
    }

    // ---- Mirroring a service's own requests ----------------------------

    /// Bring requests made in services with requests of their own (Seerr)
    /// into NoFlex's queue, and follow what happens to them there.
    pub async fn mirror(&self) {
        let Ok(settings) = self.settings().await else {
            return;
        };
        if !settings.mirror_upstream {
            return;
        }
        for c in self.connections(false).await {
            let Ok(info) = &c.info else {
                continue;
            };
            if !info.capabilities.contains(acq::Capabilities::MIRROR) {
                continue;
            }
            let key = (c.plugin_id.clone(), c.connection_id.clone());
            let since = lock(&self.mirrored_at).get(&key).copied();
            let started = now();
            let since_text = since.and_then(|s| {
                s.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            });
            let requests = match self
                .call(
                    &c.plugin_id,
                    &c.connection_id,
                    AcquisitionOp::ListRequests { since: since_text },
                )
                .await
            {
                Ok(AcquisitionAnswer::Requests(requests)) => requests,
                Ok(_) => continue,
                Err(error) => {
                    tracing::debug!(plugin = %c.plugin_id, %error, "requests: mirroring failed");
                    continue;
                }
            };
            for external in requests {
                self.mirror_one(&c, external).await;
            }
            lock(&self.mirrored_at).insert(key, started);
        }
    }

    async fn mirror_one(&self, c: &AcquisitionConnection, e: acq::ExternalRequest) {
        use acq::UpstreamRequestState as U;
        let existing = self
            .storage
            .media_request_by_upstream(&c.plugin_id, &c.connection_id, &e.upstream_ref)
            .await
            .ok()
            .flatten();
        let status = match e.state {
            U::Pending => RequestStatus::Pending,
            U::Approved | U::Completed => RequestStatus::Submitted,
            U::Declined => RequestStatus::Rejected,
            U::Failed => RequestStatus::Failed,
        };
        if let Some(mut r) = existing {
            // Ours, submitted there: what Seerr's own state says is synced
            // through `status`. Only a mirrored request follows its state.
            if r.origin != RequestOrigin::Upstream || r.status == status || r.status.is_final() {
                return;
            }
            let _held = self.locks.hold(r.id).await;
            let from = r.status;
            if from == RequestStatus::Pending || status == RequestStatus::Rejected {
                r.status = status;
                r.next_sync_at = (!status.is_final() && status != RequestStatus::Pending).then(now);
                r.updated_at = now();
                if self.storage.upsert_media_request(&r).await.is_ok() {
                    self.event(&r, None, "status", Some(from), Some(status))
                        .await;
                    self.changed(r.id);
                }
            }
            return;
        }
        let kind = match e.target.kind {
            crate::plugin_types::WorkKind::Movie => WorkKind::Movie,
            crate::plugin_types::WorkKind::Series => WorkKind::Series,
            _ => return,
        };
        let ids = crate::registry::from_wit_ids(e.target.external_ids.clone());
        if identity(Some(self.vocabulary()), &ids).is_empty() {
            return;
        }
        // Completed or failed long before NoFlex looked isn't news.
        if matches!(e.state, U::Completed | U::Declined) {
            return;
        }
        let requester = match &e.requested_by {
            Some(who) => self
                .storage
                .get_user_by_username(&who.username)
                .await
                .ok()
                .flatten(),
            None => None,
        };
        let created = OffsetDateTime::parse(
            &e.requested_at,
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap_or_else(|_| now());
        // A service's list may name no titles; any discovery provider that
        // knows one of its ids does.
        let (title, offered) = self
            .title_for(
                kind,
                &identity(Some(self.vocabulary()), &ids),
                &e.target.title,
            )
            .await;
        let poster = match &offered {
            Some(image) => self.keep_poster(image).await,
            None => None,
        };
        let mut r = MediaRequest {
            id: MediaRequestId::new(),
            title,
            poster,
            year: e.target.year,
            external_ids: ids,
            quality: if e.quality_4k {
                RequestQuality::Uhd
            } else {
                RequestQuality::Standard
            },
            seasons: e.seasons.clone(),
            status,
            origin: RequestOrigin::Upstream,
            requested_by: requester.as_ref().map(|u| u.id),
            requested_by_name: e.requested_by.as_ref().map(|w| w.name.clone()),
            created_at: created,
            updated_at: now(),
            plugin_id: Some(c.plugin_id.clone()),
            connection_id: Some(c.connection_id.clone()),
            upstream_ref: Some(e.upstream_ref.clone()),
            next_sync_at: (status != RequestStatus::Pending && !status.is_final()).then(now),
            ..blank(kind)
        };
        self.refresh_aired(&mut r).await;
        if self.storage.upsert_media_request(&r).await.is_ok() {
            self.event(&r, None, "mirrored", None, Some(r.status)).await;
            if r.status == RequestStatus::Pending {
                self.notify_admins(&r, NotificationKind::RequestPending)
                    .await;
            }
            self.changed(r.id);
        }
    }

    // ---- Audit and notifications ----------------------------------------

    async fn event(
        &self,
        r: &MediaRequest,
        actor: Option<UserId>,
        action: &str,
        from: Option<RequestStatus>,
        to: Option<RequestStatus>,
    ) {
        self.record(r, actor, action, from, to, r.message.clone(), Vec::new())
            .await;
    }

    /// Append to `r`'s audit trail and announce the transition to plugins.
    // One parameter per column of the audit row.
    #[allow(clippy::too_many_arguments)]
    async fn record(
        &self,
        r: &MediaRequest,
        actor: Option<UserId>,
        action: &str,
        from: Option<RequestStatus>,
        to: Option<RequestStatus>,
        detail: Option<String>,
        changes: Vec<RequestFieldChange>,
    ) {
        let event = RequestEvent {
            request_id: r.id,
            at: now(),
            actor,
            action: action.to_string(),
            from_status: from,
            to_status: to,
            detail: detail.clone(),
            changes,
        };
        if let Err(error) = self.storage.append_request_event(&event).await {
            tracing::warn!(request = %r.id, %error, "requests: recording an event failed");
        }
        self.announce(r, actor, action, detail);
    }

    /// Put a transition on the domain bus as `request-changed`. Only
    /// actions a plugin can tell apart are announced: a requester stepping
    /// out (`left`) changes nothing it sees.
    fn announce(
        &self,
        r: &MediaRequest,
        actor: Option<UserId>,
        action: &str,
        detail: Option<String>,
    ) {
        let Some(bus) = &self.events else {
            return;
        };
        let action = match (action, r.status) {
            ("left", _) => return,
            ("created" | "mirrored", _) => RequestAction::Created,
            ("joined", _) => RequestAction::Joined,
            ("approved", _) => RequestAction::Approved,
            ("rejected", _) => RequestAction::Rejected,
            ("edited" | "merged", _) => RequestAction::Edited,
            ("cancelled", _) => RequestAction::Cancelled,
            ("retried", _) => RequestAction::Retried,
            ("available", _) | (_, RequestStatus::Available) => RequestAction::Available,
            ("failed", _) | (_, RequestStatus::Failed) => RequestAction::Failed,
            (_, RequestStatus::PartiallyAvailable) => RequestAction::PartlyAvailable,
            ("submitted" | "status", _) => RequestAction::StatusChanged,
            _ => return,
        };
        let note = matches!(
            action,
            RequestAction::Approved | RequestAction::Rejected | RequestAction::Edited
        )
        .then(|| r.decision_note.clone())
        .flatten();
        bus.emit(DomainEvent::RequestChanged(Box::new(
            noflex_core::events::RequestChange {
                request: r.id,
                action,
                kind: r.kind,
                title: r.title.clone(),
                year: r.year,
                external_ids: r.external_ids.clone(),
                quality_4k: r.quality == RequestQuality::Uhd,
                seasons: r.seasons.clone(),
                status: r.status.as_str(),
                actor,
                requester: r.requested_by,
                work: r.work_id,
                note,
                detail: match action {
                    RequestAction::Edited | RequestAction::Failed => detail,
                    _ => None,
                },
            },
        )));
    }

    async fn notify_requesters(
        &self,
        r: &MediaRequest,
        kind: NotificationKind,
        body: Option<String>,
    ) {
        let mut users: Vec<UserId> = r.requested_by.into_iter().collect();
        if let Ok(watchers) = self.storage.request_watchers(r.id).await {
            users.extend(watchers);
        }
        for user in users {
            self.notify(user, r, kind, body.clone()).await;
        }
    }

    async fn notify_admins(&self, r: &MediaRequest, kind: NotificationKind) {
        let Ok(users) = self.storage.list_users().await else {
            return;
        };
        for admin in users.into_iter().filter(|u| u.is_admin) {
            if Some(admin.id) != r.requested_by {
                self.notify(admin.id, r, kind, r.message.clone()).await;
            }
        }
    }

    async fn notify(
        &self,
        user: UserId,
        r: &MediaRequest,
        kind: NotificationKind,
        body: Option<String>,
    ) {
        let what = match r.year {
            Some(year) => format!("{} ({year})", r.title),
            None => r.title.clone(),
        };
        let title = match kind {
            NotificationKind::RequestApproved => format!("{what} was approved"),
            NotificationKind::RequestRejected => format!("{what} wasn’t approved"),
            NotificationKind::RequestAvailable => format!("{what} is ready to watch"),
            NotificationKind::RequestPartiallyAvailable => {
                format!("Some of {what} is ready to watch")
            }
            NotificationKind::RequestFailed => format!("{what} couldn’t be found"),
            NotificationKind::RequestPending => format!("{what} was requested"),
            NotificationKind::RequestChanged => format!("Your request for {what} was changed"),
            NotificationKind::WatchlistNotRequested => format!("{what} wasn’t requested"),
            // Reports ring the bell through `ReportService`, never here.
            NotificationKind::ReportCreated
            | NotificationKind::ReportCommented
            | NotificationKind::ReportResolved
            | NotificationKind::ReportReopened => what,
        };
        let notification = Notification {
            id: NotificationId::new(),
            user_id: user,
            kind,
            title,
            body,
            request_id: Some(r.id),
            report_id: None,
            work_id: r.work_id,
            created_at: now(),
            read_at: None,
        };
        match self.storage.insert_notification(&notification).await {
            Ok(()) => {
                let _ = self.changes.send(RequestChange::Notification(user));
            }
            Err(error) => {
                tracing::warn!(%user, request = %r.id, %error, "requests: notifying failed");
            }
        }
    }

    /// Ring `user`'s bell: a notification was added for them.
    pub(crate) fn notified(&self, user: UserId) {
        let _ = self.changes.send(RequestChange::Notification(user));
    }

    fn changed(&self, id: MediaRequestId) {
        let _ = self.changes.send(RequestChange::Request(id));
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// How long a request waits after `attempts` failures in a row.
fn backoff(attempts: u32) -> time::Duration {
    if attempts == 0 {
        return time::Duration::ZERO;
    }
    (time::Duration::minutes(5) * (1i32 << attempts.min(7))).min(time::Duration::hours(6))
}

fn upstream_of(r: &MediaRequest) -> Result<(String, String, String), RequestError> {
    match (&r.plugin_id, &r.connection_id, &r.upstream_ref) {
        (Some(p), Some(c), Some(u)) => Ok((p.clone(), c.clone(), u.clone())),
        _ => Err(RequestError::InvalidInput(
            "The request has no service".into(),
        )),
    }
}

fn status_query(r: &MediaRequest) -> acq::StatusQuery {
    acq::StatusQuery {
        upstream_ref: r.upstream_ref.clone().unwrap_or_default(),
        seasons: r.seasons.clone(),
        episodes: r
            .episodes
            .iter()
            .map(|e| acq::EpisodeRef {
                season: e.season,
                episode: e.episode,
            })
            .collect(),
        quality_4k: r.quality == RequestQuality::Uhd,
    }
}

/// How `r` is acquired, with `options` (the route's and anyone's choices).
fn acquisition_options(r: &MediaRequest, options: &RequestOptions) -> acq::AcquisitionOptions {
    acq::AcquisitionOptions {
        quality_4k: r.quality == RequestQuality::Uhd,
        monitor_future: Some(r.monitor_future),
        search_now: options.search_now,
        anime: r.anime,
        values: options
            .values
            .iter()
            .map(|v| acq::OptionValue {
                key: v.key.clone(),
                values: v.values.clone(),
            })
            .collect(),
    }
}

fn target_of(r: &MediaRequest) -> acq::AcquisitionTarget {
    acq::AcquisitionTarget {
        kind: to_wit_kind(r.kind),
        external_ids: to_wit_ids(&r.external_ids),
        title: r.title.clone(),
        year: r.year,
    }
}

/// A request with nothing but its kind, for filling in.
pub(crate) fn blank(kind: WorkKind) -> MediaRequest {
    let at = now();
    MediaRequest {
        id: MediaRequestId::new(),
        kind,
        title: String::new(),
        year: None,
        external_ids: Vec::new(),
        quality: RequestQuality::Standard,
        seasons: Vec::new(),
        episodes: Vec::new(),
        monitor_future: false,
        status: RequestStatus::Pending,
        origin: RequestOrigin::Noflex,
        requested_by: None,
        requested_by_name: None,
        made_by: None,
        created_at: at,
        updated_at: at,
        decided_by: None,
        decided_at: None,
        decision_note: None,
        comment: None,
        poster: None,
        aired: BTreeMap::new(),
        aired_checked_at: None,
        anime: false,
        language: None,
        library_id: None,
        plugin_id: None,
        connection_id: None,
        options: RequestOptions::default(),
        upstream_ref: None,
        upstream_url: None,
        upstream_state: None,
        monitored: false,
        progress: None,
        downloads: Vec::new(),
        message: None,
        attempts: 0,
        next_sync_at: None,
        last_synced_at: None,
        work_id: None,
    }
}
