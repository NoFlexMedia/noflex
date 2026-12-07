// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    collections::HashMap,
    sync::{Arc, RwLock},
    time::Duration,
};

use noflex_core::events::DomainEvent;
use noflex_storage::{
    Storage,
    domain::{
        DurableTopic, PLUGIN_EVENT_RETENTION, PluginEventDelivery, PluginEventDisposition,
        PluginEventPayload,
    },
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use tokio::{
    sync::{Notify, watch},
    task::{JoinHandle, JoinSet},
};

use crate::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, GrantSet, HookKind, LoadedPlugin,
    PluginGrants, PluginId,
    bindings::event_consumer::noflex::plugin::types as wit,
    dispatcher::change_to_wit,
    events::{BUILTIN_VERSION, envelope},
    plugin::EventAttempt,
    scrobbler::work_kind_to_wit,
};

/// How long an idle worker waits without a wake from the bus, which a
/// producer without one (or a plugin loading late) relies on.
const FALLBACK_POLL: Duration = Duration::from_secs(30);

/// Bounded retry policy for calls that reach the durable dispatcher.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DurableEventRetry {
    pub max_attempts: u32,
    pub initial_backoff_secs: u32,
    pub max_backoff_secs: u32,
    pub on_failure: DurableEventFailure,
}

impl Default for DurableEventRetry {
    fn default() -> Self {
        Self {
            max_attempts: 5,
            initial_backoff_secs: 2,
            max_backoff_secs: 60,
            on_failure: DurableEventFailure::Skip,
        }
    }
}

/// What to do when an occurrence has exhausted its attempt budget.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DurableEventFailure {
    /// Log and advance; other notifications need not wait for this one.
    Skip,
    /// Preserve ordering by holding the subscription until retention removes the event.
    HoldUntilExpiry,
}

/// A host configuration that cannot provide durable delivery as requested.
#[derive(Debug, thiserror::Error)]
pub enum DurableEventConfigError {
    #[error("durable events require storage and must be configured once, before the event bus")]
    Setup,
    #[error("durable events: set 1–10 attempts and 1–3600 seconds of backoff (initial ≤ max)")]
    InvalidRetry,
}

/// Whether durable delivery runs, which both delivery paths consult with
/// the grants in force, and a waker for each granted pair's replay worker.
#[derive(Default)]
pub(crate) struct DurableSubscriptions {
    /// Without durable delivery, nothing is left out of the live bus.
    enabled: bool,
    /// One per pair ever granted since start, so a pair revoked and granted
    /// again keeps its one worker: two would deliver the same event twice.
    wakers: RwLock<HashMap<(PluginId, DurableTopic), Arc<Notify>>>,
}

impl DurableSubscriptions {
    /// Reject a retry policy before any delivery relies on it.
    pub(crate) fn new(retry: &DurableEventRetry) -> Result<Self, DurableEventConfigError> {
        if !(1..=10).contains(&retry.max_attempts)
            || retry.initial_backoff_secs == 0
            || retry.initial_backoff_secs > retry.max_backoff_secs
            || retry.max_backoff_secs > 3600
        {
            return Err(DurableEventConfigError::InvalidRetry);
        }
        Ok(Self {
            enabled: true,
            wakers: RwLock::default(),
        })
    }

    /// A replay subscriber never receives a lossy copy of the same topic.
    pub(crate) fn contains(&self, grants: &GrantSet, plugin: &PluginId, topic: &str) -> bool {
        self.enabled
            && DurableTopic::ALL
                .into_iter()
                .find(|t| t.as_str() == topic)
                .is_some_and(|topic| grants.durable(&plugin.0, topic))
    }

    /// Wake the replay workers of `event`'s topic. Producers announce on the
    /// bus only after committing, so the worker finds the event stored. A
    /// plugin loading wakes its own workers, so a backlog kept while it was
    /// away replays at once.
    pub(crate) fn wake(&self, event: &DomainEvent) {
        let wakers = self.wakers.read().expect("durable wakers poisoned");
        let woken = |(plugin, topic): &(PluginId, DurableTopic)| match event {
            DomainEvent::PluginLoaded { plugin: loaded } => &plugin.0 == loaded,
            _ => topic.as_str() == event.kind_str(),
        };
        for (_, waker) in wakers.iter().filter(|(pair, _)| woken(pair)) {
            waker.notify_one();
        }
    }

    /// A waker for a pair with no worker yet, which the caller starts.
    fn start(&self, plugin: &str, topic: DurableTopic) -> Option<Arc<Notify>> {
        let mut wakers = self.wakers.write().expect("durable wakers poisoned");
        let pair = (PluginId(plugin.to_owned()), topic);
        if wakers.contains_key(&pair) {
            return None;
        }
        let waker = Arc::new(Notify::new());
        wakers.insert(pair, Arc::clone(&waker));
        Some(waker)
    }
}

