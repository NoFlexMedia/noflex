// SPDX-License-Identifier: AGPL-3.0-only
//
// An administrator changing a request: what it asks for (quality, seasons,
// seasons still to come) and how it's fetched (the connection and the
// options it describes). A request a service already has is changed
// there at once, or moved to another service; one the change makes a
// duplicate of another open request hands its people to that request.

use noflex_core::{UserId, WorkKind};
use noflex_storage::{
    domain::User,
    requests::{
        EpisodeNumber, MediaRequest, NotificationKind, RequestField, RequestFieldChange,
        RequestOptions, RequestOrigin, RequestQuality, RequestStatus,
    },
};

use super::{
    RequestError, RequestService, acquisition_options,
    lifecycle::{Ask, covers, has_all, identity, union},
    now, status_query,
};
use crate::{
    HookKind, PluginId, ProviderError,
    integration_hooks::{AcquisitionAnswer, AcquisitionOp, acq},
};

/// Where an edited request is acquired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestTarget {
    /// Wherever the routes send it.
    Automatic,
    /// One acquisition plugin's connection.
    Connection {
        plugin_id: String,
        connection_id: String,
    },
}

/// What an administrator changes on a request; `None` keeps a field.
#[derive(Debug, Clone, Default)]
pub struct RequestChanges {
    pub quality: Option<RequestQuality>,
    /// Seasons wanted; empty for the whole series.
    pub seasons: Option<Vec<u32>>,
    /// Single episodes wanted beside `seasons`.
    pub episodes: Option<Vec<EpisodeNumber>>,
    pub monitor_future: Option<bool>,
    /// `None` keeps it where it is, unless the quality changes: a 4K
    /// request usually belongs on another server, so the routes choose
    /// again.
    pub target: Option<RequestTarget>,
    /// Replaces every option. `None` keeps them, except the connection's
    /// own when the request moves to another: they name things on the old
    /// one.
    pub options: Option<RequestOptions>,
}

/// One of a request's chosen options, as its connection names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenOption {
    pub key: String,
    pub label: String,
    pub values: Vec<String>,
    /// `values` as the connection names them, in the same order.
    pub labels: Vec<String>,
}

/// What [`RequestService::update`] did.
#[derive(Debug, Clone)]
pub struct RequestUpdate {
    /// The request as it is now; when `merged`, the open request it
    /// joined.
    pub request: MediaRequest,
    /// The change made it a duplicate of another open request, whose
    /// requesters its own requesters joined.
    pub merged: bool,
}

/// Whether an edit that makes a request a duplicate of another open one
/// folds it into that one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Merging {
    IntoDuplicate,
    /// It's being widened to take another ask in: it stays itself.
    Never,
}

/// What an edit came to.
pub(super) enum Edited {
    Unchanged,
    Changed,
    /// Its people joined this open request.
    Merged(Box<MediaRequest>),
}

/// Forget what a service had of `r`, before it's handed over afresh.
pub(super) fn clear_upstream(r: &mut MediaRequest) {
    r.upstream_ref = None;
    r.upstream_url = None;
    r.upstream_state = None;
    r.monitored = false;
    r.progress = None;
    r.downloads.clear();
}

fn route_of(r: &MediaRequest) -> Option<(String, String)> {
    r.plugin_id.clone().zip(r.connection_id.clone())
}

/// Whether `after` asks for a season `before` didn't.
fn seasons_added(before: &[u32], after: &[u32]) -> bool {
    !before.is_empty() && (after.is_empty() || after.iter().any(|s| !before.contains(s)))
}

/// Whether `before` asked for a season `after` doesn't.
fn seasons_removed(before: &[u32], after: &[u32]) -> bool {
    !after.is_empty() && (before.is_empty() || before.iter().any(|s| !after.contains(s)))
}

fn quality_label(quality: RequestQuality) -> String {
    match quality {
        RequestQuality::Standard => "Standard".into(),
        RequestQuality::Uhd => "4K".into(),
    }
}

