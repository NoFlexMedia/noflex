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
    sync::Notify,
    task::{JoinHandle, JoinSet},
};

use crate::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, HookKind, LoadedPlugin, PluginId,
    bindings::event_consumer::noflex::plugin::types as wit,
    dispatcher::change_to_wit,
    events::{BUILTIN_VERSION, envelope},
    plugin::EventAttempt,
    scrobbler::work_kind_to_wit,
};

/// Explicit operator opt-in, by plugin ID and existing manifest topic name.
/// Granting a topic includes its retained history.
pub type DurableEventGrants = HashMap<String, Vec<String>>;

const MAX_SUBSCRIPTIONS: usize = 32;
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
    #[error("durable events: invalid plugin ID {0:?}")]
    InvalidPlugin(String),
    #[error("durable events: {0:?} is not replayable")]
    UnsupportedTopic(String),
    #[error("durable events: at most {MAX_SUBSCRIPTIONS} subscriptions are supported")]
    TooManySubscriptions,
    #[error("durable events: set 1–10 attempts and 1–3600 seconds of backoff (initial ≤ max)")]
    InvalidRetry,
}

/// The validated set that both delivery paths consult, with a waker for each
/// granted pair's replay worker.
#[derive(Default)]
pub(crate) struct DurableSubscriptions(HashMap<PluginId, Vec<(DurableTopic, Arc<Notify>)>>);

impl DurableSubscriptions {
    /// Reject bad grants before the transient dispatcher uses them as exclusions.
    pub(crate) fn new(
        grants: DurableEventGrants,
        retry: &DurableEventRetry,
    ) -> Result<Self, DurableEventConfigError> {
        if !(1..=10).contains(&retry.max_attempts)
            || retry.initial_backoff_secs == 0
            || retry.initial_backoff_secs > retry.max_backoff_secs
            || retry.max_backoff_secs > 3600
        {
            return Err(DurableEventConfigError::InvalidRetry);
        }
        let mut subscriptions = HashMap::new();
        for (plugin, topics) in grants {
            if plugin.len() > 128 || crate::manifest::validate_plugin_id(&plugin).is_err() {
                return Err(DurableEventConfigError::InvalidPlugin(plugin));
            }
            let mut granted: Vec<(DurableTopic, Arc<Notify>)> = Vec::new();
            for topic in topics {
                let Some(durable) = DurableTopic::ALL.into_iter().find(|t| t.as_str() == topic)
                else {
                    return Err(DurableEventConfigError::UnsupportedTopic(topic));
                };
                if !granted.iter().any(|(t, _)| *t == durable) {
                    granted.push((durable, Arc::default()));
                }
            }
            if !granted.is_empty() {
                subscriptions.insert(PluginId(plugin), granted);
            }
        }
        if subscriptions.values().map(Vec::len).sum::<usize>() > MAX_SUBSCRIPTIONS {
            return Err(DurableEventConfigError::TooManySubscriptions);
        }
        Ok(Self(subscriptions))
    }

    /// A replay subscriber never receives a lossy copy of the same topic.
    pub(crate) fn contains(&self, plugin: &PluginId, topic: &str) -> bool {
        self.0
            .get(plugin)
            .is_some_and(|topics| topics.iter().any(|(t, _)| t.as_str() == topic))
    }

    /// Wake the replay workers of `event`'s topic. Producers announce on the
    /// bus only after committing, so the worker finds the event stored. A
    /// plugin loading wakes its own workers, so a backlog kept while it was
    /// away replays at once.
    pub(crate) fn wake(&self, event: &DomainEvent) {
        if let DomainEvent::PluginLoaded { plugin } = event {
            for (_, waker) in self.0.get(&PluginId(plugin.clone())).into_iter().flatten() {
                waker.notify_one();
            }
            return;
        }
        let topic = event.kind_str();
        for (granted, waker) in self.0.values().flatten() {
            if granted.as_str() == topic {
                waker.notify_one();
            }
        }
    }
}

type Plugins = Arc<RwLock<HashMap<PluginId, Arc<LoadedPlugin>>>>;

/// Start one independent stream per granted pair and reclaim retained state
/// even on servers without subscribers. Abort the handle to stop all streams.
pub(crate) fn spawn(
    subscriptions: &DurableSubscriptions,
    retry: DurableEventRetry,
    storage: Arc<dyn Storage>,
    plugins: Plugins,
    maintenance: BackgroundTaskHandle,
    mut gate: BackgroundGate,
) -> JoinHandle<()> {
    let mut workers = JoinSet::new();
    let subscribers: Vec<(String, DurableTopic)> = subscriptions
        .0
        .iter()
        .flat_map(|(id, topics)| topics.iter().map(|(topic, _)| (id.0.clone(), *topic)))
        .collect();
    for (id, topics) in &subscriptions.0 {
        for (topic, waker) in topics {
            workers.spawn(replay(
                id.clone(),
                *topic,
                retry.clone(),
                storage.clone(),
                plugins.clone(),
                waker.clone(),
            ));
        }
    }
    workers.spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(3600));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            let run = maintenance.start();
            run.step(BackgroundStep::PruningPluginEvents, None);
            run.admit(&mut gate).await;
            let subscribers: Vec<_> = subscribers
                .iter()
                .map(|(plugin, topic)| (plugin.as_str(), *topic))
                .collect();
            let result = storage
                .prune_plugin_events(OffsetDateTime::now_utc(), &subscribers)
                .await;
            run.finished(result.is_ok());
            if let Err(error) = result {
                tracing::warn!(%error, "durable events: retention failed");
            }
        }
    });
    tokio::spawn(async move {
        while let Some(result) = workers.join_next().await {
            if let Err(error) = result {
                tracing::error!(%error, "durable events: worker stopped");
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
/// topic, a retry falls due, or [`FALLBACK_POLL`] passes.
async fn replay(
    id: PluginId,
    topic: DurableTopic,
    retry: DurableEventRetry,
    storage: Arc<dyn Storage>,
    plugins: Plugins,
    waker: Arc<Notify>,
) {
    let mut held_until = None;
    loop {
        match deliver_one(&id, topic, &retry, storage.as_ref(), &plugins).await {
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

    #[test]
    fn replay_grants_exclude_only_the_opted_in_pair() {
        let replay = PluginId("replay".into());
        let live = PluginId("live".into());
        let file = DurableTopic::MediaFileChanged.as_str();
        let subscriptions = DurableSubscriptions::new(
            [(replay.0.clone(), vec![file.into(), file.into()])].into(),
            &DurableEventRetry::default(),
        )
        .unwrap();
        assert_eq!(
            subscriptions.0[&replay]
                .iter()
                .map(|(topic, _)| *topic)
                .collect::<Vec<_>>(),
            [DurableTopic::MediaFileChanged]
        );
        assert!(subscriptions.contains(&replay, file));
        assert!(!subscriptions.contains(&live, file));
        assert!(!subscriptions.contains(&replay, "scan-completed"));
        assert!(matches!(
            DurableSubscriptions::new(
                (0..=MAX_SUBSCRIPTIONS / 2)
                    .map(|index| (
                        format!("replay-{index}"),
                        vec![file.into(), "scan-completed".into()]
                    ))
                    .collect(),
                &DurableEventRetry::default(),
            ),
            Err(DurableEventConfigError::TooManySubscriptions)
        ));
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
