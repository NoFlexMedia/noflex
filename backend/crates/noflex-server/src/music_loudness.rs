// SPDX-License-Identifier: AGPL-3.0-only
//
// Measures every music track's loudness, for leveling and crossfades. Each
// library a `noflex/loudness` provider is granted gets its tracks' files
// queued for analysis wherever no current measurement is kept, and each
// result is kept (`Storage::keep_media_loudness`), so it outlives the job
// and the queue doesn't recheck it hourly. Sweeps after every scan, when a
// plugin loads or grants change, and hourly; with everything measured a
// sweep is one query per provider.
//
// The analysis worker reads the audio, a turn at a time with the other
// sweeps that read media whole, and gates each step on CPU and disk. This
// only feeds it, holding no turn: one held while waiting on the worker
// would stop the worker reading what it waits for.

use std::{sync::Arc, time::Duration};

use noflex_core::{DomainEvent, DomainEventBus, LibraryId, MediaFileId};
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, InHand, PluginRegistry,
    PressureHandle, RunGuard,
    analysis::{AnalysisError, LOUDNESS},
};
use noflex_storage::{
    Storage,
    canonical::media_source_fingerprint,
    loudness::{LoudnessCandidate, MediaLoudness},
    plugin_analysis::{AnalysisJobId, AnalysisState, AnalysisTarget, AnalysisValue},
};
use time::OffsetDateTime;
use tokio::{
    sync::broadcast::{self, error::RecvError},
    task::JoinHandle,
    time::{Instant, interval_at},
};

/// Files listed at a time.
const PAGE: u32 = 100;
/// Jobs queued at once. The analysis worker steps every queued job in turn
/// and keeps four decodes running, so more would only restart decodes, and
/// leave clients' requests less room.
const IN_FLIGHT: usize = 2;
/// Due work is looked for this often without a scan to prompt it.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// How often a job is read again without a change announced, and the
/// provider checked still granted.
const POLL: Duration = Duration::from_secs(5);
/// How long a file nothing could measure waits to be tried again, in case
/// what failed was passing (its disk away, say).
const UNMEASURABLE_RETRY: time::Duration = time::Duration::days(7);

/// A provider of `noflex/loudness`, its claim's model, and the libraries it
/// measures.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Provider {
    id: String,
    model: String,
    libraries: Vec<LibraryId>,
}

/// A job the sweep queued and waits on.
struct Queued<'a> {
    job: AnalysisJobId,
    candidate: LoudnessCandidate,
    _in_hand: Option<InHand<'a>>,
}

/// The loudness sweep; see the module comment.
pub struct MusicLoudnessWorker {
    storage: Arc<dyn Storage>,
    registry: Arc<PluginRegistry>,
    pressure: PressureHandle,
    task: BackgroundTaskHandle,
}

impl MusicLoudnessWorker {
    /// A sweep over what `registry`'s loudness providers are granted.
    pub fn new(storage: Arc<dyn Storage>, registry: Arc<PluginRegistry>) -> Self {
        Self {
            storage,
            registry,
            pressure: PressureHandle::unmonitored(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::MusicLoudness),
        }
    }

    /// Hold queueing back while the host is short of memory.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    /// Report each sweep's progress through `task`.
    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    /// Sweeps now, after every scan, when a plugin loads, when grants
    /// change, and hourly. Events arriving mid-sweep wait in the bus and
    /// start the next.
    pub fn spawn(self: Arc<Self>, events: &DomainEventBus) -> JoinHandle<()> {
        let bus = events.clone();
        tokio::spawn(async move {
            let mut rx = bus.subscribe();
            let mut grants = self.registry.grants().subscribe();
            let mut tick = interval_at(Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
            self.sweep().await;
            loop {
                tokio::select! {
                    event = rx.recv() => match event {
                        Ok(DomainEvent::ScanCompleted { .. } | DomainEvent::PluginLoaded { .. })
                        | Err(RecvError::Lagged(_)) => {}
                        Ok(_) => continue,
                        Err(RecvError::Closed) => break,
                    },
                    changed = grants.changed() => if changed.is_err() {
                        break;
                    },
                    _ = tick.tick() => {}
                }
                grants.mark_unchanged();
                self.sweep().await;
            }
        })
    }

    /// Every loaded `noflex/loudness` provider with granted libraries, by
    /// plugin id. A library granted to several is measured by the first.
    fn providers(&self) -> Vec<Provider> {
        let grants = self.registry.grants().current();
        let mut taken: Vec<LibraryId> = Vec::new();
        let mut providers = Vec::new();
        for plugin in self.registry.snapshot() {
            let Some(claim) = plugin
                .manifest
                .analysis
                .iter()
                .find(|claim| claim.contract == LOUDNESS && claim.version == 0)
            else {
                continue;
            };
            let libraries: Vec<LibraryId> = grants
                .analysis()
                .get(&plugin.id)
                .into_iter()
                .flatten()
                .filter(|library| !taken.contains(library))
                .copied()
                .collect();
            if libraries.is_empty() {
                continue;
            }
            taken.extend(&libraries);
            providers.push(Provider {
                id: plugin.id,
                model: claim.model.clone(),
                libraries,
            });
        }
        providers
    }

    /// Queue and keep a measurement of every track file that has none.
    pub async fn sweep(&self) {
        let Some(analysis) = self.registry.analysis().cloned() else {
            return;
        };
        let providers = self.providers();
        if providers.is_empty() {
            return;
        }
        // Queueing a job reads only the database; the worker that runs it
        // gates on what it reads.
        let mut gate = self.pressure.gate(&[]);
        let run = self.task.start();
        run.step(BackgroundStep::MeasuringLoudness, None);
        for provider in providers {
            let mut queued: Vec<Queued<'_>> = Vec::new();
            let mut changes = analysis.subscribe_jobs();
            let mut after: Option<MediaFileId> = None;
            let finished = 'pages: loop {
                let page = match self
                    .storage
                    .music_files_missing_loudness(
                        &provider.libraries,
                        &provider.id,
                        &provider.model,
                        OffsetDateTime::now_utc() - UNMEASURABLE_RETRY,
                        after,
                        PAGE,
                    )
                    .await
                {
                    Ok(page) => page,
                    Err(error) => {
                        tracing::warn!(%error, "music loudness: listing tracks failed");
                        break 'pages false;
                    }
                };
                let Some(last) = page.last() else {
                    break 'pages true;
                };
                after = Some(last.file.id);
                for candidate in page {
                    run.admit(&mut gate).await;
                    while queued.len() >= IN_FLIGHT {
                        if !self
                            .settle(&provider, &mut queued, &mut changes, &run)
                            .await
                        {
                            break 'pages false;
                        }
                    }
                    let target = AnalysisTarget {
                        work: candidate.work,
                        edition: candidate.file.edition_id,
                        file: candidate.file.id,
                        track: None,
                        interval: None,
                    };
                    match analysis
                        .submit_service(target, &provider.id, LOUDNESS, 0)
                        .await
                    {
                        Ok(job) => {
                            let work = self.storage.get_work(candidate.work).await.ok().flatten();
                            queued.push(Queued {
                                job,
                                _in_hand: work.as_ref().map(|work| run.take_up(work)),
                                candidate,
                            });
                        }
                        // No audio track or no duration: nothing to measure.
                        Err(AnalysisError::Invalid) => {
                            self.keep((&provider.id, &provider.model), &candidate, None, None)
                                .await;
                            run.finished(false);
                        }
                        // The queue is full of others' jobs; the next sweep
                        // carries on.
                        Err(AnalysisError::Limit) => break 'pages false,
                        // Gone since it was listed, or the provider or file
                        // unavailable now: the next sweep tries again.
                        Err(error @ (AnalysisError::Denied | AnalysisError::Unavailable)) => {
                            tracing::debug!(file = %candidate.file.id, %error,
                                "music loudness: not queued");
                        }
                    }
                }
            };
            while finished && !queued.is_empty() {
                if !self
                    .settle(&provider, &mut queued, &mut changes, &run)
                    .await
                {
                    break;
                }
            }
        }
    }

