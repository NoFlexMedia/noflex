// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{Arc, RwLock},
};

use noflex_core::{
    MediaFileId, UserId, WorkId, WorkKind,
    events::{
        AnalysisFeature, BackgroundEventTask, DomainEvent, DomainEventBus, EventChange,
        ReportAction, ReportChange, RequestAction, RequestChange,
    },
};
use tokio::{sync::broadcast::error::RecvError, task::JoinHandle};

use crate::{
    GrantSet, HookKind, LoadedPlugin, PluginGrants, PluginId, PluginRegistry,
    bindings::event_consumer::noflex::plugin::types as wit,
    durable_events::DurableSubscriptions,
    events::{BUILTIN_VERSION, MAX_CUSTOM_BYTES, PendingEvent, custom_namespace, envelope},
    scrobbler::{Occurrence, work_kind_to_wit},
};

/// Subscribe a registry to a transient domain bus. The caller owns the loop's
/// handle; use [`PluginRegistry::with_event_bus`] to tie it to the registry.
pub fn spawn(bus: &DomainEventBus, registry: Arc<PluginRegistry>) -> JoinHandle<()> {
    spawn_on(
        bus,
        registry.plugins_handle(),
        Arc::clone(registry.grants()),
        registry.durable_subscriptions(),
    )
}

/// Share the bus without keeping the registry alive.
pub(crate) fn spawn_on(
    bus: &DomainEventBus,
    plugins: Arc<RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>>,
    grants: Arc<PluginGrants>,
    durable: Arc<DurableSubscriptions>,
) -> JoinHandle<()> {
    let mut rx = bus.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    forget_removed(&grants, &event);
                    dispatch(&plugins, &grants.current(), &durable, event);
                }
                Err(RecvError::Lagged(missed)) => {
                    tracing::warn!(missed, "domain event dispatcher lagged; events dropped");
                }
                Err(RecvError::Closed) => break,
            }
        }
    })
}

/// Storage dropped the grants naming a removed user or library; read them
/// back so the set in force stops naming it too.
fn forget_removed(grants: &Arc<PluginGrants>, event: &DomainEvent) {
    if matches!(
        event,
        DomainEvent::UserChanged {
            change: EventChange::Removed,
            ..
        } | DomainEvent::LibraryChanged {
            change: EventChange::Removed,
            ..
        }
    ) {
        let grants = Arc::clone(grants);
        tokio::spawn(async move {
            if let Err(error) = grants.reload().await {
                tracing::warn!(%error, "plugin grants: reading them back failed");
            }
        });
    }
}

fn dispatch(
    plugins: &RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>,
    grants: &GrantSet,
    durable: &DurableSubscriptions,
    event: DomainEvent,
) {
    durable.wake(&event);
    let guard = plugins.read().expect("registry lock poisoned");
    let subscribers = |topic, version| {
        guard.values().filter(move |plugin| {
            plugin.exports(HookKind::EventConsumer)
                && plugin.manifest.receives_event(topic, version)
                && !durable.contains(grants, &plugin.id, topic)
        })
    };
    let (topic, version, audience) = match &event {
        DomainEvent::Custom(custom)
            if custom_namespace(&custom.topic).is_some()
                && custom.version != 0
                && custom.payload.len() <= MAX_CUSTOM_BYTES =>
        {
            (
                Cow::Owned(custom.topic.clone()),
                custom.version,
                Some(Arc::clone(&custom.subscribers)),
            )
        }
        DomainEvent::Custom(_) => return,
        _ => (Cow::Borrowed(event.kind_str()), BUILTIN_VERSION, None),
    };
    let mut direct = subscribers(topic.as_ref(), version)
        .filter(|plugin| {
            audience.as_ref().is_none_or(|ids| {
                matches!(ids.as_ref(), [public] if public == "*") || ids.contains(&plugin.id.0)
            })
        })
        .peekable();
    let mut scrobble = subscribers("scrobble", BUILTIN_VERSION).peekable();
    if direct.peek().is_none() && scrobble.peek().is_none() {
        return;
    }

    let id = match &event {
        DomainEvent::MediaFileChanged { id, .. } | DomainEvent::ScanCompleted { id, .. } => id.0,
        _ => uuid::Uuid::now_v7(),
    };
    if scrobble.peek().is_some()
        && let Some(occurrence) = Occurrence::from_event(&event)
    {
        let pending = Arc::new(PendingEvent::Scrobble {
            id,
            occurrence,
            enriched: tokio::sync::OnceCell::new(),
        });
        for plugin in scrobble {
            plugin.queue_event(Arc::clone(&pending));
        }
    }
    if direct.peek().is_some()
        && let Some(event) = to_envelope(id, event, version)
        && let Some(scope) = DirectScope::of(&event)
    {
        let known_scope = event.scope.clone();
        let pending = Arc::new(PendingEvent::Direct {
            topic: topic.to_string(),
            event,
            work_scope: tokio::sync::OnceCell::new(),
        });
        for plugin in direct.filter(|plugin| {
            scope.allows(grants, &plugin.id, &topic)
                && plugin
                    .manifest
                    .event_subscriptions
                    .iter()
                    .find(|filter| filter.matches_topic(&topic, version))
                    .is_none_or(|filter| filter.accepts_known_scope(&known_scope))
        }) {
            plugin.queue_event(Arc::clone(&pending));
        }
    }
}