fn seasons_label(seasons: &[u32]) -> String {
    match seasons {
        [] => "All seasons".into(),
        [one] => format!("Season {one}"),
        many => format!(
            "Seasons {}",
            many.iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn field_label(change: &RequestFieldChange) -> &str {
    match change.field {
        RequestField::Quality => "Quality",
        RequestField::Seasons => "Seasons",
        RequestField::MonitorFuture => "Future seasons",
        RequestField::Service => "Service",
        RequestField::SearchNow => "Search at once",
        RequestField::Option => change
            .label
            .as_deref()
            .or(change.key.as_deref())
            .unwrap_or("Option"),
    }
}

/// Every change, for the audit trail's detail and plugins:
/// `Quality: Standard → 4K · Quality profile: default → Ultra-HD`.
pub(super) fn summary(changes: &[RequestFieldChange]) -> String {
    changes
        .iter()
        .map(|c| {
            format!(
                "{}: {} → {}",
                field_label(c),
                c.from.as_deref().unwrap_or("default"),
                c.to.as_deref().unwrap_or("default")
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What a requester is told changed: what they asked for, in their terms
/// (`4K instead of Standard`), never how it's fetched.
fn viewer_summary(changes: &[RequestFieldChange]) -> Option<String> {
    let parts: Vec<String> = changes
        .iter()
        .filter(|c| c.field.is_viewers())
        .map(|c| match c.field {
            RequestField::MonitorFuture if c.to.as_deref() == Some("On") => {
                "Seasons still to come too".to_string()
            }
            RequestField::MonitorFuture => "Not seasons still to come".to_string(),
            _ => format!(
                "{} instead of {}",
                c.to.as_deref().unwrap_or("default"),
                c.from.as_deref().unwrap_or("default")
            ),
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join(" · "))
}

impl RequestService {
    /// Change any request, in any status, as an administrator. A pending
    /// request changes and still waits for approval; one a service has is
    /// changed there now, or withdrawn from it and handed to another; a
    /// rejected or cancelled one changes and stays closed until approved.
    /// Seasons dropped are unmonitored; seasons added, or 4K asked of an
    /// available request, send it back through acquisition. Quotas aren't
    /// charged again. A change that makes it a duplicate of another open
    /// request (same title and quality, covering what it asks for) closes
    /// it, and its requesters join that request instead.
    ///
    /// # Errors
    /// [`RequestError::NotFound`]; [`RequestError::InvalidInput`] for a
    /// change that can't be made (seasons of a film, a service that isn't
    /// set up) or that its service refuses, in which case nothing changes.
    pub async fn update(
        &self,
        admin: &User,
        id: noflex_core::MediaRequestId,
        changes: RequestChanges,
        note: Option<String>,
    ) -> Result<RequestUpdate, RequestError> {
        let _held = self.locks.hold(id).await;
        let mut r = self.get(id).await?;
        Ok(
            match self
                .edit_locked(admin, &mut r, changes, note, Merging::IntoDuplicate)
                .await?
            {
                Edited::Merged(into) => RequestUpdate {
                    request: *into,
                    merged: true,
                },
                Edited::Changed | Edited::Unchanged => RequestUpdate {
                    request: r,
                    merged: false,
                },
            },
        )
    }

    /// [`Self::update`], with `r`'s lock held.
    pub(super) async fn edit_locked(
        &self,
        admin: &User,
        r: &mut MediaRequest,
        changes: RequestChanges,
        note: Option<String>,
        merging: Merging,
    ) -> Result<Edited, RequestError> {
        let note = note
            .map(|n| n.trim().chars().take(1000).collect::<String>())
            .filter(|n| !n.is_empty());
        let before = r.clone();
        let mut next = r.clone();

        // What it asks for.
        if let Some(quality) = changes.quality {
            next.quality = quality;
        }
        if let Some(mut seasons) = changes.seasons {
            if next.kind == WorkKind::Movie && !seasons.is_empty() {
                return Err(RequestError::InvalidInput("A film has no seasons".into()));
            }
            seasons.sort_unstable();
            seasons.dedup();
            next.seasons = seasons;
        }
        if let Some(mut episodes) = changes.episodes {
            if next.kind == WorkKind::Movie && !episodes.is_empty() {
                return Err(RequestError::InvalidInput("A film has no episodes".into()));
            }
            episodes.sort_unstable_by_key(|e| (e.season, e.episode));
            episodes.dedup();
            next.episodes = episodes;
        }
        if let Some(future) = changes.monitor_future {
            next.monitor_future = future;
        }

        // Where it goes. `Some(None)` leaves it to the routes.
        let current = route_of(&before);
        let wanted = match changes.target {
            Some(RequestTarget::Connection {
                plugin_id,
                connection_id,
            }) => {
                self.check_connection(&plugin_id, &connection_id).await?;
                Some(Some((plugin_id, connection_id)))
            }
            Some(RequestTarget::Automatic) => Some(None),
            None if next.quality != before.quality => Some(None),
            None => None,
        };
        let moves = wanted
            .as_ref()
            .is_some_and(|w| w.is_none() || *w != current);
        match changes.options {
            Some(options) => next.options = options,
            None if moves => {
                next.options = RequestOptions {
                    values: Vec::new(),
                    ..next.options.clone()
                };
            }
            None => {}
        }
        if let Some(target) = wanted {
            (next.plugin_id, next.connection_id) = target.unzip();
        }

        let asks_differently = next.quality != before.quality
            || next.seasons != before.seasons
            || next.episodes != before.episodes
            || next.monitor_future != before.monitor_future;
        let upgraded =
            before.quality == RequestQuality::Standard && next.quality == RequestQuality::Uhd;
        let reopens = before.status == RequestStatus::Available
            && (upgraded || seasons_added(&before.seasons, &next.seasons));
        let open_after = !before.status.is_final() || reopens;
        if open_after
            && merging == Merging::IntoDuplicate
            && (next.quality != before.quality
                || next.seasons != before.seasons
                || next.episodes != before.episodes)
            && let Some(into) = self
                .merge_if_duplicate(admin, r, Some(&next), note.as_deref())
                .await?
        {
            return Ok(Edited::Merged(Box::new(into)));
        }

        let from = before.status;
        let mut woken = false;
        match from {
            // Closed: it keeps the change until an administrator approves it.
            RequestStatus::Rejected | RequestStatus::Cancelled => {}
            RequestStatus::Pending if before.origin == RequestOrigin::Upstream => {
                // It's the service's own request, waiting there too, unless
                // that service is gone: then it's NoFlex's alone.
                let stays = route_of(&next) == current && next.quality == before.quality;
                if !self.serves(&before).await {
                    next.origin = RequestOrigin::Noflex;
                    clear_upstream(&mut next);
                    if route_of(&next) == current {
                        (next.plugin_id, next.connection_id) = (None, None);
                    }
                } else if !stays {
                    // Seerr's edit can't change its quality or service:
                    // NoFlex takes it over, to hand over once approved.
                    self.withdraw(&before).await.map_err(|e| {
                        RequestError::InvalidInput(format!("The service didn’t let it go: {e}"))
                    })?;
                    next.origin = RequestOrigin::Noflex;
                    clear_upstream(&mut next);
                } else if asks_differently || next.options != before.options {
                    let status = self.change_upstream(&before, &next).await?;
                    if !status.upstream_ref.is_empty() {
                        next.upstream_ref = Some(status.upstream_ref);
                    }
                }
            }
            RequestStatus::Pending => {}
            RequestStatus::Approved => {
                next.next_sync_at = Some(now());
                woken = true;
            }
            _ => {
                // A service that's gone has nothing of it any more.
                let handed = before.upstream_ref.is_some()
                    && current.is_some()
                    && self.serves(&before).await;
                if from == RequestStatus::Available && !reopens {
                    // Nothing more to fetch: the service hears only what it
                    // stops watching for.
                    let tells = handed
                        && route_of(&next) == current
                        && next.quality == before.quality
                        && (seasons_removed(&before.seasons, &next.seasons)
                            || next.monitor_future != before.monitor_future
                            || next.options != before.options);
                    if tells {
                        let status = self.change_upstream(&before, &next).await?;
                        if !status.upstream_ref.is_empty() {
                            next.upstream_ref = Some(status.upstream_ref);
                        }
                    }
                } else if !handed {
                    // It never reached a service: hand it over with the change.
                    next.status = RequestStatus::Approved;
                    next.attempts = 0;
                    next.message = None;
                    next.next_sync_at = Some(now());
                    woken = true;
                } else {
                    if route_of(&next).is_none() {
                        let (plugin, connection, options) =
                            self.route_for(&next).await.ok_or_else(|| {
                                RequestError::InvalidInput(
                                    "No acquisition service takes it as changed; set one up or \
                                     choose one"
                                        .into(),
                                )
                            })?;
                        next.plugin_id = Some(plugin);
                        next.connection_id = Some(connection);
                        next.options = options;
                    }
                    if route_of(&next) == current {
                        if asks_differently || next.options != before.options || reopens {
                            let status = self.change_upstream(&before, &next).await?;
                            if reopens {
                                next.status = RequestStatus::Submitted;
                            }
                            self.apply_status(&mut next, &status);
                            next.attempts = 0;
                            next.last_synced_at = Some(now());
                            next.next_sync_at = Some(now());
                        }
                    } else {
                        // Withdrawn from the old service as cancelling does,
                        // then handed to the new one.
                        if let Err(error) = self.withdraw(&before).await {
                            tracing::debug!(request = %before.id, %error,
                                "requests: the old service didn't stop");
                        }
                        next.origin = RequestOrigin::Noflex;
                        clear_upstream(&mut next);
                        next.status = RequestStatus::Approved;
                        next.attempts = 0;
                        next.message = None;
                        next.next_sync_at = Some(now());
                        woken = true;
                    }
                }
            }
        }

        let changes = self.field_changes(&before, &next).await;
        if changes.is_empty() && note.is_none() {
            return Ok(Edited::Unchanged);
        }
        if note.is_some() {
            next.decision_note.clone_from(&note);
        }
        next.updated_at = now();
        *r = next;
        self.storage.upsert_media_request(r).await?;
        let detail = (!changes.is_empty()).then(|| summary(&changes));
        let told = viewer_summary(&changes);
        self.record(
            r,
            Some(admin.id),
            "edited",
            Some(from),
            Some(r.status),
            detail,
            changes,
        )
        .await;
        if told.is_some() || note.is_some() {
            let body = [told, note].into_iter().flatten().collect::<Vec<_>>();
            self.notify_requesters(r, NotificationKind::RequestChanged, Some(body.join("\n")))
                .await;
        }
        if woken {
            self.wake.notify_one();
        }
        self.changed(r.id);
        Ok(Edited::Changed)
    }

    /// When `wanted` (what `r` would ask for; `r` itself when `None`)
    /// duplicates another open request, hand `r`'s requester and watchers
    /// to it and close `r`; returns the request they joined. An available
    /// request stays available: what it fetched is still in the library.
    pub(super) async fn merge_if_duplicate(
        &self,
        admin: &User,
        r: &mut MediaRequest,
        wanted: Option<&MediaRequest>,
        note: Option<&str>,
    ) -> Result<Option<MediaRequest>, RequestError> {
        let wanted = wanted.cloned().unwrap_or_else(|| r.clone());
        let ids = identity(Some(self.vocabulary()), &r.external_ids);
        let open = self.storage.open_media_requests(r.kind, &ids).await?;
        let Some(into) = open.into_iter().find(|o| {
            o.id != r.id
                && o.quality == wanted.quality
                && covers(o, &wanted.seasons, &wanted.episodes)
        }) else {
            return Ok(None);
        };
        self.merge_into(admin, r, &into, note).await.map(Some)
    }

    /// Hand `r`'s requester and watchers to the open request `into` and
    /// close `r`; returns `into` as it is now.
    async fn merge_into(
        &self,
        admin: &User,
        r: &mut MediaRequest,
        into: &MediaRequest,
        note: Option<&str>,
    ) -> Result<MediaRequest, RequestError> {
        let mut people: Vec<UserId> = r.requested_by.into_iter().collect();
        people.extend(self.storage.request_watchers(r.id).await?);
        for user in &people {
            if into.requested_by != Some(*user)
                && self.storage.add_request_watcher(into.id, *user).await?
            {
                self.event(into, Some(*user), "joined", None, None).await;
            }
        }
        let from = r.status;
        let detail = format!(
            "Joined the open {} request for it",
            quality_label(into.quality)
        );
        if !from.is_final() {
            // The request they joined fetches it; this one's service stops,
            // unless it's the same service, which that request still uses.
            if route_of(r) != route_of(into)
                && let Err(error) = self.withdraw(r).await
            {
                r.message = Some(format!("The service didn’t stop: {error}"));
            }
            r.status = RequestStatus::Cancelled;
            r.next_sync_at = None;
            if let Some(note) = note {
                r.decision_note = Some(note.to_string());
            }
            r.updated_at = now();
            self.storage.upsert_media_request(r).await?;
        }
        self.record(
            r,
            Some(admin.id),
            "merged",
            Some(from),
            Some(r.status),
            Some(detail.clone()),
            Vec::new(),
        )
        .await;
        let body = [Some(detail), note.map(str::to_string)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("\n");
        for user in people {
            self.notify(
                user,
                r,
                NotificationKind::RequestChanged,
                Some(body.clone()),
            )
            .await;
        }
        self.changed(r.id);
        self.changed(into.id);
        self.get(into.id).await
    }

    /// Grow the open request `id` to also ask for `ask`, as `actor` asks
    /// it, and have `requester` follow it: one request fetches what both
    /// want rather than two fetching the same title. It's changed as an
    /// administrator's edit would change it (its service told, the change
    /// recorded, its requesters told what they now get), and never folded
    /// into another request on the way. `None` when it closed meanwhile.
    ///
    /// # Errors
    /// As [`Self::update`], when its service refuses the change; then
    /// nothing changes.
    pub(super) async fn widen(
        &self,
        actor: &User,
        requester: &User,
        id: noflex_core::MediaRequestId,
        ask: &Ask,
    ) -> Result<Option<MediaRequest>, RequestError> {
        let _held = self.locks.hold(id).await;
        let mut r = self.get(id).await?;
        if r.status.is_final() {
            return Ok(None);
        }
        if !has_all(&r, ask) {
            let wanted = union(&r, ask);
            let changes = RequestChanges {
                seasons: Some(wanted.seasons),
                episodes: Some(wanted.episodes),
                monitor_future: Some(wanted.monitor_future),
                ..Default::default()
            };
            self.edit_locked(actor, &mut r, changes, None, Merging::Never)
                .await?;
        }
        if r.requested_by != Some(requester.id)
            && self.storage.add_request_watcher(r.id, requester.id).await?
        {
            self.event(&r, Some(requester.id), "joined", None, None)
                .await;
        }
        Ok(Some(r))
    }

    /// Fold `r`, a pending request an administrator is approving, into the
    /// open request already fetching the same title at the same quality,
    /// widened to what `r` asks for too: approving it is the fresh
    /// approval what's added needs. Its requester and watchers join that
    /// request and `r` closes, so two acquisitions of one title never run
    /// side by side. `None` when nothing else fetches it.
    pub(super) async fn fold_into_open(
        &self,
        admin: &User,
        r: &mut MediaRequest,
        note: Option<&str>,
    ) -> Result<Option<MediaRequest>, RequestError> {
        let ids = identity(Some(self.vocabulary()), &r.external_ids);
        let open = self.storage.open_media_requests(r.kind, &ids).await?;
        let Some(target) = open
            .into_iter()
            .filter(|o| {
                o.id != r.id && o.quality == r.quality && o.status != RequestStatus::Pending
            })
            .min_by_key(|o| o.created_at)
        else {
            return Ok(None);
        };
        let ask = Ask {
            seasons: r.seasons.clone(),
            episodes: r.episodes.clone(),
            monitor_future: r.monitor_future,
        };
        let into = {
            let _held = self.locks.hold(target.id).await;
            let mut into = self.get(target.id).await?;
            if into.status.is_final() {
                return Ok(None);
            }
            if !has_all(&into, &ask) {
                let wanted = union(&into, &ask);
                let changes = RequestChanges {
                    seasons: Some(wanted.seasons),
                    episodes: Some(wanted.episodes),
                    monitor_future: Some(wanted.monitor_future),
                    ..Default::default()
                };
                self.edit_locked(admin, &mut into, changes, None, Merging::Never)
                    .await?;
            }
            into
        };
        self.merge_into(admin, r, &into, note).await.map(Some)
    }

    /// Refuse a target that isn't one of a loaded acquisition plugin's
    /// connections.
    async fn check_connection(&self, plugin: &str, connection: &str) -> Result<(), RequestError> {
        let registry = self.metadata.registry();
        let missing = || RequestError::InvalidInput("That service isn’t set up".into());
        let loaded = registry
            .get_plugin(&PluginId(plugin.to_string()))
            .filter(|p| p.exports(HookKind::Acquisition))
            .ok_or_else(missing)?;
        let connections = registry
            .connections(&loaded.manifest)
            .await
            .map_err(|_| missing())?;
        if connections.iter().any(|c| c.id == connection) {
            Ok(())
        } else {
            Err(missing())
        }
    }

    /// Stop `r`'s service acquiring it, as cancelling does: never deletes.
    /// A service that's gone has nothing to stop.
    async fn withdraw(&self, r: &MediaRequest) -> Result<(), ProviderError> {
        if !self.serves(r).await {
            return Ok(());
        }
        match (&r.plugin_id, &r.connection_id, &r.upstream_ref) {
            (Some(plugin), Some(connection), Some(_)) => self
                .call(plugin, connection, AcquisitionOp::Cancel(status_query(r)))
                .await
                .map(|_| ()),
            _ => Ok(()),
        }
    }

    /// Have `before`'s service change it, in place, to what `after` asks.
    async fn change_upstream(
        &self,
        before: &MediaRequest,
        after: &MediaRequest,
    ) -> Result<acq::AcquisitionStatus, RequestError> {
        let (Some((plugin, connection)), Some(_)) = (route_of(before), &before.upstream_ref) else {
            return Err(RequestError::InvalidInput(
                "The request has no service".into(),
            ));
        };
        let change = acq::AcquisitionChange {
            previous: status_query(before),
            previous_options: acquisition_options(before, &before.options),
            submission: self.submission(after, &after.options).await,
        };
        match self
            .call(
                &plugin,
                &connection,
                AcquisitionOp::Update(Box::new(change)),
            )
            .await
        {
            Ok(AcquisitionAnswer::Status(status)) => Ok(status),
            Ok(_) => Err(RequestError::InvalidInput(
                "The service answered something unexpected".into(),
            )),
            Err(e) => Err(RequestError::InvalidInput(format!(
                "The service refused the change: {e}"
            ))),
        }
    }

    /// What differs between `before` and `after`, field by field, named as
    /// an administrator reads them.
    async fn field_changes(
        &self,
        before: &MediaRequest,
        after: &MediaRequest,
    ) -> Vec<RequestFieldChange> {
        let mut out = Vec::new();
        let mut push = |field, from: Option<String>, to: Option<String>| {
            if from != to {
                out.push(RequestFieldChange {
                    field,
                    key: None,
                    label: None,
                    from,
                    to,
                });
            }
        };
        push(
            RequestField::Quality,
            Some(quality_label(before.quality)),
            Some(quality_label(after.quality)),
        );
        if after.kind == WorkKind::Series {
            push(
                RequestField::Seasons,
                Some(seasons_label(&before.seasons)),
                Some(seasons_label(&after.seasons)),
            );
            let on = |b: bool| Some(if b { "On" } else { "Off" }.to_string());
            push(
                RequestField::MonitorFuture,
                on(before.monitor_future),
                on(after.monitor_future),
            );
        }
        let (old, new) = (route_of(before), route_of(after));
        if old != new {
            let from = self.connection_label(old.as_ref()).await;
            let to = self.connection_label(new.as_ref()).await;
            push(RequestField::Service, from, to);
        }
        let yes_no = |b: Option<bool>| b.map(|b| if b { "Yes" } else { "No" }.to_string());
        push(
            RequestField::SearchNow,
            yes_no(before.options.search_now),
            yes_no(after.options.search_now),
        );
        let mut keys: Vec<&str> = before
            .options
            .values
            .iter()
            .chain(&after.options.values)
            .map(|v| v.key.as_str())
            .collect();
        keys.sort_unstable();
        keys.dedup();
        for key in keys {
            let (b, a) = (before.options.get(key), after.options.get(key));
            if b == a {
                continue;
            }
            let (from_label, from) = self.option_text(old.as_ref(), key, b).await;
            let (to_label, to) = self.option_text(new.as_ref(), key, a).await;
            if from != to {
                out.push(RequestFieldChange {
                    field: RequestField::Option,
                    key: Some(key.to_string()),
                    label: to_label.or(from_label),
                    from,
                    to,
                });
            }
        }
        out
    }

    /// A connection's name, as its plugin's settings call it.
    async fn connection_label(&self, route: Option<&(String, String)>) -> Option<String> {
        let (plugin, connection) = route?;
        let registry = self.metadata.registry();
        let loaded = registry.get_plugin(&PluginId(plugin.clone()));
        let name = match &loaded {
            Some(loaded) => registry
                .connections(&loaded.manifest)
                .await
                .ok()
                .and_then(|list| list.into_iter().find(|c| &c.id == connection))
                .map(|c| c.name),
            None => None,
        };
        Some(name.unwrap_or_else(|| connection.clone()))
    }

    /// `r`'s chosen options as its connection names them, for showing: each
    /// key's label and its values' labels, or the key and values themselves
    /// where the connection can't say (it's gone, or doesn't answer).
    pub async fn chosen_options(&self, r: &MediaRequest) -> Vec<ChosenOption> {
        let route = route_of(r);
        let fields = match &route {
            Some((plugin, connection)) => self
                .describe(plugin, connection, false)
                .await
                .map(|info| info.options)
                .unwrap_or_default(),
            None => Vec::new(),
        };
        r.options
            .values
            .iter()
            .filter(|v| !v.values.is_empty())
            .map(|v| {
                let field = fields.iter().find(|f| f.key == v.key);
                ChosenOption {
                    key: v.key.clone(),
                    label: field.map_or_else(|| v.key.clone(), |f| f.label.clone()),
                    values: v.values.clone(),
                    labels: v
                        .values
                        .iter()
                        .map(|value| {
                            field
                                .and_then(|f| f.choices.iter().find(|c| &c.value == value))
                                .map_or_else(|| value.clone(), |c| c.label.clone())
                        })
                        .collect(),
                }
            })
            .collect()
    }

    /// What a connection calls its option `key`, and `values` of it as it
    /// names them (its values themselves where it can't say), joined.
    async fn option_text(
        &self,
        route: Option<&(String, String)>,
        key: &str,
        values: Option<&[String]>,
    ) -> (Option<String>, Option<String>) {
        let field = match route {
            Some((plugin, connection)) => self
                .describe(plugin, connection, false)
                .await
                .ok()
                .and_then(|info| info.options.into_iter().find(|f| f.key == key)),
            None => None,
        };
        let text = values.filter(|v| !v.is_empty()).map(|values| {
            values
                .iter()
                .map(|value| {
                    field
                        .as_ref()
                        .and_then(|f| f.choices.iter().find(|c| &c.value == value))
                        .map_or_else(|| value.clone(), |c| c.label.clone())
                })
                .collect::<Vec<_>>()
                .join(", ")
        });
        (field.map(|f| f.label), text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requesters_hear_what_they_asked_for_not_how_its_fetched() {
        let change = |field, from: Option<&str>, to: &str| RequestFieldChange {
            field,
            key: None,
            label: None,
            from: from.map(str::to_string),
            to: Some(to.to_string()),
        };
        let changes = vec![
            change(RequestField::Quality, Some("Standard"), "4K"),
            RequestFieldChange {
                key: Some("profile".into()),
                label: Some("Profile".into()),
                ..change(RequestField::Option, None, "Ultra-HD")
            },
            change(RequestField::MonitorFuture, Some("Off"), "On"),
        ];
        assert_eq!(
            viewer_summary(&changes).as_deref(),
            Some("4K instead of Standard · Seasons still to come too")
        );
        assert_eq!(
            summary(&changes),
            "Quality: Standard → 4K · Profile: default → Ultra-HD · Future seasons: Off → On"
        );
        assert_eq!(viewer_summary(&changes[1..2]), None);
    }

    #[test]
    fn seasons_added_and_removed() {
        assert!(seasons_added(&[1], &[1, 2]));
        assert!(seasons_added(&[1], &[]), "the whole series adds the rest");
        assert!(!seasons_added(&[], &[1]));
        assert!(!seasons_added(&[1, 2], &[1]));
        assert!(seasons_removed(&[1, 2], &[1]));
        assert!(
            seasons_removed(&[], &[1]),
            "narrowing the whole series removes"
        );
        assert!(!seasons_removed(&[1], &[1, 2]));
        assert!(!seasons_removed(&[1], &[]));
        assert_eq!(seasons_label(&[]), "All seasons");
        assert_eq!(seasons_label(&[2]), "Season 2");
        assert_eq!(seasons_label(&[1, 3]), "Seasons 1, 3");
    }
}