type Plugins = Arc<RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>>;

/// Start a replay worker for each pair `grants` opt in, as they're granted,
/// and reclaim retained state even on servers without subscribers. Abort the
/// handle to stop every worker.
pub(crate) fn spawn(
    subscriptions: &Arc<DurableSubscriptions>,
    retry: DurableEventRetry,
    storage: Arc<dyn Storage>,
    plugins: Plugins,
    grants: Arc<PluginGrants>,
    maintenance: BackgroundTaskHandle,
    mut gate: BackgroundGate,
) -> JoinHandle<()> {
    let mut workers = JoinSet::new();
    let retention = Arc::clone(&grants);
    let pruned = storage.clone();
    workers.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let run = maintenance.start();
            run.step(BackgroundStep::PruningPluginEvents, None);
            run.admit(&mut gate).await;
            let current = retention.current();
            let subscribers: Vec<_> = current.durable_pairs().collect();
            let result = pruned
                .prune_plugin_events(OffsetDateTime::now_utc(), &subscribers)
                .await;
            run.finished(result.is_ok());
            if let Err(error) = result {
                tracing::warn!(%error, "durable events: retention failed");
            }
        }
    });
    let subscriptions = Arc::clone(subscriptions);
    let mut changes = grants.subscribe();
    tokio::spawn(async move {
        loop {
            let current = changes.borrow_and_update().clone();
            for (plugin, topic) in current.durable_pairs() {
                if let Some(waker) = subscriptions.start(plugin, topic) {
                    workers.spawn(replay(
                        PluginId(plugin.to_owned()),
                        topic,
                        retry.clone(),
                        storage.clone(),
                        plugins.clone(),
                        waker,
                        grants.subscribe(),
                    ));
                }
            }
            tokio::select! {
                changed = changes.changed() => if changed.is_err() { break },
                Some(result) = workers.join_next() => if let Err(error) = result {
                    tracing::error!(%error, "durable events: worker stopped");
                },
            }
        }
    })
}

fn subscriber(plugins: &Plugins, id: &PluginId, topic: DurableTopic) -> Option<Arc<LoadedPlugin>> {
    plugins
        .read()
        .expect("registry lock poisoned")
        .get(id)
        .filter(|p| {
            !p.instance_closed()
                && p.exports(HookKind::EventConsumer)
                && p.manifest.receives_event(topic.as_str(), BUILTIN_VERSION)
        })
        .cloned()
}

/// Deliver while there's a backlog, then sleep until the bus announces the
/// topic, a retry falls due, the grants change, or [`FALLBACK_POLL`] passes.
/// While the pair isn't granted, deliver nothing.
async fn replay(
    id: PluginId,
    topic: DurableTopic,
    retry: DurableEventRetry,
    storage: Arc<dyn Storage>,
    plugins: Plugins,
    waker: Arc<Notify>,
    mut grants: watch::Receiver<Arc<GrantSet>>,
) {
    let mut held_until = None;
    loop {
        if !grants.borrow_and_update().durable(&id.0, topic) {
            if grants.changed().await.is_err() {
                return;
            }
            continue;
        }
        match deliver_one(&id, topic, &retry, storage.as_ref(), &plugins, &grants).await {
            Ok(Some(PluginEventDisposition::Advance)) => {
                held_until = None;
                continue;
            }
            Ok(Some(
                PluginEventDisposition::RetryAt(at) | PluginEventDisposition::DeferUntil(at),
            )) => held_until = Some(at),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(plugin = %id, topic = topic.as_str(), %error, "durable event delivery: storage unavailable")
            }
        }
        // A wake while the head is held claims nothing, so remember when it
        // falls due rather than falling back to the slow poll.
        let left = held_until
            .map(|at| at - OffsetDateTime::now_utc())
            .filter(|left| left.is_positive());
        if left.is_none() {
            held_until = None;
        }
        let wait = left.map_or(FALLBACK_POLL, |left| left.unsigned_abs().min(FALLBACK_POLL));
        tokio::select! {
            () = waker.notified() => {}
            () = tokio::time::sleep(wait) => {}
            changed = grants.changed() => if changed.is_err() { return },
        }
    }
}