enum DirectScope {
    Unbound,
    User(UserId),
    /// About a user's own doing, but with no account here to name (a
    /// request someone made in Seerr itself): only a grant for everyone
    /// covers it.
    NoUser,
}

impl DirectScope {
    fn of(event: &wit::EventEnvelope) -> Option<Self> {
        match &event.scope.user {
            Some(user) => user.parse().ok().map(UserId::from_uuid).map(Self::User),
            None if matches!(
                &event.payload,
                wit::EventPayload::WorkAdded(_)
                    | wit::EventPayload::LibraryChanged(_)
                    | wit::EventPayload::ServerStarted
                    | wit::EventPayload::BackgroundCompleted(_)
                    | wit::EventPayload::PluginLoaded(_)
                    | wit::EventPayload::PluginUnloaded(_)
                    | wit::EventPayload::MediaFileChanged(_)
                    | wit::EventPayload::WorkMetadataChanged
                    | wit::EventPayload::AnalysisCompleted(_)
                    | wit::EventPayload::ScanStarted
                    | wit::EventPayload::ScanCompleted(_)
                    | wit::EventPayload::Custom(_)
            ) =>
            {
                Some(Self::Unbound)
            }
            None if matches!(
                &event.payload,
                wit::EventPayload::RequestChanged(_) | wit::EventPayload::ReportChanged(_)
            ) =>
            {
                Some(Self::NoUser)
            }
            None => None,
        }
    }

    fn allows(&self, grants: &GrantSet, plugin: &PluginId, topic: &str) -> bool {
        match self {
            Self::Unbound => true,
            Self::User(user) => grants.user_event_allowed(&plugin.0, topic, *user),
            Self::NoUser => grants.user_event_for_everyone(&plugin.0, topic),
        }
    }
}

