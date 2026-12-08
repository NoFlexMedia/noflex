// SPDX-License-Identifier: AGPL-3.0-only
//
// Asks marker providers about films and episodes as they arrive and again
// when their answers are due, a page at a time and paced by host pressure.
// The providers' own rate limits are theirs to keep; a provider out of
// requests answers `rate-limited` and its editions wait until it's due.

use std::sync::Arc;

use noflex_core::{DomainEvent, DomainEventBus};
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle,
    pressure::Resource,
    segment_providers::{SegmentProviders, SegmentSettings},
};
use noflex_storage::Storage;
use time::OffsetDateTime;
use tokio::{
    sync::{Notify, broadcast::error::RecvError},
    task::JoinHandle,
    time::{Duration, Instant, interval_at},
};

/// Editions asked about per page; each is one call per provider.
const PAGE: u32 = 50;
/// Due answers are rechecked this often without a scan to prompt it.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Most editions one sweep asks about, so a first sweep of a large library
/// leaves room for the next scan's new episodes.
const SWEEP_LIMIT: usize = 2_000;

pub struct SegmentFetchWorker {
    storage: Arc<dyn Storage>,
    providers: Arc<SegmentProviders>,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
}

impl SegmentFetchWorker {
    pub fn new(storage: Arc<dyn Storage>, providers: Arc<SegmentProviders>) -> Self {
        Self {
            storage,
            providers,
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::SegmentProviders),
        }
    }

    /// Hold sweeps back while the host is under pressure.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    /// Report each sweep's progress through `task`.
    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    /// Sweeps now, after every scan, when a plugin loads, whenever `wake` is
    /// notified, and hourly.
    pub fn spawn(self: Arc<Self>, events: &DomainEventBus, wake: Arc<Notify>) -> JoinHandle<()> {
        let bus = events.clone();
        tokio::spawn(async move {
            let mut rx = bus.subscribe();
            let mut tick = interval_at(Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
            self.sweep().await;
            loop {
                tokio::select! {
                    event = rx.recv() => match event {
                        Ok(DomainEvent::ScanCompleted { .. } | DomainEvent::PluginLoaded { .. }) => {
                            self.sweep().await;
                        }
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => self.sweep().await,
                        Err(RecvError::Closed) => break,
                    },
                    () = wake.notified() => self.sweep().await,
                    _ = tick.tick() => self.sweep().await,
                }
            }
        })
    }

    /// Ask about every edition due, up to [`SWEEP_LIMIT`].
    pub async fn sweep(&self) {
        let settings = match SegmentSettings::load(self.storage.as_ref()).await {
            Ok(settings) => settings,
            Err(error) => {
                tracing::warn!(%error, "segment providers: reading settings failed");
                return;
            }
        };
        if !settings.remote || !self.providers.any() {
            return;
        }
        // Asking providers costs only the network; nothing is decoded.
        let mut gate = self.pressure.gate(&[Resource::Network]);
        let run = self.task.start();
        run.step(BackgroundStep::FetchingMarkers, None);
        let mut asked = 0usize;
        while asked < SWEEP_LIMIT {
            let due = match self
                .storage
                .editions_due_for_segment_fetch(OffsetDateTime::now_utc(), PAGE)
                .await
            {
                Ok(due) => due,
                Err(error) => {
                    tracing::warn!(%error, "segment providers: listing due editions failed");
                    break;
                }
            };
            if due.is_empty() {
                break;
            }
            for edition in due {
                run.admit(&mut gate).await;
                let fetched = self.providers.fetch(edition, &settings).await;
                run.finished(fetched.is_ok());
                asked += 1;
                if let Err(error) = fetched {
                    // Recorded as failed by the service when providers fail;
                    // this is an edition that can't be asked about at all.
                    tracing::debug!(%edition, %error, "segment providers: edition skipped");
                    let skip = noflex_storage::domain::SegmentFetch {
                        edition_id: edition,
                        provider: None,
                        provider_name: None,
                        provider_url: None,
                        fetched_at: OffsetDateTime::now_utc(),
                        next_fetch_at: OffsetDateTime::now_utc() + time::Duration::days(30),
                        outcome: noflex_storage::domain::SegmentFetchOutcome::Unknown,
                        failures: 0,
                        message: Some(error.to_string()),
                    };
                    let _ = self.storage.record_segment_fetch(&skip, None).await;
                }
            }
        }
    }
}
