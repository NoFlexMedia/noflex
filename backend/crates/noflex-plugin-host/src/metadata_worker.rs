// SPDX-License-Identifier: AGPL-3.0-only
//
// Background metadata worker: after every scan (and at startup and
// hourly) it matches unidentified works against the metadata providers,
// backfills provider artwork for identified works that have none, and asks
// each ratings plugin about the identified works it hasn't rated, which a
// plugin loaded after they were identified otherwise never would. It runs
// apart from the scan, so scans never wait on provider round trips. Works
// that found no match or no art are parked in memory for a day rather than
// re-asked every sweep; a ratings plugin that can't answer for now
// (rate-limited, no key) is left until the next. A rate-limited metadata or
// image provider is waited out when it asks for a short pause, and otherwise
// ends that pass, without parking the work it couldn't answer for.
//
// A scan's new works are matched while it goes on, too: the first one wakes
// the worker, which lets a few seconds' more arrive and then sweeps for
// matches alone, and whatever arrives meanwhile wakes it again.
//
// Matching is mostly waiting on providers, so the identify pass keeps
// several works in flight. The first season of a series, and the first
// episode of a season, goes ahead of its siblings: it loads what a provider
// keeps for the rest (TheTVDB lists the season's episodes once), so they
// don't all ask for it at the same moment.
//
// Last, providers that fill in what a match left empty (a book's series)
// are asked about each work matched or refreshed since, from the store's
// queue. A match outside a sweep (an administrator's refresh) wakes the
// worker for that alone, unless a scan is under way: its end sweeps them.

use std::{
    collections::HashMap,
    ops::ControlFlow,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures::{FutureExt, StreamExt};
use noflex_core::{
    WorkId, WorkKind,
    events::{DomainEvent, DomainEventBus},
};
use noflex_storage::{
    ListWorksQuery, SortOrder,
    domain::{ImageSource, Work},
};
use time::OffsetDateTime;
use tokio::{
    sync::{broadcast::error::RecvError, mpsc},
    task::JoinHandle,
    time::{Duration, Instant, interval_at},
};

use crate::{
    BackgroundGate, HookKind, PluginId,
    background::{BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, RunGuard},
    metadata_service::{AutoIdentify, FillIn, MetadataError, MetadataService, RatingsFetch},
    pressure::Resource,
};

const SWEEP_PAGE: u32 = 200;
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(24 * 60 * 60);
/// The longest pause a rate-limited provider asks for that a pass waits
/// out; past it, the pass ends.
const MAX_RATE_LIMIT_WAIT: Duration = Duration::from_secs(60);
/// Pauses waited out for one work; another ends the pass.
const RATE_LIMIT_WAITS: u32 = 3;
/// Works the identify pass matches at once. Each spends most of its time on
/// a provider's round trips; the providers pace what they send (TheTVDB at
/// ~20 requests a second), so more would only queue there.
const MATCHING_AT_ONCE: usize = 8;
/// Works filled in at once. Each asks the same few providers in turn, and
/// those pace themselves (Wikidata and ISFDB at a request a second or
/// slower), so more would only queue there.
const FILLING_AT_ONCE: usize = 4;
/// The most queued works one pass reads; the rest wait for the next.
const FILL_PAGE: u32 = 50_000;
/// How long the worker lets a scan's new works gather before matching them.
const SCAN_SETTLE: Duration = Duration::from_secs(5);

/// Identification order: a season or episode matches through its
/// series, so parents go first.
const TIERS: [(&[WorkKind], BackgroundStep); 3] = [
    (
        &[
            WorkKind::Movie,
            WorkKind::Series,
            WorkKind::Artist,
            WorkKind::Album,
            WorkKind::AudioBook,
            WorkKind::Book,
        ],
        BackgroundStep::MatchingTitles,
    ),
    (&[WorkKind::Season], BackgroundStep::MatchingSeasons),
    (&[WorkKind::Episode], BackgroundStep::MatchingEpisodes),
];

/// Spawn the worker and its bus forwarder. Both live until aborted; a
/// closed bus only ends event triggering. Every pass re-checks for
/// metadata/image plugins, so a hot-reloaded provider is picked up
/// without a restart.
pub fn spawn_metadata_worker(
    service: Arc<MetadataService>,
    events: &DomainEventBus,
    task: BackgroundTaskHandle,
) -> JoinHandle<()> {
    let (tx, rx) = mpsc::channel::<()>(8);
    let fill_wake = service.fill_wake();
    // One pending wake-up stands for any number of new works.
    let (added_tx, added) = mpsc::channel::<()>(1);
    tokio::spawn(forward_events(
        events.clone(),
        service.clone(),
        tx.clone(),
        added_tx,
    ));
    tokio::spawn(worker(
        MetadataWorker::new(service).with_task(task),
        rx,
        added,
        fill_wake,
        tx,
    ))
}

async fn forward_events(
    bus: DomainEventBus,
    service: Arc<MetadataService>,
    tx: mpsc::Sender<()>,
    added: mpsc::Sender<()>,
) {
    let mut rx = bus.subscribe();
    let indexing = service.indexing();
    loop {
        match rx.recv().await {
            Ok(DomainEvent::ScanStarted { library, .. }) => {
                indexing.scan_started(library, OffsetDateTime::now_utc());
            }
            Ok(DomainEvent::WorkAdded { .. }) => {
                // Full means a wake-up is already pending.
                let _ = added.try_send(());
            }
            Ok(DomainEvent::ScanCompleted { library, .. }) => {
                // Ahead of the scan ending, so nothing goes quiet between the two.
                if service.has_exporters(HookKind::Metadata) {
                    indexing.sweep_begun();
                }
                indexing.scan_finished(library);
                // A full channel already holds a pending sweep.
                if tx.try_send(()).is_err() {
                    indexing.sweep_ended();
                }
            }
            Ok(_) => {}
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(missed, "metadata worker lagged; events dropped");
                indexing.forget_scans();
            }
            Err(RecvError::Closed) => break,
        }
    }
}