/// Deliver the head event, if any, and return how it was settled.
async fn deliver_one(
    id: &PluginId,
    topic: DurableTopic,
    retry: &DurableEventRetry,
    storage: &dyn Storage,
    plugins: &Plugins,
    grants: &watch::Receiver<Arc<GrantSet>>,
) -> noflex_storage::error::StorageResult<Option<PluginEventDisposition>> {
    if subscriber(plugins, id, topic).is_none() {
        return Ok(None);
    }
    let Some(delivery) = storage
        .claim_plugin_event(&id.0, topic, OffsetDateTime::now_utc())
        .await?
    else {
        return Ok(None);
    };
    // Claiming is a read: a revocation since leaves the event for the next grant.
    if !grants.borrow().durable(&id.0, topic) {
        return Ok(None);
    }
    let attempt = match subscriber(plugins, id, topic) {
        Some(plugin) => {
            let attempt = plugin
                .deliver_event(topic.as_str(), delivery.library_id, to_envelope(&delivery))
                .await;
            if matches!(attempt, EventAttempt::Filtered)
                && subscriber(plugins, id, topic)
                    .is_none_or(|loaded| !Arc::ptr_eq(&loaded, &plugin))
            {
                EventAttempt::Deferred
            } else {
                attempt
            }
        }
        None => EventAttempt::Deferred,
    };
    let now = OffsetDateTime::now_utc();
    let disposition = disposition(retry, &delivery, attempt, now);
    if matches!(attempt, EventAttempt::Failed) {
        let attempts = delivery.failures.saturating_add(1);
        tracing::warn!(plugin = %id, topic = topic.as_str(), event_id = %delivery.id.0,
            attempts, exhausted = attempts >= retry.max_attempts,
            "durable event consumer failed");
    }
    let settled = storage
        .settle_plugin_event(&id.0, topic, &delivery, disposition, now)
        .await?;
    Ok(settled.then_some(disposition))
}

fn disposition(
    retry: &DurableEventRetry,
    delivery: &PluginEventDelivery,
    attempt: EventAttempt,
    now: OffsetDateTime,
) -> PluginEventDisposition {
    use PluginEventDisposition::{Advance, DeferUntil, RetryAt};

    match attempt {
        EventAttempt::Delivered | EventAttempt::Filtered => Advance,
        EventAttempt::Deferred => DeferUntil(now + time::Duration::seconds(1)),
        EventAttempt::Failed if delivery.failures.saturating_add(1) >= retry.max_attempts => {
            match retry.on_failure {
                DurableEventFailure::Skip => Advance,
                DurableEventFailure::HoldUntilExpiry => {
                    RetryAt(delivery.occurred_at + PLUGIN_EVENT_RETENTION)
                }
            }
        }
        EventAttempt::Failed => {
            let secs = 1u32
                .checked_shl(delivery.failures)
                .and_then(|factor| retry.initial_backoff_secs.checked_mul(factor))
                .map_or(retry.max_backoff_secs, |secs| {
                    secs.min(retry.max_backoff_secs)
                });
            RetryAt(now + time::Duration::seconds(i64::from(secs)))
        }
    }
}

fn to_envelope(delivery: &PluginEventDelivery) -> wit::EventEnvelope {
    let mut scope = wit::EventScope {
        library: Some(delivery.library_id.to_string()),
        user: None,
        work: None,
        media_file: None,
        kind: None,
    };
    let payload = match &delivery.payload {
        PluginEventPayload::ScanCompleted {
            added,
            updated,
            removed,
            works,
        } => {
            let ids =
                |works: &[noflex_core::WorkId]| works.iter().map(ToString::to_string).collect();
            wit::EventPayload::ScanCompleted(wit::ScanCompletedEvent {
                library: delivery.library_id.to_string(),
                added: u64::from(*added),
                updated: u64::from(*updated),
                removed: u64::from(*removed),
                added_works: ids(&works.added),
                updated_works: ids(&works.updated),
                removed_works: ids(&works.removed),
            })
        }
        PluginEventPayload::MediaFileChanged(file) => {
            scope.media_file = Some(file.media_file.to_string());
            scope.work = Some(file.work.to_string());
            scope.kind = Some(work_kind_to_wit(file.kind));
            wit::EventPayload::MediaFileChanged(change_to_wit(file.change))
        }
    };
    envelope(delivery.id.0, scope, payload)
}

#[cfg(test)]
mod tests {
    use noflex_core::{LibraryId, MediaFileId, WorkId, WorkKind, events::EventChange};
    use noflex_storage::domain::{PluginEventId, ScanChanges, ScannedMediaFileChange};

    use super::*;
    use crate::events::{EventSubscription, PendingEvent};

    fn scan() -> PluginEventDelivery {
        PluginEventDelivery {
            id: PluginEventId::default(),
            library_id: LibraryId::new(),
            occurred_at: OffsetDateTime::now_utc(),
            payload: PluginEventPayload::ScanCompleted {
                added: 1,
                updated: 0,
                removed: 0,
                works: ScanChanges::default(),
            },
            failures: 0,
            sequence: 1,
        }
    }

