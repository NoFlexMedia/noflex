// SPDX-License-Identifier: AGPL-3.0-only
//
// Requests for titles outside the library, the notifications they raise and
// watchlists, as viewers and administrators see them. Decisions live in
// `noflex_plugin_host::requests::RequestService`; this is its surface.

use std::sync::Arc;

use async_graphql::{
    Context, InputObject, Object, SimpleObject,
    connection::{Connection, Edge},
};
use noflex_core::{
    ExternalId, ExternalIdView, IdSubject, LibraryId, MediaRequestId, NotificationId, UserId,
    WorkKind,
};
use noflex_plugin_host::{
    catalog::{CatalogSeason, ImageRef},
    integration_hooks::acq,
    requests::{
        AcquisitionRoute, NewRequest, NewWatchlistItem, RequestChanges, RequestError,
        RequestPolicy, RequestService, RequestSettings, RequestTarget,
    },
};
use noflex_storage::{
    Storage,
    domain::{User, Work},
    query::PageCursor,
    requests::{
        EpisodeNumber, MediaRequest, Notification, OptionValue, RequestDownload, RequestEvent,
        RequestFilter, RequestOptions, RequestOrigin, RequestPolicyOverride, RequestQuality,
        RequestStatus, WatchlistItem,
    },
};

use crate::{access, error::gql_err};

/// A request mutation's refusal, with a code clients can branch on.
pub const REQUEST_REFUSED: &str = "REQUEST_REFUSED";

pub(crate) fn service<'a>(ctx: &'a Context<'_>) -> async_graphql::Result<&'a Arc<RequestService>> {
    ctx.data::<Arc<RequestService>>()
        .map_err(|_| async_graphql::Error::new("requests aren’t available on this server"))
}

fn refused(e: RequestError) -> async_graphql::Error {
    use async_graphql::ErrorExtensions as _;
    match e {
        RequestError::Storage(error) => {
            tracing::warn!(%error, "request storage failed");
            async_graphql::Error::new("internal server error")
        }
        other => async_graphql::Error::new(other.to_string())
            .extend_with(|_, ext| ext.set("code", REQUEST_REFUSED)),
    }
}

pub(crate) async fn caller(ctx: &Context<'_>) -> async_graphql::Result<User> {
    let id = access::user(ctx)?;
    ctx.data::<Arc<dyn Storage>>()?
        .get_user(id)
        .await
        .map_err(gql_err)?
        .ok_or_else(|| async_graphql::Error::new("authentication required"))
}

/// The URL a provider's image is served at, signed so a client can name
/// only images the server offered.
pub(crate) fn image_url(ctx: &Context<'_>, image: Option<&ImageRef>) -> Option<String> {
    let image = image?;
    let jwt = ctx.data_opt::<Arc<noflex_auth::JwtConfig>>()?;
    let payload = format!("{}\n{}", image.provider, image.handle);
    Some(format!(
        "/discover/images/{}",
        noflex_auth::sign_payload(jwt, crate::discover::IMAGE_PURPOSE, payload.as_bytes())
    ))
}

/// What signed kept-poster URLs are for, so no other token opens one.
pub const TITLE_ART_PURPOSE: &str = "title-art";

/// The URL a poster kept in the image cache is served at, signed so a
/// client can name only posters the server showed it.
pub(crate) fn kept_poster_url(ctx: &Context<'_>, name: Option<&str>) -> Option<String> {
    let name = name?;
    let jwt = ctx.data_opt::<Arc<noflex_auth::JwtConfig>>()?;
    Some(format!(
        "/title-art/{}",
        noflex_auth::sign_payload(jwt, TITLE_ART_PURPOSE, name.as_bytes())
    ))
}

/// A viewer's request for a title, as its requester, someone who also
/// asked for it, or an administrator sees it.
#[derive(Clone)]
pub struct MediaRequestView(pub MediaRequest);