    /// Wait for a queued job to change, then keep what finished. `false`
    /// when the provider is no longer granted what it was, so the sweep
    /// stops waiting on jobs that won't run.
    async fn settle(
        &self,
        provider: &Provider,
        queued: &mut Vec<Queued<'_>>,
        changes: &mut broadcast::Receiver<AnalysisJobId>,
        run: &RunGuard<'_>,
    ) -> bool {
        let deadline = Instant::now() + POLL;
        loop {
            tokio::select! {
                change = changes.recv() => match change {
                    Ok(id) if queued.iter().any(|q| q.job == id) => break,
                    Ok(_) => continue,
                    Err(RecvError::Lagged(_)) => break,
                    Err(RecvError::Closed) => return false,
                },
                () = tokio::time::sleep_until(deadline) => {
                    if !self.providers().contains(provider) {
                        return false;
                    }
                    break;
                }
            }
        }
        let mut still = Vec::with_capacity(queued.len());
        for waiting in queued.drain(..) {
            let job = match self.storage.analysis_job(waiting.job).await {
                Ok(job) => job,
                Err(error) => {
                    tracing::warn!(%error, "music loudness: reading a job failed");
                    still.push(waiting);
                    continue;
                }
            };
            let file = &waiting.candidate.file;
            let Some(job) = job.filter(|job| {
                job.input.scan == media_source_fingerprint(&file.path, file.size_bytes, file.mtime)
            }) else {
                // Pruned, or measuring bytes other than those listed: the
                // next sweep lists the file again as it is.
                run.finished(false);
                continue;
            };
            match job.state {
                AnalysisState::Queued { .. } => still.push(waiting),
                AnalysisState::Complete(AnalysisValue::Loudness(measured)) => {
                    self.keep(
                        (&provider.id, &job.input.model),
                        &waiting.candidate,
                        Some(measured),
                        Some(job.id),
                    )
                    .await;
                    run.finished(true);
                }
                AnalysisState::Failed => {
                    self.keep(
                        (&provider.id, &job.input.model),
                        &waiting.candidate,
                        None,
                        Some(job.id),
                    )
                    .await;
                    run.finished(false);
                }
                AnalysisState::Complete(AnalysisValue::Opaque(_)) | AnalysisState::Cancelled => {
                    run.finished(false);
                }
            }
        }
        *queued = still;
        true
    }

    /// Keep `value` for `candidate` as a `(provider, model)` measured it,
    /// `None` for a file it couldn't, and drop the job it came from.
    async fn keep(
        &self,
        (provider, model): (&str, &str),
        candidate: &LoudnessCandidate,
        value: Option<noflex_storage::plugin_analysis::Loudness>,
        job: Option<AnalysisJobId>,
    ) {
        let kept = MediaLoudness {
            file: candidate.file.id,
            size_bytes: candidate.file.size_bytes,
            mtime: candidate.file.mtime,
            provider: provider.to_owned(),
            model: model.to_owned(),
            value,
            measured_at: OffsetDateTime::now_utc(),
        };
        if let Err(error) = self.storage.keep_media_loudness(&kept, job).await {
            tracing::warn!(file = %candidate.file.id, %error, "music loudness: keeping failed");
        }
    }
}