fn to_envelope(id: uuid::Uuid, event: DomainEvent, version: u32) -> Option<wit::EventEnvelope> {
    use wit::EventPayload as P;

    let mut scope = wit::EventScope {
        library: None,
        user: None,
        work: None,
        media_file: None,
        kind: None,
    };
    let payload = match event {
        DomainEvent::WorkAdded {
            work,
            library,
            title,
        } => {
            scope.library = Some(library.to_string());
            scope.work = Some(work.to_string());
            P::WorkAdded(wit::WorkAddedEvent {
                work: work.to_string(),
                title,
            })
        }
        DomainEvent::WorkPlayed { user, work, title } => {
            scope.user = Some(user.to_string());
            scope.work = Some(work.to_string());
            P::WorkPlayed(wit::WorkPlayedEvent {
                user: user.to_string(),
                work: work.to_string(),
                title,
            })
        }
        DomainEvent::ProgressAtStop {
            user,
            work,
            title,
            position_ms,
        } => {
            scope.user = Some(user.to_string());
            scope.work = Some(work.to_string());
            P::ProgressAtStop(wit::ProgressEvent {
                user: user.to_string(),
                work: work.to_string(),
                title,
                position_ms,
            })
        }
        DomainEvent::Favorite {
            user,
            work,
            title,
            favorite,
        } => {
            scope.user = Some(user.to_string());
            scope.work = Some(work.to_string());
            P::Favorite(wit::FavoriteEvent {
                user: user.to_string(),
                work: work.to_string(),
                title,
                favorite,
            })
        }
        DomainEvent::PlaybackStarted {
            user,
            work,
            title,
            media_file,
        } => P::PlaybackStarted(playback_event(&mut scope, user, work, title, media_file)),
        DomainEvent::PlaybackStopped {
            user,
            work,
            title,
            media_file,
        } => P::PlaybackStopped(playback_event(&mut scope, user, work, title, media_file)),
        DomainEvent::PlaybackPaused {
            user,
            work,
            title,
            media_file,
            position_ms,
        } => P::PlaybackPaused(wit::PlaybackTransitionEvent {
            playback: playback_event(&mut scope, user, work, title, media_file),
            position_ms,
        }),
        DomainEvent::PlaybackResumed {
            user,
            work,
            title,
            media_file,
            position_ms,
        } => P::PlaybackResumed(wit::PlaybackTransitionEvent {
            playback: playback_event(&mut scope, user, work, title, media_file),
            position_ms,
        }),
        DomainEvent::LibraryChanged { library, change } => {
            scope.library = Some(library.to_string());
            P::LibraryChanged(change_to_wit(change))
        }
        DomainEvent::ServerStarted => P::ServerStarted,
        DomainEvent::BackgroundCompleted { task, done, failed } => {
            P::BackgroundCompleted(wit::BackgroundCompletedEvent {
                task: match task {
                    BackgroundEventTask::Metadata => wit::BackgroundEventTask::Metadata,
                    BackgroundEventTask::EpisodeThumbnails => {
                        wit::BackgroundEventTask::EpisodeThumbnails
                    }
                    BackgroundEventTask::MovieArt => wit::BackgroundEventTask::MovieArt,
                    BackgroundEventTask::Trickplay => wit::BackgroundEventTask::Trickplay,
                    BackgroundEventTask::Segments => wit::BackgroundEventTask::Segments,
                    BackgroundEventTask::MediaAnalysis => wit::BackgroundEventTask::MediaAnalysis,
                },
                done,
                failed,
            })
        }
        DomainEvent::TranscodeAttempted {
            user,
            library,
            work,
            media_file,
            kind,
            started,
        } => {
            if kind == WorkKind::Photo {
                return None;
            }
            scope.user = Some(user.to_string());
            scope.library = Some(library.to_string());
            scope.work = Some(work.to_string());
            scope.media_file = Some(media_file.to_string());
            scope.kind = Some(work_kind_to_wit(kind));
            P::TranscodeAttempted(started)
        }
        DomainEvent::PluginLoaded { plugin } => P::PluginLoaded(plugin),
        DomainEvent::PluginUnloaded { plugin } => P::PluginUnloaded(plugin),
        DomainEvent::UserChanged { user, change } => {
            scope.user = Some(user.to_string());
            P::UserChanged(change_to_wit(change))
        }
        DomainEvent::UserLoggedIn { user } => {
            scope.user = Some(user.to_string());
            P::UserLoggedIn
        }
        DomainEvent::MediaFileChanged {
            library,
            media_file,
            work,
            kind,
            change,
            ..
        } => {
            if kind == Some(WorkKind::Photo) {
                return None;
            }
            scope.library = Some(library.to_string());
            scope.media_file = Some(media_file.to_string());
            scope.work = work.map(|work| work.to_string());
            scope.kind = kind.map(work_kind_to_wit);
            P::MediaFileChanged(change_to_wit(change))
        }
        DomainEvent::WorkMetadataChanged {
            library,
            work,
            kind,
        }
        | DomainEvent::AnalysisCompleted {
            library,
            work,
            kind,
            ..
        } => {
            if kind == WorkKind::Photo {
                return None;
            }
            scope.library = Some(library.to_string());
            scope.work = Some(work.to_string());
            scope.kind = Some(work_kind_to_wit(kind));
            if let DomainEvent::AnalysisCompleted { feature, .. } = event {
                P::AnalysisCompleted(match feature {
                    AnalysisFeature::Segments => wit::AnalysisFeature::Segments,
                    AnalysisFeature::Trickplay => wit::AnalysisFeature::Trickplay,
                    AnalysisFeature::Embedding => wit::AnalysisFeature::Embedding,
                    AnalysisFeature::MediaAnalysis => wit::AnalysisFeature::MediaAnalysis,
                })
            } else {
                P::WorkMetadataChanged
            }
        }
        DomainEvent::ScanStarted { library, .. } => {
            scope.library = Some(library.to_string());
            P::ScanStarted
        }
        DomainEvent::ScanCompleted {
            library,
            added,
            updated,
            removed,
            added_works,
            updated_works,
            removed_works,
            ..
        } => {
            scope.library = Some(library.to_string());
            let ids = |works: Vec<WorkId>| works.into_iter().map(|work| work.to_string()).collect();
            P::ScanCompleted(wit::ScanCompletedEvent {
                library: library.to_string(),
                added,
                updated,
                removed,
                added_works: ids(added_works),
                updated_works: ids(updated_works),
                removed_works: ids(removed_works),
            })
        }
        DomainEvent::RequestChanged(change) => {
            let change = *change;
            scope.user = change.requester.map(|user| user.to_string());
            scope.work = change.work.map(|work| work.to_string());
            scope.kind = Some(work_kind_to_wit(change.kind));
            P::RequestChanged(request_to_wit(change)?)
        }
        DomainEvent::ReportChanged(change) => {
            let change = *change;
            if change.kind == WorkKind::Photo {
                return None;
            }
            scope.user = change.reporter.map(|user| user.to_string());
            scope.library = Some(change.library.to_string());
            scope.work = Some(change.work.to_string());
            scope.media_file = change.media_file.map(|file| file.to_string());
            scope.kind = Some(work_kind_to_wit(change.kind));
            P::ReportChanged(report_to_wit(change)?)
        }
        DomainEvent::Custom(custom) => P::Custom(wit::CustomEvent {
            topic: custom.topic,
            data: custom.payload.to_vec(),
        }),
        DomainEvent::PluginTagsSet { .. }
        | DomainEvent::PluginCollectionSynced { .. }
        | DomainEvent::UserStateImported { .. }
        | DomainEvent::TrackListened { .. } => return None,
    };
    Some(wit::EventEnvelope {
        version,
        ..envelope(id, scope, payload)
    })
}