#[Object(name = "MediaRequest")]
impl MediaRequestView {
    async fn id(&self) -> MediaRequestId {
        self.0.id
    }
    /// `MOVIE` or `SERIES`.
    async fn kind(&self) -> WorkKind {
        self.0.kind
    }
    async fn title(&self) -> &str {
        &self.0.title
    }
    async fn year(&self) -> Option<i32> {
        self.0.year
    }
    /// Every id the title carries, in any namespace.
    async fn external_ids(&self, ctx: &Context<'_>) -> Vec<ExternalIdView> {
        ExternalIdView::list(ctx, &self.0.external_ids, IdSubject::Work(self.0.kind))
    }
    async fn quality(&self) -> RequestQuality {
        self.0.quality
    }
    /// Seasons asked for; empty for a film or a whole series.
    async fn seasons(&self) -> &[u32] {
        &self.0.seasons
    }
    async fn episodes(&self) -> &[EpisodeNumber] {
        &self.0.episodes
    }
    async fn monitor_future(&self) -> bool {
        self.0.monitor_future
    }
    /// Where the request is. Only the library makes it available.
    async fn status(&self) -> RequestStatus {
        self.0.status
    }
    async fn origin(&self) -> RequestOrigin {
        self.0.origin
    }
    async fn created_at(&self) -> time::OffsetDateTime {
        self.0.created_at
    }
    async fn updated_at(&self) -> time::OffsetDateTime {
        self.0.updated_at
    }
    async fn decided_at(&self) -> Option<time::OffsetDateTime> {
        self.0.decided_at
    }
    /// What an administrator said approving or rejecting it.
    async fn decision_note(&self) -> Option<&str> {
        self.0.decision_note.as_deref()
    }
    async fn comment(&self) -> Option<&str> {
        self.0.comment.as_deref()
    }
    /// Its poster, as kept when it was asked for.
    async fn poster_url(&self, ctx: &Context<'_>) -> Option<String> {
        kept_poster_url(ctx, self.0.poster.as_deref())
    }
    /// Download progress in [0, 1] while the service downloads it.
    async fn progress(&self) -> Option<f32> {
        self.0.progress
    }
    async fn downloads(&self) -> &[RequestDownload] {
        &self.0.downloads
    }
    /// What went wrong, or what the service says about it.
    async fn message(&self) -> Option<&str> {
        self.0.message.as_deref()
    }
    /// The acquisition service's own state (`downloading`, `missing`).
    async fn upstream_state(&self) -> Option<&str> {
        self.0.upstream_state.as_deref()
    }
    /// Whether the service watches for it.
    async fn monitored(&self) -> bool {
        self.0.monitored
    }
    /// Whether the caller made it.
    async fn mine(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        Ok(self.0.requested_by == Some(access::user(ctx)?))
    }
    /// Who asked for it. Viewers see only whether it was them; for
    /// administrators, the requester.
    async fn requested_by(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<User>> {
        let user = access::request_user(ctx)?;
        if !user.is_admin {
            return Ok(None);
        }
        match self.0.requested_by {
            Some(id) => ctx
                .data::<Arc<dyn Storage>>()?
                .get_user(id)
                .await
                .map_err(gql_err),
            None => Ok(None),
        }
    }
    /// The administrator who made it for its requester. Administrators
    /// only.
    async fn made_by(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<User>> {
        if !access::request_user(ctx)?.is_admin {
            return Ok(None);
        }
        match self.0.made_by {
            Some(id) => ctx
                .data::<Arc<dyn Storage>>()?
                .get_user(id)
                .await
                .map_err(gql_err),
            None => Ok(None),
        }
    }
    /// An administrator made it for its requester.
    async fn on_behalf(&self) -> bool {
        self.0.made_by.is_some()
    }
    /// A mirrored request's requester as the service named them, when
    /// they have no account here. Administrators only.
    async fn requested_by_name(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<&str>> {
        Ok(access::request_user(ctx)?
            .is_admin
            .then_some(self.0.requested_by_name.as_deref())
            .flatten())
    }
    /// How many others also asked for it.
    async fn also_requested_by(&self, ctx: &Context<'_>) -> async_graphql::Result<u32> {
        let watchers = ctx
            .data::<Arc<dyn Storage>>()?
            .request_watchers(self.0.id)
            .await
            .map_err(gql_err)?;
        Ok(u32::try_from(watchers.len()).unwrap_or(u32::MAX))
    }
    /// The library work that fulfils it, once the viewer can play some.
    async fn work(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Work>> {
        let Some(id) = self.0.work_id else {
            return Ok(None);
        };
        let storage = ctx.data::<Arc<dyn Storage>>()?;
        let user = access::request_user(ctx)?;
        match storage.get_work(id).await.map_err(gql_err)? {
            Some(work) => access::visible_work(storage, user, work).await,
            None => Ok(None),
        }
    }
    /// Which service acquires it, and its link there. Administrators only.
    async fn acquisition(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Option<RequestAcquisition>> {
        if !access::request_user(ctx)?.is_admin {
            return Ok(None);
        }
        let Some(plugin) = self.0.plugin_id.clone() else {
            return Ok(None);
        };
        let service = service(ctx)?;
        let options = service
            .chosen_options(&self.0)
            .await
            .into_iter()
            .map(|o| AcquisitionOptionSetting {
                key: o.key,
                label: o.label,
                values: o.values,
                labels: o.labels,
            })
            .collect();
        Ok(Some(RequestAcquisition {
            plugin_name: service.plugin_name(&plugin),
            plugin_id: plugin,
            connection_id: self.0.connection_id.clone(),
            upstream_url: self.0.upstream_url.clone(),
            options,
            search_now: self.0.options.search_now,
            attempts: self.0.attempts,
            last_synced_at: self.0.last_synced_at,
        }))
    }
    /// How it's to be fetched: the route's options and anyone's choices,
    /// set before it's handed over too. Administrators only.
    async fn options(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<&RequestOptions>> {
        Ok(access::request_user(ctx)?
            .is_admin
            .then_some(&self.0.options))
    }
    /// The series' seasons as any discovery provider that knows its ids
    /// lists them, else as the request and the library know them, with how
    /// much of each the library holds: what an administrator picks from
    /// when changing it. Empty for a film. Administrators only.
    async fn season_choices(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<crate::discover::DiscoverSeason>> {
        if !access::request_user(ctx)?.is_admin || self.0.kind != WorkKind::Series {
            return Ok(Vec::new());
        }
        let service = service(ctx)?;
        let local = match service
            .library_work(WorkKind::Series, &self.0.external_ids)
            .await
        {
            Some(work) => service.local_episodes(work).await,
            None => Default::default(),
        };
        let seasons = match service
            .catalog()
            .details_by_any(WorkKind::Series, &self.0.external_ids, None)
            .await
        {
            Ok((_, details)) => details.seasons,
            Err(_) => stored_seasons(&self.0, &local),
        };
        Ok(seasons
            .into_iter()
            .map(|season| {
                let held = local
                    .get(&season.number)
                    .map(|s| s.iter().copied().collect())
                    .unwrap_or_default();
                let stored = self.0.aired.get(&season.number).copied();
                crate::discover::DiscoverSeason::new(season, held, stored)
            })
            .collect())
    }
    /// What was done to it and by whom. Administrators see all of it; the
    /// requester sees what happened to it, not who did it.
    async fn history(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<RequestEvent>> {
        let user = access::request_user(ctx)?;
        let mut events = ctx
            .data::<Arc<dyn Storage>>()?
            .request_events(self.0.id)
            .await
            .map_err(gql_err)?;
        if !user.is_admin {
            for e in &mut events {
                if e.actor != Some(user.user_id) {
                    e.actor = None;
                }
                e.detail = None;
                e.changes.retain(|c| c.field.is_viewers());
            }
        }
        Ok(events)
    }
    /// Whether the caller can withdraw it.
    async fn can_cancel(&self, ctx: &Context<'_>) -> async_graphql::Result<bool> {
        let user = access::request_user(ctx)?;
        Ok(!self.0.status.is_final()
            && (user.is_admin || self.0.requested_by == Some(user.user_id)))
    }
}

/// The seasons a request and the library know of, with no provider to
/// list them: those it asks for, those with aired counts kept, and those
/// the library holds, specials aside.
fn stored_seasons(
    r: &MediaRequest,
    local: &std::collections::BTreeMap<u32, std::collections::BTreeSet<u32>>,
) -> Vec<CatalogSeason> {
    let mut numbers: Vec<u32> = r
        .seasons
        .iter()
        .chain(r.aired.keys())
        .chain(local.keys())
        .copied()
        .filter(|n| *n != 0)
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
        .into_iter()
        .map(|number| CatalogSeason {
            number,
            title: format!("Season {number}"),
            air_date: None,
            // What the library holds isn't a count of the season: with none
            // kept, it's unknown.
            episode_count: r.aired.get(&number).copied().unwrap_or(0),
            aired: r.aired.get(&number).copied(),
            poster: None,
            overview: None,
            episodes: Vec::new(),
        })
        .collect()
}

/// Where a request is being acquired.
#[derive(SimpleObject)]
pub struct RequestAcquisition {
    pub plugin_id: String,
    /// The plugin's display name; null once it's gone.
    pub plugin_name: Option<String>,
    pub connection_id: Option<String>,
    pub upstream_url: Option<String>,
    /// The connection's own options as chosen for it, named as the
    /// connection names them.
    pub options: Vec<AcquisitionOptionSetting>,
    /// Search at once; null leaves it to the connection's default.
    pub search_now: Option<bool>,
    pub attempts: u32,
    pub last_synced_at: Option<time::OffsetDateTime>,
}

/// One option chosen for a request, for showing.
#[derive(SimpleObject)]
pub struct AcquisitionOptionSetting {
    pub key: String,
    /// What the connection calls the option ("Quality profile"); its key
    /// when it can't say.
    pub label: String,
    pub values: Vec<String>,
    /// `values` as the connection names them, in the same order.
    pub labels: Vec<String>,
}

#[derive(InputObject)]
struct EpisodeNumberInput {
    season: u32,
    episode: u32,
}

/// Acquisition choices; only a user allowed advanced requests may make them.
#[derive(InputObject, Default)]
struct RequestOptionsInput {
    search_now: Option<bool>,
    /// Values for the options the connection describes
    /// (`AcquisitionConnection.options`), by key.
    #[graphql(default)]
    values: Vec<OptionValue>,
}

impl From<RequestOptionsInput> for RequestOptions {
    fn from(i: RequestOptionsInput) -> Self {
        RequestOptions::default().overlaid(&Self {
            search_now: i.search_now,
            values: i.values,
        })
    }
}

/// Where an edited request goes: a connection, or both fields null for
/// wherever the routes send it.
#[derive(InputObject)]
struct RequestTargetInput {
    plugin_id: Option<String>,
    connection_id: Option<String>,
}

/// An administrator's change to a request; a field left out stays as it
/// is.
#[derive(InputObject, Default)]
struct MediaRequestChangesInput {
    quality: Option<RequestQuality>,
    /// Seasons wanted; empty for the whole series.
    seasons: Option<Vec<u32>>,
    /// Keep watching for seasons still to come.
    monitor_future: Option<bool>,
    /// Left out, it stays where it is, unless the quality changes: then
    /// the routes choose again, as a 4K request usually belongs on another
    /// server.
    target: Option<RequestTargetInput>,
    /// Replaces every option. Left out, they stay, except the
    /// connection's own when it moves to another, as those name things on
    /// the old one.
    options: Option<RequestOptionsInput>,
}

impl TryFrom<MediaRequestChangesInput> for RequestChanges {
    type Error = async_graphql::Error;

    fn try_from(i: MediaRequestChangesInput) -> async_graphql::Result<Self> {
        let target = match i.target {
            None => None,
            Some(RequestTargetInput {
                plugin_id: None,
                connection_id: None,
            }) => Some(RequestTarget::Automatic),
            Some(RequestTargetInput {
                plugin_id: Some(plugin_id),
                connection_id: Some(connection_id),
            }) => Some(RequestTarget::Connection {
                plugin_id,
                connection_id,
            }),
            Some(_) => {
                return Err(refused(RequestError::InvalidInput(
                    "Name both the service and its connection, or neither".into(),
                )));
            }
        };
        Ok(Self {
            quality: i.quality,
            seasons: i.seasons,
            episodes: None,
            monitor_future: i.monitor_future,
            target,
            options: i.options.map(RequestOptions::from),
        })
    }
}

/// What `updateMediaRequest` did.
#[derive(SimpleObject)]
struct MediaRequestUpdate {
    /// The request as it is now; when `merged`, the open request it
    /// joined.
    request: MediaRequestView,
    /// The change made it a duplicate of an open request for the same
    /// title and quality: it closed, and its requesters joined that one.
    merged: bool,
}

/// What to request.
#[derive(InputObject)]
struct RequestMediaInput {
    /// `MOVIE` or `SERIES`.
    kind: WorkKind,
    /// Every id `discover` lists for it, in any namespace; at least one
    /// that identifies the title.
    external_ids: Vec<ExternalId>,
    title: String,
    year: Option<i32>,
    #[graphql(default)]
    quality: RequestQuality,
    /// Seasons wanted; empty for a whole series.
    #[graphql(default)]
    seasons: Vec<u32>,
    #[graphql(default)]
    episodes: Vec<EpisodeNumberInput>,
    /// Keep watching for seasons still to come.
    #[graphql(default)]
    monitor_future: bool,
    comment: Option<String>,
    /// The poster `discover` offered for it, by its URL.
    poster_url: Option<String>,
    #[graphql(default)]
    anime: bool,
    /// ISO 639-1 original language.
    language: Option<String>,
    library_id: Option<LibraryId>,
    options: Option<RequestOptionsInput>,
    /// Request it for this user instead of the caller. Administrators only:
    /// it's the user's request, approved as the administrator's own are, and
    /// charges none of their quota.
    for_user: Option<UserId>,
}

/// What `requestMedia` did.
#[derive(SimpleObject)]
struct RequestMediaResult {
    request: MediaRequestView,
    /// Someone else had asked already: the caller joined their request.
    joined: bool,
}

#[derive(Default)]
pub(crate) struct RequestsQuery;

#[Object]
impl RequestsQuery {
    /// What the caller may discover and request.
    async fn request_policy(&self, ctx: &Context<'_>) -> async_graphql::Result<RequestPolicy> {
        let user = caller(ctx).await?;
        service(ctx)?.policy_for(&user).await.map_err(gql_err)
    }

    /// The caller's requests and those they also asked for, newest first.
    async fn my_requests(
        &self,
        ctx: &Context<'_>,
        #[graphql(default)] statuses: Vec<RequestStatus>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, MediaRequestView>> {
        let user = access::user(ctx)?;
        page(
            ctx,
            RequestFilter {
                user: Some(user),
                statuses,
                limit: limit(first),
                cursor: after.map(PageCursor),
                ..Default::default()
            },
        )
        .await
    }

    /// Every request, newest first: the approval queue with
    /// `statuses: [PENDING]`. Administrators only.
    async fn media_requests(
        &self,
        ctx: &Context<'_>,
        #[graphql(default)] statuses: Vec<RequestStatus>,
        kind: Option<WorkKind>,
        user_id: Option<UserId>,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, MediaRequestView>> {
        access::require_admin(ctx)?;
        page(
            ctx,
            RequestFilter {
                user: user_id,
                statuses,
                kind,
                limit: limit(first),
                cursor: after.map(PageCursor),
            },
        )
        .await
    }

    /// One request the caller made, asked for too, or, for an
    /// administrator, any.
    async fn media_request(
        &self,
        ctx: &Context<'_>,
        id: MediaRequestId,
    ) -> async_graphql::Result<Option<MediaRequestView>> {
        visible_request(ctx, id).await
    }

    /// How discovery and requests are set up. Administrators only.
    async fn request_settings(&self, ctx: &Context<'_>) -> async_graphql::Result<RequestSettings> {
        access::require_admin(ctx)?;
        service(ctx)?.settings().await.map_err(gql_err)
    }

    /// Where requests go, tried in order. Administrators only.
    async fn acquisition_routes(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<Vec<AcquisitionRoute>> {
        access::require_admin(ctx)?;
        service(ctx)?.routes().await.map_err(gql_err)
    }

    /// Every acquisition service connection and what it offers: its
    /// version, kinds and the options it describes, or why it can't be
    /// reached. `fresh` asks each again now. Administrators only.
    async fn acquisition_connections(
        &self,
        ctx: &Context<'_>,
        #[graphql(default)] fresh: bool,
    ) -> async_graphql::Result<Vec<AcquisitionConnectionView>> {
        access::require_admin(ctx)?;
        Ok(service(ctx)?
            .connections(fresh)
            .await
            .into_iter()
            .map(AcquisitionConnectionView::from)
            .collect())
    }

    /// The options a request of `kind` at `quality` can choose from, for a
    /// user allowed advanced requests: each connection that could take it,
    /// by name, without its address, with only the options and choices
    /// that apply to it.
    async fn request_choices(
        &self,
        ctx: &Context<'_>,
        kind: WorkKind,
        #[graphql(default)] quality: RequestQuality,
    ) -> async_graphql::Result<Vec<AcquisitionConnectionView>> {
        let user = caller(ctx).await?;
        let service = service(ctx)?;
        if !service.policy_for(&user).await.map_err(gql_err)?.advanced {
            return Err(async_graphql::Error::new(
                "You can’t choose how titles are fetched",
            ));
        }
        let uhd = quality == RequestQuality::Uhd;
        Ok(service
            .connections(false)
            .await
            .into_iter()
            .map(AcquisitionConnectionView::from)
            .filter(|c| c.error.is_none() && c.kinds.contains(&kind))
            .filter(|c| c.quality_4k == uhd || c.capabilities.iter().any(|f| f == "QUALITY_4K"))
            .map(|mut c| {
                // Viewers see what to choose, not what an administrator fixes.
                c.warnings.clear();
                c.options
                    .retain(|f| f.kinds.is_empty() || f.kinds.contains(&kind));
                for field in &mut c.options {
                    field.choices.retain(|choice| {
                        (choice.kinds.is_empty() || choice.kinds.contains(&kind))
                            && choice.quality_4k.is_none_or(|q| q == uhd)
                    });
                }
                c
            })
            .collect())
    }

    /// What an administrator set for `userId`, over the defaults; null
    /// fields follow them. Administrators only.
    async fn user_request_policy(
        &self,
        ctx: &Context<'_>,
        user_id: UserId,
    ) -> async_graphql::Result<UserRequestPolicy> {
        access::require_admin(ctx)?;
        let storage = ctx.data::<Arc<dyn Storage>>()?;
        let over = storage
            .user_request_policy(user_id)
            .await
            .map_err(gql_err)?
            .unwrap_or_default();
        let user = storage
            .get_user(user_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("user not found"))?;
        let effective = service(ctx)?.policy_for(&user).await.map_err(gql_err)?;
        Ok(UserRequestPolicy::new(over, effective))
    }

    /// What the caller chooses for their own requests.
    async fn request_preferences(
        &self,
        ctx: &Context<'_>,
    ) -> async_graphql::Result<RequestPreferencesView> {
        let user = caller(ctx).await?;
        let service = service(ctx)?;
        let policy = service.policy_for(&user).await.map_err(gql_err)?;
        Ok(RequestPreferencesView::new(
            service.preferences(user.id).await,
            &policy,
        ))
    }

    /// The caller's notifications, newest first.
    async fn notifications(
        &self,
        ctx: &Context<'_>,
        #[graphql(default)] unread_only: bool,
        first: Option<i32>,
        after: Option<String>,
    ) -> async_graphql::Result<Connection<String, Notification>> {
        let user = access::user(ctx)?;
        let page = ctx
            .data::<Arc<dyn Storage>>()?
            .list_notifications(user, unread_only, limit(first), after.map(PageCursor))
            .await
            .map_err(gql_err)?;
        let mut connection = Connection::new(false, page.next_cursor.is_some());
        connection.edges.extend(
            page.items
                .into_iter()
                .map(|n| Edge::new(n.id.to_string(), n)),
        );
        Ok(connection)
    }

    async fn unread_notification_count(&self, ctx: &Context<'_>) -> async_graphql::Result<u32> {
        let user = access::user(ctx)?;
        ctx.data::<Arc<dyn Storage>>()?
            .unread_notification_count(user)
            .await
            .map_err(gql_err)
    }

    /// The caller's watchlist, newest first: titles in the library and not.
    async fn watchlist(&self, ctx: &Context<'_>) -> async_graphql::Result<Vec<WatchlistEntry>> {
        let user = access::user(ctx)?;
        let items = ctx
            .data::<Arc<dyn Storage>>()?
            .watchlist(user)
            .await
            .map_err(gql_err)?;
        Ok(items.into_iter().map(WatchlistEntry).collect())
    }
}

fn limit(first: Option<i32>) -> u32 {
    first.map_or(30, |f| f.clamp(1, 100) as u32)
}

async fn page(
    ctx: &Context<'_>,
    filter: RequestFilter,
) -> async_graphql::Result<Connection<String, MediaRequestView>> {
    let page = ctx
        .data::<Arc<dyn Storage>>()?
        .list_media_requests(&filter)
        .await
        .map_err(gql_err)?;
    let mut connection = Connection::new(false, page.next_cursor.is_some());
    connection.edges.extend(
        page.items
            .into_iter()
            .map(|r| Edge::new(r.id.to_string(), MediaRequestView(r))),
    );
    Ok(connection)
}

pub(crate) async fn visible_request(
    ctx: &Context<'_>,
    id: MediaRequestId,
) -> async_graphql::Result<Option<MediaRequestView>> {
    let user = access::request_user(ctx)?;
    let storage = ctx.data::<Arc<dyn Storage>>()?;
    let Some(request) = storage.get_media_request(id).await.map_err(gql_err)? else {
        return Ok(None);
    };
    if user.is_admin || request.requested_by == Some(user.user_id) {
        return Ok(Some(MediaRequestView(request)));
    }
    let watchers = storage.request_watchers(id).await.map_err(gql_err)?;
    Ok(watchers
        .contains(&user.user_id)
        .then_some(MediaRequestView(request)))
}

/// One acquisition service connection.
#[derive(SimpleObject)]
#[graphql(name = "AcquisitionConnection")]
pub struct AcquisitionConnectionView {
    pub plugin_id: String,
    pub plugin_name: String,
    pub connection_id: String,
    pub name: String,
    pub quality_4k: bool,
    pub anime: bool,
    /// Null when it can't be reached; `error` says why.
    pub service: Option<String>,
    pub version: Option<String>,
    pub kinds: Vec<WorkKind>,
    /// The id namespaces it finds titles by; empty for any.
    pub namespaces: Vec<String>,
    /// What may be chosen about how it fetches, as it describes it.
    pub options: Vec<AcquisitionOptionField>,
    /// What it can do: `MOVIES`, `SEASONS`, `QUALITY_4K`, `CANCEL`,
    /// `MIRROR`, ...
    pub capabilities: Vec<String>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
}

/// How an acquisition option is set, which picks its form field.
#[derive(async_graphql::Enum, Clone, Copy, PartialEq, Eq)]
pub enum AcquisitionOptionKind {
    /// One of its choices.
    Choice,
    /// Any number of its choices.
    MultiChoice,
    /// `true` or `false`.
    Switch,
    Text,
}

/// Something a route, or a requester allowed to, may choose about how a
/// connection fetches a title, as the connection describes it.
#[derive(SimpleObject)]
pub struct AcquisitionOptionField {
    /// What its value is set under, in `AcquisitionOptionValueInput.key`.
    pub key: String,
    pub label: String,
    pub description: Option<String>,
    pub kind: AcquisitionOptionKind,
    /// Asked only of requests for these kinds; empty for any.
    pub kinds: Vec<WorkKind>,
    /// Another option's key whose value narrows `choices` by their `parent`.
    pub depends_on: Option<String>,
    pub choices: Vec<AcquisitionOptionChoice>,
}

/// One value an acquisition option offers.
#[derive(SimpleObject)]
pub struct AcquisitionOptionChoice {
    pub value: String,
    pub label: String,
    /// Free space for a folder, a profile's cutoff.
    pub detail: Option<String>,
    /// Offered only for these kinds; empty for any.
    pub kinds: Vec<WorkKind>,
    /// Offered only for a 4K request (true) or a standard one (false);
    /// null for either.
    pub quality_4k: Option<bool>,
    /// Offered only while the option `dependsOn` names holds this value;
    /// with that option unset, its default choice counts.
    pub parent: Option<String>,
    /// What the service uses when nothing is chosen.
    pub is_default: bool,
}

fn work_kind(kind: noflex_plugin_host::plugin_types::WorkKind) -> WorkKind {
    use noflex_plugin_host::plugin_types::WorkKind as W;
    match kind {
        W::Series => WorkKind::Series,
        _ => WorkKind::Movie,
    }
}

fn option_field(f: acq::OptionField) -> AcquisitionOptionField {
    AcquisitionOptionField {
        key: f.key,
        label: f.label,
        description: f.description,
        kind: match f.kind {
            acq::OptionKind::Choice => AcquisitionOptionKind::Choice,
            acq::OptionKind::MultiChoice => AcquisitionOptionKind::MultiChoice,
            acq::OptionKind::Switch => AcquisitionOptionKind::Switch,
            acq::OptionKind::Text => AcquisitionOptionKind::Text,
        },
        kinds: f.kinds.into_iter().map(work_kind).collect(),
        depends_on: f.depends_on,
        choices: f
            .choices
            .into_iter()
            .map(|c| AcquisitionOptionChoice {
                value: c.value,
                label: c.label,
                detail: c.detail,
                kinds: c.kinds.into_iter().map(work_kind).collect(),
                quality_4k: c.quality_4k,
                parent: c.parent,
                is_default: c.is_default,
            })
            .collect(),
    }
}

impl From<noflex_plugin_host::requests::AcquisitionConnection> for AcquisitionConnectionView {
    fn from(c: noflex_plugin_host::requests::AcquisitionConnection) -> Self {
        use acq::Capabilities as C;
        let mut view = Self {
            plugin_id: c.plugin_id,
            plugin_name: c.plugin_name,
            connection_id: c.connection_id,
            name: c.name,
            quality_4k: c.quality_4k,
            anime: c.anime,
            service: None,
            version: None,
            kinds: Vec::new(),
            namespaces: Vec::new(),
            options: Vec::new(),
            capabilities: Vec::new(),
            warnings: Vec::new(),
            error: None,
        };
        match c.info {
            Ok(info) => {
                view.service = Some(info.service);
                view.version = info.version;
                view.kinds = info.kinds.into_iter().map(work_kind).collect();
                view.namespaces = info.namespaces;
                view.options = info.options.into_iter().map(option_field).collect();
                for (flag, name) in [
                    (C::MOVIES, "MOVIES"),
                    (C::SERIES, "SERIES"),
                    (C::SEASONS, "SEASONS"),
                    (C::EPISODES, "EPISODES"),
                    (C::SPECIALS, "SPECIALS"),
                    (C::QUALITY_4K, "QUALITY_4K"),
                    (C::CANCEL, "CANCEL"),
                    (C::RETRY, "RETRY"),
                    (C::PROGRESS, "PROGRESS"),
                    (C::MIRROR, "MIRROR"),
                    (C::APPROVALS, "APPROVALS"),
                    (C::MONITOR_FUTURE, "MONITOR_FUTURE"),
                ] {
                    if info.capabilities.contains(flag) {
                        view.capabilities.push(name.into());
                    }
                }
                view.warnings = info.warnings;
            }
            Err(error) => view.error = Some(error.to_string()),
        }
        view
    }
}

/// An administrator's settings for one user, and what they come to.
#[derive(SimpleObject)]
pub struct UserRequestPolicy {
    pub discover: Option<bool>,
    pub request_movies: Option<bool>,
    pub request_series: Option<bool>,
    pub request_uhd: Option<bool>,
    pub auto_approve_movies: Option<bool>,
    pub auto_approve_series: Option<bool>,
    pub auto_approve_uhd: Option<bool>,
    pub advanced: Option<bool>,
    pub movie_quota: Option<u32>,
    pub series_quota: Option<u32>,
    pub quota_days: Option<u32>,
    pub unlimited: Option<bool>,
    pub auto_request_watchlist: Option<bool>,
    pub report_problems: Option<bool>,
    /// With the defaults filled in.
    pub effective: RequestPolicy,
}

impl UserRequestPolicy {
    fn new(o: RequestPolicyOverride, effective: RequestPolicy) -> Self {
        Self {
            discover: o.discover,
            request_movies: o.request_movies,
            request_series: o.request_series,
            request_uhd: o.request_uhd,
            auto_approve_movies: o.auto_approve_movies,
            auto_approve_series: o.auto_approve_series,
            auto_approve_uhd: o.auto_approve_uhd,
            advanced: o.advanced,
            movie_quota: o.movie_quota,
            series_quota: o.series_quota,
            quota_days: o.quota_days,
            unlimited: o.unlimited,
            auto_request_watchlist: o.auto_request_watchlist,
            report_problems: o.report_problems,
            effective,
        }
    }
}

/// What a viewer chooses for their own requests.
#[derive(SimpleObject)]
#[graphql(name = "RequestPreferences")]
pub struct RequestPreferencesView {
    /// Request what they add to their watchlist. Takes effect only while
    /// `watchlistAllowed`.
    pub watchlist: bool,
    /// Whether their request policy lets the watchlist request for them.
    pub watchlist_allowed: bool,
}

impl RequestPreferencesView {
    fn new(
        preferences: noflex_plugin_host::requests::RequestPreferences,
        policy: &RequestPolicy,
    ) -> Self {
        Self {
            watchlist: preferences.watchlist,
            watchlist_allowed: policy.auto_request_watchlist,
        }
    }
}

/// A user's settings over the defaults; null follows the default.
#[derive(InputObject, Default)]
struct UserRequestPolicyInput {
    discover: Option<bool>,
    request_movies: Option<bool>,
    request_series: Option<bool>,
    request_uhd: Option<bool>,
    auto_approve_movies: Option<bool>,
    auto_approve_series: Option<bool>,
    auto_approve_uhd: Option<bool>,
    advanced: Option<bool>,
    movie_quota: Option<u32>,
    series_quota: Option<u32>,
    quota_days: Option<u32>,
    unlimited: Option<bool>,
    auto_request_watchlist: Option<bool>,
    report_problems: Option<bool>,
}

/// A change to [`RequestSettings`]; fields left out keep their value.
#[derive(InputObject)]
struct RequestSettingsInput {
    discovery_enabled: Option<bool>,
    /// ISO 3166-1 alpha-2.
    discovery_region: Option<String>,
    requests_enabled: Option<bool>,
    defaults: Option<RequestPolicy>,
    mirror_upstream: Option<bool>,
}

/// A title on a watchlist.
pub struct WatchlistEntry(pub WatchlistItem);

#[Object(name = "WatchlistItem")]
impl WatchlistEntry {
    /// NoFlex's own key for the item, for removing it.
    async fn key(&self) -> &str {
        &self.0.key
    }
    async fn kind(&self) -> WorkKind {
        self.0.kind
    }
    async fn title(&self) -> &str {
        &self.0.title
    }
    async fn year(&self) -> Option<i32> {
        self.0.year
    }
    async fn external_ids(&self, ctx: &Context<'_>) -> Vec<ExternalIdView> {
        ExternalIdView::list(ctx, &self.0.external_ids, IdSubject::Work(self.0.kind))
    }
    async fn added_at(&self) -> time::OffsetDateTime {
        self.0.added_at
    }
    /// Its poster, as kept when it was added.
    async fn poster_url(&self, ctx: &Context<'_>) -> Option<String> {
        kept_poster_url(ctx, self.0.poster.as_deref())
    }
    /// The library's work for it, once the caller can play it.
    async fn work(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<Work>> {
        crate::discover::library_work(ctx, self.0.kind, &self.0.external_ids).await
    }
    /// The open request for it the caller can see, if any.
    async fn request(&self, ctx: &Context<'_>) -> async_graphql::Result<Option<MediaRequestView>> {
        crate::discover::open_request(ctx, self.0.kind, &self.0.external_ids).await
    }
}

/// A title to add to the watchlist.
#[derive(InputObject)]
struct WatchlistInput {
    kind: WorkKind,
    external_ids: Vec<ExternalId>,
    title: String,
    year: Option<i32>,
    poster_url: Option<String>,
}

/// The poster a client hands back by its URL, if this server signed it.
pub(crate) fn image_from_url(ctx: &Context<'_>, url: Option<&str>) -> Option<ImageRef> {
    let token = url?.split(['?', '#']).next()?.rsplit('/').next()?;
    let jwt = ctx.data_opt::<Arc<noflex_auth::JwtConfig>>()?;
    let payload = noflex_auth::verify_payload(jwt, crate::discover::IMAGE_PURPOSE, token)?;
    let payload = String::from_utf8(payload).ok()?;
    let (provider, handle) = payload.split_once('\n')?;
    Some(ImageRef {
        provider: provider.to_string(),
        handle: handle.to_string(),
    })
}

#[derive(Default)]
pub(crate) struct RequestsMutation;

#[Object]
impl RequestsMutation {
    /// Request a film or series, or join the open request for it. Refusals
    /// (no permission, quota reached, already in the library) carry code
    /// `REQUEST_REFUSED` and a message for the viewer.
    async fn request_media(
        &self,
        ctx: &Context<'_>,
        input: RequestMediaInput,
    ) -> async_graphql::Result<RequestMediaResult> {
        let user = caller(ctx).await?;
        if user.role == noflex_core::UserRole::Guest {
            return Err(refused(RequestError::NotAllowed(
                "Guests can’t request titles".into(),
            )));
        }
        let poster = image_from_url(ctx, input.poster_url.as_deref());
        let for_user = match input.for_user.filter(|id| *id != user.id) {
            Some(id) => {
                access::require_admin(ctx)?;
                Some(
                    ctx.data::<Arc<dyn Storage>>()?
                        .get_user(id)
                        .await
                        .map_err(gql_err)?
                        .ok_or_else(|| async_graphql::Error::new("user not found"))?,
                )
            }
            None => None,
        };
        let input = NewRequest {
            kind: Some(input.kind),
            external_ids: input.external_ids,
            title: input.title,
            year: input.year,
            quality: input.quality,
            seasons: input.seasons,
            episodes: input
                .episodes
                .into_iter()
                .map(|e| EpisodeNumber {
                    season: e.season,
                    episode: e.episode,
                })
                .collect(),
            monitor_future: input.monitor_future,
            comment: input.comment,
            poster,
            kept_poster: None,
            anime: input.anime,
            language: input.language,
            library_id: input.library_id,
            options: input.options.map(RequestOptions::from),
            origin: RequestOrigin::Noflex,
        };
        let service = service(ctx)?;
        let (request, joined) = match &for_user {
            Some(requester) => service.create_for(&user, requester, input).await,
            None => service.create(&user, input).await,
        }
        .map_err(refused)?;
        Ok(RequestMediaResult {
            request: MediaRequestView(request),
            joined,
        })
    }

    /// Approve a request, after making `changes` to it: a pending one, or
    /// a rejected or cancelled one, which reopens. When reopening it would
    /// duplicate an open request, its requesters join that one instead,
    /// which is returned. Administrators only.
    async fn approve_media_request(
        &self,
        ctx: &Context<'_>,
        id: MediaRequestId,
        changes: Option<MediaRequestChangesInput>,
        note: Option<String>,
    ) -> async_graphql::Result<MediaRequestView> {
        access::require_admin(ctx)?;
        let admin = caller(ctx).await?;
        let changes = changes.map(RequestChanges::try_from).transpose()?;
        service(ctx)?
            .approve(&admin, id, changes, note)
            .await
            .map(MediaRequestView)
            .map_err(refused)
    }

    /// Change any request, in any status: what it asks for, where it goes
    /// and how it's fetched. One a service already has is changed there
    /// now, or moved to another service. `note` is shown to its
    /// requesters. Refusals carry code `REQUEST_REFUSED`. Administrators
    /// only.
    async fn update_media_request(
        &self,
        ctx: &Context<'_>,
        id: MediaRequestId,
        changes: MediaRequestChangesInput,
        note: Option<String>,
    ) -> async_graphql::Result<MediaRequestUpdate> {
        access::require_admin(ctx)?;
        let admin = caller(ctx).await?;
        let changes = RequestChanges::try_from(changes)?;
        let update = service(ctx)?
            .update(&admin, id, changes, note)
            .await
            .map_err(refused)?;
        Ok(MediaRequestUpdate {
            request: MediaRequestView(update.request),
            merged: update.merged,
        })
    }

    /// Reject a pending request, saying why. Administrators only.
    async fn reject_media_request(
        &self,
        ctx: &Context<'_>,
        id: MediaRequestId,
        note: Option<String>,
    ) -> async_graphql::Result<MediaRequestView> {
        access::require_admin(ctx)?;
        let admin = caller(ctx).await?;
        service(ctx)?
            .reject(&admin, id, note)
            .await
            .map(MediaRequestView)
            .map_err(refused)
    }

    /// Withdraw a request: its requester or an administrator. The service
    /// stops acquiring it; nothing it already has is deleted.
    async fn cancel_media_request(
        &self,
        ctx: &Context<'_>,
        id: MediaRequestId,
    ) -> async_graphql::Result<MediaRequestView> {
        let user = caller(ctx).await?;
        service(ctx)?
            .cancel(&user, id)
            .await
            .map(MediaRequestView)
            .map_err(refused)
    }

    /// Try a failed request again. Administrators only.
    async fn retry_media_request(
        &self,
        ctx: &Context<'_>,
        id: MediaRequestId,
    ) -> async_graphql::Result<MediaRequestView> {
        access::require_admin(ctx)?;
        let admin = caller(ctx).await?;
        service(ctx)?
            .retry(&admin, id)
            .await
            .map(MediaRequestView)
            .map_err(refused)
    }

    /// Change how discovery and requests are set up. Administrators only.
    async fn set_request_settings(
        &self,
        ctx: &Context<'_>,
        input: RequestSettingsInput,
    ) -> async_graphql::Result<RequestSettings> {
        access::require_admin(ctx)?;
        let service = service(ctx)?;
        let mut settings = service.settings().await.map_err(gql_err)?;
        if let Some(v) = input.discovery_enabled {
            settings.discovery_enabled = v;
        }
        if let Some(v) = input.discovery_region {
            settings.discovery_region = noflex_plugin_host::requests::policy::region_code(&v)
                .ok_or_else(|| async_graphql::Error::new("A region is two letters, like US"))?;
        }
        if let Some(v) = input.requests_enabled {
            settings.requests_enabled = v;
        }
        if let Some(mut v) = input.defaults {
            v.quota_days = v.quota_days.clamp(1, 365);
            settings.defaults = v;
        }
        if let Some(v) = input.mirror_upstream {
            settings.mirror_upstream = v;
        }
        service.save_settings(&settings).await.map_err(gql_err)?;
        Ok(settings)
    }

    /// Replace the routes requests take, in order. Administrators only.
    async fn set_acquisition_routes(
        &self,
        ctx: &Context<'_>,
        routes: Vec<AcquisitionRoute>,
    ) -> async_graphql::Result<Vec<AcquisitionRoute>> {
        access::require_admin(ctx)?;
        service(ctx)?.save_routes(&routes).await.map_err(refused)?;
        Ok(routes)
    }

    /// Set what `userId` may request over the defaults; null clears every
    /// override. Administrators only.
    async fn set_user_request_policy(
        &self,
        ctx: &Context<'_>,
        user_id: UserId,
        policy: Option<UserRequestPolicyInput>,
    ) -> async_graphql::Result<UserRequestPolicy> {
        access::require_admin(ctx)?;
        let storage = ctx.data::<Arc<dyn Storage>>()?;
        let over = policy.map(|p| RequestPolicyOverride {
            discover: p.discover,
            request_movies: p.request_movies,
            request_series: p.request_series,
            request_uhd: p.request_uhd,
            auto_approve_movies: p.auto_approve_movies,
            auto_approve_series: p.auto_approve_series,
            auto_approve_uhd: p.auto_approve_uhd,
            advanced: p.advanced,
            movie_quota: p.movie_quota,
            series_quota: p.series_quota,
            quota_days: p.quota_days.map(|d| d.clamp(1, 365)),
            unlimited: p.unlimited,
            auto_request_watchlist: p.auto_request_watchlist,
            report_problems: p.report_problems,
        });
        storage
            .set_user_request_policy(user_id, over.as_ref())
            .await
            .map_err(gql_err)?;
        let user = storage
            .get_user(user_id)
            .await
            .map_err(gql_err)?
            .ok_or_else(|| async_graphql::Error::new("user not found"))?;
        let effective = service(ctx)?.policy_for(&user).await.map_err(gql_err)?;
        Ok(UserRequestPolicy::new(over.unwrap_or_default(), effective))
    }

    /// Change what the caller chooses for their own requests; fields left
    /// out keep their value.
    async fn set_request_preferences(
        &self,
        ctx: &Context<'_>,
        watchlist: Option<bool>,
    ) -> async_graphql::Result<RequestPreferencesView> {
        let user = caller(ctx).await?;
        let service = service(ctx)?;
        let mut preferences = service.preferences(user.id).await;
        if let Some(on) = watchlist {
            preferences.watchlist = on;
        }
        service
            .set_preferences(user.id, preferences)
            .await
            .map_err(gql_err)?;
        let policy = service.policy_for(&user).await.map_err(gql_err)?;
        Ok(RequestPreferencesView::new(preferences, &policy))
    }

    /// Mark the caller's notifications read: `ids`, or all of them when
    /// empty. Returns how many changed.
    async fn mark_notifications_read(
        &self,
        ctx: &Context<'_>,
        #[graphql(default)] ids: Vec<NotificationId>,
    ) -> async_graphql::Result<u64> {
        let user = access::user(ctx)?;
        ctx.data::<Arc<dyn Storage>>()?
            .mark_notifications_read(user, &ids)
            .await
            .map_err(gql_err)
    }

    /// Put a title on the caller's watchlist, in the library or not. When
    /// their policy allows it and they opted in (`requestPreferences`), it's
    /// requested for them as they would request it, and a refusal comes as
    /// a `WATCHLIST_NOT_REQUESTED` notification, never as an error.
    async fn add_to_watchlist(
        &self,
        ctx: &Context<'_>,
        input: WatchlistInput,
    ) -> async_graphql::Result<WatchlistEntry> {
        let user = access::user(ctx)?;
        let item = service(ctx)?
            .add_to_watchlist(
                user,
                NewWatchlistItem {
                    kind: input.kind,
                    external_ids: input.external_ids,
                    title: input.title,
                    year: input.year,
                    poster: image_from_url(ctx, input.poster_url.as_deref()),
                },
            )
            .await
            .map_err(refused)?;
        let caller = caller(ctx).await?;
        if caller.role != noflex_core::UserRole::Guest {
            // Asking whether the library has it can reach the catalogue,
            // too slow to hold the add for; how it went is pushed.
            let service = service(ctx)?.clone();
            let added = item.clone();
            tokio::spawn(async move { service.watchlist_added(&caller, &added).await });
        }
        Ok(WatchlistEntry(item))
    }

    /// Take a title off the caller's watchlist; returns its key, or null
    /// when it wasn't on it. A request the watchlist made for it is
    /// withdrawn while it's still pending and nobody else has joined it.
    async fn remove_from_watchlist(
        &self,
        ctx: &Context<'_>,
        key: String,
    ) -> async_graphql::Result<Option<String>> {
        let user = caller(ctx).await?;
        let removed = ctx
            .data::<Arc<dyn Storage>>()?
            .remove_watchlist_item(user.id, &key)
            .await
            .map_err(gql_err)?;
        if let Some(item) = &removed {
            service(ctx)?.watchlist_removed(&user, item).await;
        }
        Ok(removed.map(|item| item.key))
    }
}
