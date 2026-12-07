// SPDX-License-Identifier: AGPL-3.0-only

//! The background task that groups faces and pets, apart from analysis so
//! that neither waits on the other.
//!
//! Analysis wakes it when it has recorded faces or pets; it waits a little
//! for more to gather, then places what's new in each library
//! ([`People::incremental`]). Every [`CHECK_EVERY`] it also regroups from
//! scratch each library that's due ([`People::full`]): a day after the last
//! time, or sooner once many detections have gathered in no cluster. Every
//! library's pass goes through the pressure gate.

use std::{sync::Arc, time::Duration};

use noflex_plugin_host::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, PressureHandle, RunGuard,
    pressure::Resource,
};
use noflex_storage::photo_intelligence::{ClusteringState, DetectionKind};
use time::OffsetDateTime;

use super::people::People;

/// How long new faces gather after analysis wakes the worker.
const SETTLE: Duration = Duration::from_secs(60);
/// How often the worker looks for libraries due a full pass.
const CHECK_EVERY: Duration = Duration::from_secs(10 * 60);
/// How often a library is regrouped from scratch.
const FULL_EVERY: time::Duration = time::Duration::days(1);
/// How many more detections in no cluster than right after the last full
/// pass bring the next one forward, at least: a quarter more otherwise.
const FULL_AFTER_UNPLACED: u32 = 1000;

/// The run under way, started if it isn't: a sweep with nothing to do
/// isn't one to show.
fn started<'a, 'r>(
    task: &'a BackgroundTaskHandle,
    run: &'r mut Option<RunGuard<'a>>,
) -> &'r RunGuard<'a> {
    run.get_or_insert_with(|| {
        let guard = task.start();
        guard.step(BackgroundStep::GroupingFaces, None);
        guard
    })
}

/// Whether `state`'s library is due a full pass at `now`.
fn full_due(state: &ClusteringState, now: OffsetDateTime) -> bool {
    let gathered = state.unplaced.saturating_sub(state.unplaced_at_full)
        >= FULL_AFTER_UNPLACED.max(state.unplaced_at_full / 4);
    state.full_at.is_none_or(|at| now - at >= FULL_EVERY) || gathered
}

impl People {
    /// Run passes from now on, holding back under pressure and reporting
    /// through `task`.
    pub fn spawn(self: Arc<Self>, pressure: PressureHandle, task: BackgroundTaskHandle) {
        tokio::spawn(async move {
            let mut gate = pressure.gate(&[Resource::Cpu]);
            loop {
                tokio::select! {
                    () = self.wake.notified() => tokio::time::sleep(SETTLE).await,
                    () = tokio::time::sleep(CHECK_EVERY) => {}
                }
                self.sweep(&task, &mut gate).await;
            }
        });
    }

    async fn sweep(&self, task: &BackgroundTaskHandle, gate: &mut BackgroundGate) {
        let mut run: Option<RunGuard<'_>> = None;
        let threads = std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).max(1));
        for kind in [DetectionKind::Face, DetectionKind::Pet] {
            let libraries = match self.storage.photo_libraries_unclustered(kind).await {
                Ok(libraries) => libraries,
                Err(error) => {
                    tracing::warn!(%error, "photos: listing libraries to group failed");
                    Vec::new()
                }
            };
            for library in libraries {
                let guard = started(task, &mut run);
                loop {
                    guard.admit(gate).await;
                    match self.incremental(library, kind).await {
                        Ok(true) => {}
                        Ok(false) => {
                            guard.finished(true);
                            break;
                        }
                        Err(error) => {
                            tracing::warn!(%error, "photos: placing new faces failed");
                            guard.finished(false);
                            break;
                        }
                    }
                }
            }
            let states = match self.storage.photo_clustering_states(kind).await {
                Ok(states) => states,
                Err(error) => {
                    tracing::warn!(%error, "photos: reading when people were grouped failed");
                    continue;
                }
            };
            let now = OffsetDateTime::now_utc();
            for state in states.iter().filter(|state| full_due(state, now)) {
                let guard = started(task, &mut run);
                guard.admit(gate).await;
                let outcome = self.full(state.library, kind, threads).await;
                if let Err(error) = &outcome {
                    tracing::warn!(%error, "photos: regrouping people failed");
                }
                guard.finished(outcome.is_ok());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use noflex_core::LibraryId;

    use super::*;

    #[test]
    fn a_full_pass_comes_daily_or_once_strays_gather() {
        let now = OffsetDateTime::now_utc();
        let state = |hours: i64, unplaced: u32, at_full: u32| ClusteringState {
            library: LibraryId::new(),
            full_at: Some(now - time::Duration::hours(hours)),
            unplaced,
            unplaced_at_full: at_full,
        };
        assert!(!full_due(&state(2, 900, 0), now));
        assert!(full_due(&state(2, 1000, 0), now));
        assert!(!full_due(&state(2, 49_000, 40_000), now), "a quarter more");
        assert!(full_due(&state(2, 50_000, 39_000), now));
        assert!(full_due(&state(25, 0, 0), now));
        assert!(full_due(
            &ClusteringState {
                full_at: None,
                ..state(0, 0, 0)
            },
            now
        ));
    }
}
