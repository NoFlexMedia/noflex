// SPDX-License-Identifier: AGPL-3.0-only

use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use noflex_core::LibraryId;
use time::OffsetDateTime;
use tokio::{
    sync::{RwLock, watch},
    task::AbortHandle,
};
use tokio_util::sync::CancellationToken;

use crate::{ScanSummary, Scanner};

#[derive(Debug, Clone)]
pub enum ScanStatus {
    Idle,
    Running {
        started_at: OffsetDateTime,
    },
    Completed {
        started_at: OffsetDateTime,
        finished_at: OffsetDateTime,
        summary: ScanSummary,
    },
    /// Stopped by an administrator. `summary` covers the files it reached.
    Cancelled {
        started_at: OffsetDateTime,
        finished_at: OffsetDateTime,
        summary: ScanSummary,
    },
    Failed {
        started_at: OffsetDateTime,
        finished_at: OffsetDateTime,
        error: String,
    },
}

impl ScanStatus {
    pub fn state(&self) -> &'static str {
        match self {
            ScanStatus::Idle => "IDLE",
            ScanStatus::Running { .. } => "RUNNING",
            ScanStatus::Completed { .. } => "COMPLETED",
            ScanStatus::Cancelled { .. } => "CANCELLED",
            ScanStatus::Failed { .. } => "FAILED",
        }
    }

    pub fn started_at(&self) -> Option<OffsetDateTime> {
        match self {
            ScanStatus::Idle => None,
            ScanStatus::Running { started_at }
            | ScanStatus::Completed { started_at, .. }
            | ScanStatus::Cancelled { started_at, .. }
            | ScanStatus::Failed { started_at, .. } => Some(*started_at),
        }
    }

    pub fn finished_at(&self) -> Option<OffsetDateTime> {
        match self {
            ScanStatus::Idle | ScanStatus::Running { .. } => None,
            ScanStatus::Completed { finished_at, .. }
            | ScanStatus::Cancelled { finished_at, .. }
            | ScanStatus::Failed { finished_at, .. } => Some(*finished_at),
        }
    }

    pub fn summary(&self) -> Option<&ScanSummary> {
        match self {
            ScanStatus::Completed { summary, .. } | ScanStatus::Cancelled { summary, .. } => {
                Some(summary)
            }
            _ => None,
        }
    }
}

#[async_trait]
pub trait ScanStatusReader: Send + Sync {
    async fn status(&self, library: LibraryId) -> ScanStatus;
}

/// A running scan: the flag that asks it to stop, and word of its end.
struct Run {
    stop: CancellationToken,
    task: AbortHandle,
    /// Turns `true` once the scan's end is recorded, and closes without it
    /// if the scan is aborted.
    done: watch::Receiver<bool>,
}

/// Wait for a scan's end, recorded or aborted.
async fn ended(mut done: watch::Receiver<bool>) {
    let _ = done.wait_for(|done| *done).await;
}

/// A library's last scan, and the scan itself while it runs.
struct Job {
    status: ScanStatus,
    run: Option<Run>,
}

struct Inner {
    scanner: Arc<dyn Scanner>,
    jobs: RwLock<HashMap<LibraryId, Job>>,
}

pub struct ScanRegistry {
    inner: Arc<Inner>,
}

impl ScanRegistry {
    pub fn new(scanner: Arc<dyn Scanner>) -> Self {
        Self {
            inner: Arc::new(Inner {
                scanner,
                jobs: RwLock::new(HashMap::new()),
            }),
        }
    }

    pub async fn status(&self, library: LibraryId) -> ScanStatus {
        let guard = self.inner.jobs.read().await;
        guard
            .get(&library)
            .map_or(ScanStatus::Idle, |job| job.status.clone())
    }