async fn worker(
    worker: MetadataWorker,
    mut rx: mpsc::Receiver<()>,
    mut added: mpsc::Receiver<()>,
    fill_wake: Arc<tokio::sync::Notify>,
    // Keeps `rx` open after the forwarder exits so the hourly tick lives on.
    _keepalive: mpsc::Sender<()>,
) {
    let mut tick = interval_at(Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
    worker.run_sweep().await;
    loop {
        tokio::select! {
            message = rx.recv() => match message {
                Some(()) => {
                    worker.sweep(Sweep::AfterScan).await;
                }
                None => break,
            },
            Some(()) = added.recv() => {
                // A scan that ends meanwhile sweeps them at once.
                tokio::select! {
                    message = rx.recv() => match message {
                        Some(()) => {
                            worker.sweep(Sweep::AfterScan).await;
                        }
                        None => break,
                    },
                    () = tokio::time::sleep(SCAN_SETTLE) => {
                        worker.sweep(Sweep::DuringScan).await;
                    }
                }
            }
            () = fill_wake.notified() => {
                if !worker.service.indexing().scanning() {
                    worker.sweep(Sweep::FillIn).await;
                }
            }
            _ = tick.tick() => {
                worker.run_sweep().await;
            }
        }
    }
}

/// Totals of one [`MetadataWorker::run_sweep`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Works matched, fetched and applied.
    pub identified: u32,
    /// Works searched without a confident match (then parked).
    pub unmatched: u32,
    /// Provider images stored by the artwork backfill.
    pub artwork_written: u32,
    /// Works a ratings plugin rated for the first time, once per plugin.
    pub rated: u32,
    /// Works another provider filled in something on.
    pub filled: u32,
}