/// A request change as the guest's payload; `None` for a status this host
/// doesn't know.
fn request_to_wit(change: RequestChange) -> Option<wit::RequestChangedEvent> {
    use wit::RequestStatus as S;
    let status = match change.status {
        "pending" => S::Pending,
        "approved" => S::Approved,
        "rejected" => S::Rejected,
        "submitted" => S::Submitted,
        "searching" => S::Searching,
        "awaiting_release" => S::AwaitingRelease,
        "queued" => S::Queued,
        "downloading" => S::Downloading,
        "importing" => S::Importing,
        "partially_available" => S::PartiallyAvailable,
        "available" => S::Available,
        "failed" => S::Failed,
        "cancelled" => S::Cancelled,
        _ => return None,
    };
    Some(wit::RequestChangedEvent {
        request: change.request.to_string(),
        action: match change.action {
            RequestAction::Created => wit::RequestAction::Created,
            RequestAction::Joined => wit::RequestAction::Joined,
            RequestAction::Approved => wit::RequestAction::Approved,
            RequestAction::Rejected => wit::RequestAction::Rejected,
            RequestAction::Edited => wit::RequestAction::Edited,
            RequestAction::StatusChanged => wit::RequestAction::StatusChanged,
            RequestAction::PartlyAvailable => wit::RequestAction::PartlyAvailable,
            RequestAction::Available => wit::RequestAction::Available,
            RequestAction::Failed => wit::RequestAction::Failed,
            RequestAction::Cancelled => wit::RequestAction::Cancelled,
            RequestAction::Retried => wit::RequestAction::Retried,
        },
        kind: work_kind_to_wit(change.kind),
        title: change.title,
        year: change.year,
        external_ids: crate::scrobbler::event_ids(&change.external_ids),
        quality_4k: change.quality_4k,
        seasons: change.seasons,
        status,
        actor: change.actor.map(|user| user.to_string()),
        requester: change.requester.map(|user| user.to_string()),
        note: change.note,
        detail: change.detail,
    })
}

/// A report change as the guest's payload; `None` for a category this host
/// doesn't know.
fn report_to_wit(change: ReportChange) -> Option<wit::ReportChangedEvent> {
    use wit::ReportCategory as C;
    let category = match change.category {
        "video" => C::Video,
        "audio" => C::Audio,
        "subtitles" => C::Subtitles,
        "playback" => C::Playback,
        "metadata" => C::Metadata,
        "other" => C::Other,
        _ => return None,
    };
    Some(wit::ReportChangedEvent {
        report: change.report.to_string(),
        action: match change.action {
            ReportAction::Created => wit::ReportAction::Created,
            ReportAction::Joined => wit::ReportAction::Joined,
            ReportAction::Commented => wit::ReportAction::Commented,
            ReportAction::Resolved => wit::ReportAction::Resolved,
            ReportAction::Reopened => wit::ReportAction::Reopened,
        },
        category,
        work: change.work.to_string(),
        edition: change.edition.map(|edition| edition.to_string()),
        media_file: change.media_file.map(|file| file.to_string()),
        title: change.title,
        actor: change.actor.map(|user| user.to_string()),
        reporter: change.reporter.map(|user| user.to_string()),
    })
}