    /// Kick off a scan. Returns the in-flight status if a scan is
    /// already running, otherwise returns the freshly-recorded
    /// `Running` status.
    pub async fn trigger(&self, library: LibraryId) -> ScanStatus {
        let started = OffsetDateTime::now_utc();
        // Held until the scan is recorded, so it can't record its end first.
        let mut guard = self.inner.jobs.write().await;
        if let Some(Job {
            status: running @ ScanStatus::Running { .. },
            ..
        }) = guard.get(&library)
        {
            return running.clone();
        }
        let status = ScanStatus::Running {
            started_at: started,
        };
        let stop = CancellationToken::new();
        let (ended, done) = watch::channel(false);
        let inner = self.inner.clone();
        let flag = stop.clone();
        let task = tokio::spawn(async move {
            let result = inner.scanner.scan_library(library, &flag).await;
            let finished_at = OffsetDateTime::now_utc();
            let status = match result {
                Ok(summary) if flag.is_cancelled() => ScanStatus::Cancelled {
                    started_at: started,
                    finished_at,
                    summary,
                },
                Ok(summary) => ScanStatus::Completed {
                    started_at: started,
                    finished_at,
                    summary,
                },
                Err(err) => ScanStatus::Failed {
                    started_at: started,
                    finished_at,
                    error: err.to_string(),
                },
            };
            inner
                .jobs
                .write()
                .await
                .insert(library, Job { status, run: None });
            let _ = ended.send(true);
        });
        guard.insert(
            library,
            Job {
                status: status.clone(),
                run: Some(Run {
                    stop,
                    task: task.abort_handle(),
                    done,
                }),
            },
        );
        status
    }

    /// Ask `library`'s scan to stop and wait for it to. It finishes the
    /// file in hand and keeps what it wrote. Returns the library's status
    /// after: `Cancelled`, or whatever its last scan ended as when none was
    /// running.
    pub async fn cancel(&self, library: LibraryId) -> ScanStatus {
        let done = {
            let guard = self.inner.jobs.read().await;
            guard
                .get(&library)
                .and_then(|job| job.run.as_ref())
                .map(|run| {
                    run.stop.cancel();
                    run.done.clone()
                })
        };
        if let Some(done) = done {
            ended(done).await;
        }
        self.status(library).await
    }

    /// Abort `library`'s scan, if one is running, and forget its last one:
    /// the library is being deleted. Returns once the scan has stopped, its
    /// open transaction rolled back.
    pub async fn forget(&self, library: LibraryId) {
        let run = self
            .inner
            .jobs
            .write()
            .await
            .remove(&library)
            .and_then(|job| job.run);
        if let Some(run) = run {
            run.task.abort();
            ended(run.done).await;
            // A scan that ended before the abort recorded its end.
            self.inner.jobs.write().await.remove(&library);
        }
    }
}

#[async_trait]
impl ScanStatusReader for ScanRegistry {
    async fn status(&self, library: LibraryId) -> ScanStatus {
        ScanRegistry::status(self, library).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// A scan that runs until asked to stop, and says whether it was dropped.
    struct Endless(Arc<AtomicBool>);

    struct Dropped(Arc<AtomicBool>);

    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[async_trait]
    impl Scanner for Endless {
        async fn scan_library(
            &self,
            _library: LibraryId,
            stop: &CancellationToken,
        ) -> anyhow::Result<ScanSummary> {
            let _dropped = Dropped(self.0.clone());
            stop.cancelled().await;
            Ok(ScanSummary {
                added: 1,
                ..ScanSummary::default()
            })
        }
    }

    #[tokio::test]
    async fn cancelling_stops_the_scan_and_keeps_its_work() {
        let dropped = Arc::new(AtomicBool::new(false));
        let registry = ScanRegistry::new(Arc::new(Endless(dropped.clone())));
        let library = LibraryId::new();
        registry.trigger(library).await;
        assert_eq!(registry.status(library).await.state(), "RUNNING");

        let status = registry.cancel(library).await;
        assert!(dropped.load(Ordering::SeqCst), "scan still running");
        assert_eq!(status.state(), "CANCELLED");
        assert_eq!(status.summary().map(|summary| summary.added), Some(1));
        // A new scan can start after.
        assert_eq!(registry.trigger(library).await.state(), "RUNNING");
    }

    #[tokio::test]
    async fn forgetting_aborts_the_scan_and_its_status() {
        let dropped = Arc::new(AtomicBool::new(false));
        let registry = ScanRegistry::new(Arc::new(Endless(dropped.clone())));
        let library = LibraryId::new();
        registry.trigger(library).await;
        tokio::task::yield_now().await;

        registry.forget(library).await;
        assert!(dropped.load(Ordering::SeqCst), "scan still running");
        assert_eq!(registry.status(library).await.state(), "IDLE");
    }

    #[tokio::test]
    async fn stopping_without_a_scan_changes_nothing() {
        let registry = ScanRegistry::new(Arc::new(Endless(Arc::default())));
        let library = LibraryId::new();
        assert_eq!(registry.cancel(library).await.state(), "IDLE");
        registry.forget(library).await;
    }
}