/// One sweep's logic, separate from the scheduling so tests can drive it.
pub struct MetadataWorker {
    service: Arc<MetadataService>,
    identify_backoff: std::sync::Mutex<HashMap<WorkId, Instant>>,
    art_backoff: std::sync::Mutex<HashMap<WorkId, Instant>>,
    rating_backoff: std::sync::Mutex<HashMap<(PluginId, WorkId), Instant>>,
    /// Each work waits here while the host is under pressure; a sweep is
    /// background work, however soon after a scan it runs.
    gate: tokio::sync::Mutex<BackgroundGate>,
    task: BackgroundTaskHandle,
}

impl MetadataWorker {
    /// A worker with empty backoff memory.
    pub fn new(service: Arc<MetadataService>) -> Self {
        Self {
            gate: tokio::sync::Mutex::new(service.pressure().gate(&[Resource::Network])),
            service,
            identify_backoff: Default::default(),
            art_backoff: Default::default(),
            rating_backoff: Default::default(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::Metadata),
        }
    }

    /// Report each sweep's progress through `task`.
    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    /// Identify what can be identified, then backfill missing provider art,
    /// then ratings. Storage errors end the affected pass early and are
    /// logged.
    pub async fn run_sweep(&self) -> SweepReport {
        self.sweep(Sweep::Scheduled).await
    }

    /// [`Self::run_sweep`], or as much of it as `why` calls for.
    async fn sweep(&self, why: Sweep) -> SweepReport {
        let mut report = SweepReport::default();
        let run = self.task.start();
        if why != Sweep::FillIn && self.service.has_exporters(HookKind::Metadata) {
            self.service.indexing().sweep_begun();
            self.identify_pass(&run, &mut report, why).await;
            self.service.indexing().sweep_ended();
        }
        // Artwork and ratings don't hold up a title's details.
        if why == Sweep::AfterScan {
            self.service.indexing().sweep_ended();
        }
        // While a scan goes on they wait for its end, which sweeps them all.
        let rest = !matches!(why, Sweep::DuringScan | Sweep::FillIn);
        if rest && self.service.has_exporters(HookKind::Image) {
            self.artwork_pass(&run, &mut report).await;
        }
        if rest && self.service.has_exporters(HookKind::Ratings) {
            self.ratings_pass(&run, &mut report).await;
        }
        // After artwork: a first scan's covers matter more than its series.
        if why != Sweep::DuringScan && self.service.has_fillers() {
            self.fill_pass(&run, &mut report).await;
        }
        if report != SweepReport::default() {
            tracing::info!(
                identified = report.identified,
                unmatched = report.unmatched,
                artwork = report.artwork_written,
                rated = report.rated,
                filled = report.filled,
                "metadata sweep finished"
            );
        }
        report
    }

    async fn identify_pass(&self, run: &RunGuard<'_>, report: &mut SweepReport, why: Sweep) {
        let storage = self.service.storage().clone();
        let libraries = match storage.list_libraries().await {
            Ok(libraries) => libraries,
            Err(error) => {
                tracing::warn!(%error, "metadata sweep: listing libraries failed");
                return;
            }
        };
        for (kinds, step) in TIERS {
            // Gathered up front so the step knows its size. A work a user
            // identifies meanwhile is skipped when its turn comes.
            let mut works = Vec::new();
            for library in &libraries {
                let mut cursor = None;
                loop {
                    let page = match storage
                        .list_works(&ListWorksQuery {
                            library: Some(library.id),
                            kinds: kinds.to_vec(),
                            recursive: true,
                            sort: SortOrder::DateAddedAsc,
                            limit: SWEEP_PAGE,
                            cursor,
                            ..Default::default()
                        })
                        .await
                    {
                        Ok(page) => page,
                        Err(error) => {
                            tracing::warn!(library = %library.id, %error, "metadata sweep: listing works failed");
                            break;
                        }
                    };
                    cursor = page.next_cursor();
                    works.extend(page.items.into_iter().filter(|w| {
                        self.service.needs_match(w) && !backed_off(&self.identify_backoff, &w.id)
                    }));
                    if cursor.is_none() {
                        break;
                    }
                }
            }
            run.step(step, u32::try_from(works.len()).ok());
            if self.identify_all(&works, run, report, why).await.is_break() {
                return;
            }
        }
    }

