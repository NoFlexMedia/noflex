// SPDX-License-Identifier: AGPL-3.0-only
//
// Moves requests along: submits approved ones, syncs those an acquisition
// service holds, notices when the library gains what was asked for, and
// mirrors requests made in services with their own (Seerr). A scan only
// rechecks what the library holds; it never asks a service anything.

use std::sync::Arc;

use noflex_core::{DomainEvent, DomainEventBus};
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, requests::RequestService,
};
use tokio::{
    sync::broadcast::error::RecvError,
    task::JoinHandle,
    time::{Duration, Instant, interval_at},
};

/// Due requests are looked for this often; each says when it's next due.
const TICK: Duration = Duration::from_secs(60);
/// Services' own requests are mirrored this often.
const MIRROR_EVERY: Duration = Duration::from_secs(5 * 60);

pub struct RequestWorker {
    service: Arc<RequestService>,
    task: BackgroundTaskHandle,
}

impl RequestWorker {
    pub fn new(service: Arc<RequestService>) -> Self {
        Self {
            service,
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::Requests),
        }
    }

    /// Report each run's progress through `task`.
    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    pub fn spawn(self, events: &DomainEventBus) -> JoinHandle<()> {
        let bus = events.clone();
        let wake = self.service.wake();
        tokio::spawn(async move {
            let mut rx = bus.subscribe();
            let mut tick = interval_at(Instant::now() + TICK, TICK);
            let mut mirror = interval_at(Instant::now(), MIRROR_EVERY);
            loop {
                tokio::select! {
                    event = rx.recv() => match event {
                        Ok(DomainEvent::ScanCompleted { .. }) => {
                            let run = self.task.start();
                            run.step(BackgroundStep::CheckingRequests, None);
                            self.service.reconcile_library().await;
                        }
                        Ok(_) | Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => break,
                    },
                    () = wake.notified() => self.reconcile().await,
                    _ = tick.tick() => self.reconcile().await,
                    _ = mirror.tick() => {
                        self.service.mirror().await;
                        self.reconcile().await;
                    }
                }
            }
        })
    }

    async fn reconcile(&self) {
        // Keep going while whole pages come due, so a burst of approvals
        // isn't spread over minutes.
        loop {
            let run = self.task.start();
            run.step(BackgroundStep::SyncingRequests, None);
            let looked = self.service.reconcile_due().await;
            if looked < 100 {
                break;
            }
        }
    }
}