    #[tokio::test]
    async fn stored_scans_use_the_shared_scope_filters() {
        let delivery = scan();
        let event = PendingEvent::Direct {
            topic: DurableTopic::ScanCompleted.as_str().into(),
            event: to_envelope(&delivery),
            work_scope: tokio::sync::OnceCell::new(),
        };
        let mut subscriptions = [EventSubscription {
            topic: DurableTopic::ScanCompleted.as_str().into(),
            version: BUILTIN_VERSION,
            libraries: vec![LibraryId::new()],
            users: vec![],
            media_kinds: vec![],
        }];
        assert!(event.resolve(None, &subscriptions).await.is_none());
        subscriptions[0].libraries = vec![delivery.library_id];
        assert!(event.resolve(None, &subscriptions).await.is_some());
        subscriptions[0].media_kinds.push(WorkKind::Movie);
        assert!(event.resolve(None, &subscriptions).await.is_none());
    }

    #[tokio::test]
    async fn file_removals_keep_scope_without_a_live_work() {
        let file = ScannedMediaFileChange {
            media_file: MediaFileId::new(),
            work: WorkId::new(),
            kind: WorkKind::Episode,
            change: EventChange::Removed,
        };
        let delivery = PluginEventDelivery {
            payload: PluginEventPayload::MediaFileChanged(file),
            ..scan()
        };
        let topic = DurableTopic::MediaFileChanged.as_str();
        let event = to_envelope(&delivery);
        assert_eq!(event.id, delivery.id.0.to_string());
        assert_eq!(event.scope.work, Some(file.work.to_string()));
        assert_eq!(event.scope.media_file, Some(file.media_file.to_string()));
        assert!(matches!(
            event.payload,
            wit::EventPayload::MediaFileChanged(wit::EventChange::Removed)
        ));
        let pending = PendingEvent::Direct {
            topic: topic.into(),
            event,
            work_scope: tokio::sync::OnceCell::new(),
        };
        let mut subscriptions = [EventSubscription {
            topic: topic.into(),
            version: BUILTIN_VERSION,
            libraries: vec![delivery.library_id],
            users: vec![],
            media_kinds: vec![WorkKind::Movie],
        }];
        assert!(pending.resolve(None, &subscriptions).await.is_none());
        subscriptions[0].media_kinds = vec![file.kind];
        assert!(pending.resolve(None, &subscriptions).await.is_some());
    }

    #[tokio::test]
    async fn replay_grants_exclude_only_the_opted_in_pair() {
        let replay = PluginId("replay".into());
        let live = PluginId("live".into());
        let file = DurableTopic::MediaFileChanged.as_str();
        let grants = PluginGrants::default();
        grants
            .set(
                &replay.0,
                crate::PluginGrant::DurableEvents {
                    topics: vec![DurableTopic::MediaFileChanged],
                },
            )
            .await
            .expect("grant");
        let current = grants.current();
        assert!(
            !DurableSubscriptions::default().contains(&current, &replay, file),
            "without durable delivery the live bus keeps every topic"
        );
        let subscriptions = DurableSubscriptions::new(&DurableEventRetry::default()).unwrap();
        assert!(subscriptions.contains(&current, &replay, file));
        assert!(!subscriptions.contains(&current, &live, file));
        assert!(!subscriptions.contains(&current, &replay, "scan-completed"));
        assert!(
            subscriptions
                .start(&replay.0, DurableTopic::MediaFileChanged)
                .is_some()
        );
        assert!(
            subscriptions
                .start(&replay.0, DurableTopic::MediaFileChanged)
                .is_none(),
            "a pair keeps its one worker"
        );
    }

    #[test]
    fn backoff_caps_before_the_failure_policy_takes_over() {
        let mut delivery = scan();
        let now = delivery.occurred_at;
        let mut retry = DurableEventRetry {
            max_attempts: 3,
            initial_backoff_secs: 2,
            max_backoff_secs: 3,
            on_failure: DurableEventFailure::Skip,
        };
        use PluginEventDisposition::{Advance, RetryAt};
        assert_eq!(
            disposition(&retry, &delivery, EventAttempt::Failed, now),
            RetryAt(now + time::Duration::seconds(2))
        );
        delivery.failures = 1;
        assert_eq!(
            disposition(&retry, &delivery, EventAttempt::Failed, now),
            RetryAt(now + time::Duration::seconds(3))
        );
        delivery.failures = 2;
        assert_eq!(
            disposition(&retry, &delivery, EventAttempt::Failed, now),
            Advance
        );
        delivery.failures = 40;
        retry.max_attempts = u32::MAX;
        assert_eq!(
            disposition(&retry, &delivery, EventAttempt::Failed, now),
            RetryAt(now + time::Duration::seconds(3)),
            "a shift past the width saturates at the cap"
        );
        delivery.failures = 2;
        retry.max_attempts = 3;
        retry.on_failure = DurableEventFailure::HoldUntilExpiry;
        assert_eq!(
            disposition(&retry, &delivery, EventAttempt::Failed, now),
            RetryAt(now + PLUGIN_EVENT_RETENTION)
        );
    }
}