/// Translate a committed domain change to the guest's change discriminator.
pub(crate) fn change_to_wit(change: EventChange) -> wit::EventChange {
    match change {
        EventChange::Added => wit::EventChange::Added,
        EventChange::Updated => wit::EventChange::Updated,
        EventChange::Removed => wit::EventChange::Removed,
    }
}

fn playback_event(
    scope: &mut wit::EventScope,
    user: UserId,
    work: WorkId,
    title: String,
    media_file: MediaFileId,
) -> wit::PlaybackEvent {
    let event = wit::PlaybackEvent {
        user: user.to_string(),
        work: work.to_string(),
        media_file: media_file.to_string(),
        title,
    };
    scope.user = Some(event.user.clone());
    scope.work = Some(event.work.clone());
    scope.media_file = Some(event.media_file.clone());
    event
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn auth_event_requires_a_grant_for_the_subject() {
        let user = UserId::new();
        let event =
            to_envelope(uuid::Uuid::now_v7(), DomainEvent::UserLoggedIn { user }, 1).unwrap();
        let scope = DirectScope::of(&event).unwrap();
        let plugin = PluginId("subscriber".into());
        let grants = PluginGrants::default();
        assert!(!scope.allows(&grants.current(), &plugin, "user-logged-in"));
        let grant = |users| crate::PluginGrant::UserEvents {
            topic: "user-logged-in".into(),
            users: crate::EventAudience::Users(users),
        };
        grants
            .set(&plugin.0, grant(vec![UserId::new()]))
            .await
            .expect("grant");
        assert!(!scope.allows(&grants.current(), &plugin, "user-logged-in"));
        grants
            .set(&plugin.0, grant(vec![user]))
            .await
            .expect("grant");
        assert!(scope.allows(&grants.current(), &plugin, "user-logged-in"));
    }

    #[tokio::test]
    async fn a_request_without_an_account_reaches_only_grants_for_everyone() {
        let change = |requester| {
            DomainEvent::RequestChanged(Box::new(RequestChange {
                request: noflex_core::MediaRequestId::new(),
                action: RequestAction::Created,
                kind: WorkKind::Movie,
                title: "Heat".into(),
                year: Some(1995),
                external_ids: Vec::new(),
                quality_4k: false,
                seasons: Vec::new(),
                status: "pending",
                actor: None,
                requester,
                work: None,
                note: None,
                detail: None,
            }))
        };
        let user = UserId::new();
        let plugin = PluginId("notifier".into());
        let grants = PluginGrants::default();
        let grant = |users| crate::PluginGrant::UserEvents {
            topic: "request-changed".into(),
            users,
        };
        grants
            .set(&plugin.0, grant(crate::EventAudience::Users(vec![user])))
            .await
            .expect("grant");
        let theirs = to_envelope(uuid::Uuid::now_v7(), change(Some(user)), 0).unwrap();
        let nobodys = to_envelope(uuid::Uuid::now_v7(), change(None), 0).unwrap();
        let allows = |event: &wit::EventEnvelope| {
            DirectScope::of(event)
                .unwrap()
                .allows(&grants.current(), &plugin, "request-changed")
        };
        assert!(allows(&theirs));
        assert!(!allows(&nobodys), "no named user covers nobody");
        grants
            .set(&plugin.0, grant(crate::EventAudience::Everyone))
            .await
            .expect("grant");
        assert!(allows(&nobodys));
    }

    #[test]
    fn photo_analysis_is_not_a_guest_event() {
        let event = DomainEvent::AnalysisCompleted {
            library: noflex_core::LibraryId::new(),
            work: WorkId::new(),
            kind: WorkKind::Photo,
            feature: AnalysisFeature::Trickplay,
        };
        assert!(to_envelope(uuid::Uuid::now_v7(), event, 1).is_none());
    }
}