    /// Match `works`, [`MATCHING_AT_ONCE`] at a time, each after the first of
    /// its parent's. `Break` when a provider can't answer for longer than the
    /// pass waits: no more are started, and those under way finish.
    async fn identify_all(
        &self,
        works: &[Work],
        run: &RunGuard<'_>,
        report: &mut SweepReport,
        why: Sweep,
    ) -> ControlFlow<()> {
        let mut firsts: HashMap<WorkId, Arc<tokio::sync::Mutex<bool>>> = HashMap::new();
        let stop = AtomicBool::new(false);
        let stop = &stop;
        let mut jobs = Vec::with_capacity(works.len());
        for work in works {
            let first = work
                .parent_id
                .map(|parent| Arc::clone(firsts.entry(parent).or_default()));
            let job = async move {
                // Siblings wait while the first is matched; it holds this
                // until it has been.
                let mut warm = match &first {
                    Some(first) => Some(first.lock().await),
                    None => None,
                };
                if warm.as_deref().is_some_and(|warmed| *warmed) {
                    warm = None;
                }
                self.yield_to_host(run).await;
                if stop.load(Ordering::Relaxed) {
                    return None;
                }
                let _in_hand = run.take_up(work);
                let outcome = self.identify_one(work, run, why).await;
                if let Some(warmed) = warm.as_mut() {
                    **warmed = true;
                }
                if outcome.is_break() {
                    stop.store(true, Ordering::Relaxed);
                }
                Some(outcome)
            };
            jobs.push(job.boxed());
        }
        let mut matching = futures::stream::iter(jobs).buffer_unordered(MATCHING_AT_ONCE);
        while let Some(outcome) = matching.next().await {
            match outcome {
                Some(ControlFlow::Continue(Some(Matched::Identified))) => report.identified += 1,
                Some(ControlFlow::Continue(Some(Matched::Unmatched))) => report.unmatched += 1,
                Some(ControlFlow::Continue(None) | ControlFlow::Break(())) | None => {}
            }
        }
        if stop.load(Ordering::Relaxed) {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }

    /// What became of `work`, when it was matched or found unmatched.
    /// `Break` when a provider can't answer for longer than the pass waits.
    async fn identify_one(
        &self,
        work: &Work,
        run: &RunGuard<'_>,
        why: Sweep,
    ) -> ControlFlow<(), Option<Matched>> {
        let mut waits = 0;
        let answer = loop {
            match self.service.auto_identify(work.id).await {
                Ok(AutoIdentify::Deferred {
                    provider,
                    retry_after_secs,
                }) => {
                    // Not an answer, so neither parked nor marked asked.
                    wait_out(&provider, retry_after_secs, &mut waits, "identify").await?;
                }
                answer => break answer,
            }
        };
        let matched = match &answer {
            Ok(AutoIdentify::Matched { provider, .. }) => {
                tracing::debug!(work = %work.id, provider = %provider.0, "auto-identified");
                Some(Matched::Identified)
            }
            // The series isn't identified yet; it may be next sweep.
            Ok(AutoIdentify::Skipped | AutoIdentify::Deferred { .. }) => None,
            Ok(AutoIdentify::NoMatch) => {
                park(&self.identify_backoff, work.id);
                Some(Matched::Unmatched)
            }
            Err(error) => {
                tracing::warn!(work = %work.id, %error, "auto-identify failed");
                park(&self.identify_backoff, work.id);
                None
            }
        };
        // Mid-scan, a work skipped for its series not being matched yet is
        // still to be matched once it is.
        let pending = why == Sweep::DuringScan && matches!(answer, Ok(AutoIdentify::Skipped));
        if !matches!(answer, Ok(AutoIdentify::Matched { .. })) && !pending {
            self.service.indexing().asked(work.id);
        }
        run.finished(answer.is_ok());
        ControlFlow::Continue(matched)
    }

    async fn artwork_pass(&self, run: &RunGuard<'_>, report: &mut SweepReport) {
        let storage = self.service.storage().clone();
        run.step(BackgroundStep::FetchingArtwork, None);
        let mut cursor = None;
        loop {
            let page = match storage
                .identified_works_missing_image_source(ImageSource::Provider, SWEEP_PAGE, cursor)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "artwork sweep listing failed");
                    return;
                }
            };
            for work in &page.items {
                if backed_off(&self.art_backoff, &work.id) {
                    continue;
                }
                self.yield_to_host(run).await;
                run.working_on(Some(work));
                let mut waits = 0;
                let answer = loop {
                    match self.service.backfill_artwork(work).await {
                        Err(MetadataError::RateLimited {
                            provider,
                            retry_after_secs,
                        }) => {
                            let provider = PluginId(provider);
                            if wait_out(&provider, retry_after_secs, &mut waits, "artwork")
                                .await
                                .is_break()
                            {
                                return;
                            }
                        }
                        answer => break answer,
                    }
                };
                run.working_on(None);
                run.finished(answer.is_ok());
                match answer {
                    Ok(0) => park(&self.art_backoff, work.id),
                    Ok(written) => report.artwork_written += written,
                    Err(error) => {
                        tracing::warn!(work = %work.id, %error, "artwork backfill failed");
                        park(&self.art_backoff, work.id);
                    }
                }
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => return,
            }
        }
    }

    /// Fill in each queued work, [`FILLING_AT_ONCE`] at a time, until the
    /// queue is through, a provider can't answer for longer than the pass
    /// waits, or a scan starts (its end sweeps the rest). A work leaves the
    /// queue once every provider has answered or failed for it.
    async fn fill_pass(&self, run: &RunGuard<'_>, report: &mut SweepReport) {
        let storage = self.service.storage().clone();
        let queued = match storage.queued_work_fills(FILL_PAGE).await {
            Ok(queued) => queued,
            Err(error) => {
                tracing::warn!(%error, "fill-in sweep: reading the queue failed");
                return;
            }
        };
        if queued.is_empty() {
            return;
        }
        run.step(
            BackgroundStep::FillingInDetails,
            u32::try_from(queued.len()).ok(),
        );
        let stop = AtomicBool::new(false);
        let stop = &stop;
        let storage = &storage;
        let jobs = queued.into_iter().map(|entry| {
            async move {
                self.yield_to_host(run).await;
                if stop.load(Ordering::Relaxed) || self.service.indexing().scanning() {
                    stop.store(true, Ordering::Relaxed);
                    return false;
                }
                let work = match storage.get_work(entry.work).await {
                    Ok(Some(work)) => work,
                    // Gone: its queue entry went with it.
                    Ok(None) => return false,
                    Err(error) => {
                        tracing::warn!(work = %entry.work, %error, "fill-in sweep: reading the work failed");
                        return false;
                    }
                };
                let _in_hand = run.take_up(&work);
                let mut waits = 0;
                let answer = loop {
                    match self.service.fill_in(work.id).await {
                        Ok(FillIn::Deferred {
                            provider,
                            retry_after_secs,
                        }) => {
                            if wait_out(&provider, retry_after_secs, &mut waits, "fill-in")
                                .await
                                .is_break()
                            {
                                stop.store(true, Ordering::Relaxed);
                                return false;
                            }
                        }
                        answer => break answer,
                    }
                };
                if let Err(error) = &answer {
                    tracing::warn!(work = %work.id, %error, "fill-in failed");
                }
                // A failure would only fail again; the next match queues it anew.
                if let Err(error) = storage.finish_work_fill(entry).await {
                    tracing::warn!(work = %work.id, %error, "fill-in sweep: finishing failed");
                }
                run.finished(answer.is_ok());
                matches!(answer, Ok(FillIn::Filled(n)) if n > 0)
            }
            .boxed()
        });
        let mut filling = futures::stream::iter(jobs).buffer_unordered(FILLING_AT_ONCE);
        while let Some(filled) = filling.next().await {
            if filled {
                report.filled += 1;
            }
        }
    }

    async fn yield_to_host(&self, run: &RunGuard<'_>) {
        run.admit(&mut *self.gate.lock().await).await;
    }

    async fn ratings_pass(&self, run: &RunGuard<'_>, report: &mut SweepReport) {
        run.step(BackgroundStep::FetchingRatings, None);
        for plugin in self.service.ratings_plugins() {
            self.rate_unrated(&plugin, run, report).await;
        }
    }

    /// Ask `plugin` about every identified work it hasn't rated, until it
    /// can't answer for now.
    async fn rate_unrated(
        &self,
        plugin: &crate::LoadedPlugin,
        run: &RunGuard<'_>,
        report: &mut SweepReport,
    ) {
        let storage = self.service.storage().clone();
        let mut cursor = None;
        loop {
            let page = match storage
                .identified_works_unrated_by(&plugin.id.0, SWEEP_PAGE, cursor)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(plugin = %plugin.id.0, %error, "ratings sweep listing failed");
                    return;
                }
            };
            for work in &page.items {
                let key = (plugin.id.clone(), work.id);
                if backed_off(&self.rating_backoff, &key) {
                    continue;
                }
                self.yield_to_host(run).await;
                run.working_on(Some(work));
                let answer = self.service.rate(plugin, work).await;
                run.working_on(None);
                match answer {
                    RatingsFetch::Stored => {
                        report.rated += 1;
                        run.finished(true);
                    }
                    RatingsFetch::Failed => {
                        park(&self.rating_backoff, key);
                        run.finished(false);
                    }
                    RatingsFetch::Unavailable => {
                        tracing::info!(plugin = %plugin.id.0,
                            "ratings sweep: plugin can't answer for now; the rest waits for the next sweep");
                        return;
                    }
                }
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => return,
            }
        }
    }
}

/// Sleep out the pause `provider` asked for, when it is short and this work
/// hasn't already waited [`RATE_LIMIT_WAITS`] times; `Break` otherwise.
async fn wait_out(
    provider: &PluginId,
    retry_after_secs: u32,
    waits: &mut u32,
    pass: &str,
) -> ControlFlow<()> {
    let wait = Duration::from_secs(u64::from(retry_after_secs.max(1)));
    if *waits >= RATE_LIMIT_WAITS || wait > MAX_RATE_LIMIT_WAIT {
        tracing::info!(plugin = %provider.0, retry_after_secs, pass,
            "metadata sweep: provider rate-limited; the rest waits for the next sweep");
        return ControlFlow::Break(());
    }
    *waits += 1;
    tracing::debug!(plugin = %provider.0, retry_after_secs, pass,
        "metadata sweep: provider rate-limited; waiting it out");
    tokio::time::sleep(wait).await;
    ControlFlow::Continue(())
}

/// What started a [`MetadataWorker::sweep`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sweep {
    /// At start, hourly, or by a test.
    Scheduled,
    /// A scan's end, which claimed its works were being matched until the
    /// identify pass is over.
    AfterScan,
    /// A scan still under way added works: matching only, as artwork and
    /// ratings wait for the scan's end.
    DuringScan,
    /// Works were queued to fill in outside a sweep: that alone.
    FillIn,
}

/// How [`MetadataWorker::identify_one`] left a work, for the report.
enum Matched {
    Identified,
    Unmatched,
}

fn backed_off<K: Eq + std::hash::Hash>(
    map: &std::sync::Mutex<HashMap<K, Instant>>,
    key: &K,
) -> bool {
    let Ok(mut map) = map.lock() else {
        return false;
    };
    match map.get(key) {
        Some(until) if *until > Instant::now() => true,
        Some(_) => {
            map.remove(key);
            false
        }
        None => false,
    }
}

fn park<K: Eq + std::hash::Hash>(map: &std::sync::Mutex<HashMap<K, Instant>>, key: K) {
    if let Ok(mut map) = map.lock() {
        map.insert(key, Instant::now() + FAILURE_BACKOFF);
    }
}
