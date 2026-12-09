// SPDX-License-Identifier: AGPL-3.0-only
//
// Live admin status. What the admin screens and the status indicator used to
// poll is read once per tick on the server, however many are watching, and
// pushed to each subscriber only when it changed. A feed reads only while
// someone subscribes, faster while there's work under way, and sooner when a
// domain event says something it shows has started or stopped.

use std::{
    collections::{HashMap, hash_map::Entry},
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use async_graphql::{Context, ID, SimpleObject, connection::Connection};
use futures::{Stream, StreamExt, future::BoxFuture};
use noflex_core::{DomainEvent, DomainEventBus, LibraryId, OptimizedVersionId};
use noflex_plugin_host::{BackgroundTask, BackgroundTasks};
use noflex_scanner::ScanRegistry;
use noflex_storage::{
    ItemPage, Storage,
    domain::{OptimizedVersion, OptimizedVersionStats, OptimizedVersionStatus, ScanState},
};
use tokio::{
    sync::{
        broadcast::{self, error::RecvError},
        watch,
    },
    time::{Instant, sleep_until},
};

use crate::{
    access,
    admin_status::{
        self, AdminStatusService, IndexScanRun, LibraryIndexStatus, LogEntry, LogFilter,
        PluginEventEntry, PluginEventRecord, SearchIndexStatus,
    },
    photo_analysis::{self, PhotoAnalysisModel, PhotoModelState},
    playback,
    playback_session::{ActiveStream, PlaybackSessionService},
};

/// A subscription's stream of feed values.
pub(crate) type Live<T> = Pin<Box<dyn Stream<Item = Arc<T>> + Send + 'static>>;

/// Wait before reading after a waking event, so the event's other consumers
/// (the recorder, the session service) have caught up and a burst of events
/// costs one reading.
const SETTLE: Duration = Duration::from_millis(250);
/// The least time between two readings, however many events arrive.
const MIN_GAP: Duration = Duration::from_secs(1);
/// Until a feed has read anything, how soon it tries again.
const RETRY: Duration = Duration::from_secs(5);

/// How a [`Feed`] reads its value. Built by whichever subscriber starts it,
/// from schema-wide data, so it reads the same for every subscriber.
pub(crate) struct Reader<T> {
    /// One reading. `None` (a failure, logged where it happened) keeps the
    /// last value until the next tick.
    read: Box<dyn Fn() -> BoxFuture<'static, Option<T>> + Send + Sync>,
    /// How long after reading `T` to read again.
    pace: fn(&T) -> Duration,
    events: Option<broadcast::Receiver<DomainEvent>>,
    /// Whether an event should bring the next reading forward.
    wakes: fn(&DomainEvent) -> bool,
}

impl<T> Reader<T> {
    fn new<F, Fut>(read: F, pace: fn(&T) -> Duration) -> Self
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<T>> + Send + 'static,
    {
        Self {
            read: Box::new(move || Box::pin(read())),
            pace,
            events: None,
            wakes: |_| false,
        }
    }

    /// Read again soon after any event `wakes` accepts.
    fn woken_by(mut self, bus: Option<&DomainEventBus>, wakes: fn(&DomainEvent) -> bool) -> Self {
        self.events = bus.map(DomainEventBus::subscribe);
        self.wakes = wakes;
        self
    }

    /// Sleep until `deadline`, or until shortly after a waking event but no
    /// sooner than `earliest`.
    async fn wait(&mut self, deadline: Instant, earliest: Instant) {
        let wakes = self.wakes;
        let Some(events) = self.events.as_mut() else {
            sleep_until(deadline).await;
            return;
        };
        let woken = loop {
            tokio::select! {
                () = sleep_until(deadline) => return,
                event = events.recv() => match event {
                    Ok(event) if wakes(&event) => break true,
                    Ok(_) => {}
                    // Something was missed; it may have mattered.
                    Err(RecvError::Lagged(_)) => break true,
                    Err(RecvError::Closed) => break false,
                },
            }
        };
        if !woken {
            self.events = None;
            sleep_until(deadline).await;
            return;
        }
        sleep_until((Instant::now() + SETTLE).max(earliest).min(deadline)).await;
        // What else arrived meanwhile is covered by this reading.
        while !matches!(
            events.try_recv(),
            Err(broadcast::error::TryRecvError::Empty | broadcast::error::TryRecvError::Closed)
        ) {}
    }
}

/// One value many subscribers watch, read by a single task while any of
/// them is subscribed. Subscribers get the latest value at once, then each
/// value that differs from the last.
pub(crate) struct Feed<T> {
    tx: watch::Sender<Option<Arc<T>>>,
    /// Whether the reading task runs. Locked both to subscribe and for the
    /// task to decide to stop, so a subscriber never joins a stopping feed.
    running: Mutex<bool>,
}

impl<T> Default for Feed<T> {
    fn default() -> Self {
        Self {
            tx: watch::channel(None).0,
            running: Mutex::new(false),
        }
    }
}

impl<T: PartialEq + Send + Sync + 'static> Feed<T> {
    /// Subscribe, starting the reading task with `reader` if it isn't
    /// running. The stream ends only when the subscriber drops it.
    pub(crate) fn subscribe(self: &Arc<Self>, reader: impl FnOnce() -> Reader<T>) -> Live<T> {
        let mut rx = {
            let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            let rx = self.tx.subscribe();
            if !*running {
                *running = true;
                // What the feed read before it last stopped is stale.
                self.tx.send_replace(None);
                tokio::spawn(Arc::clone(self).run(reader()));
            }
            rx
        };
        Box::pin(async_stream::stream! {
            loop {
                let current = rx.borrow_and_update().clone();
                if let Some(value) = current {
                    yield value;
                }
                if rx.changed().await.is_err() {
                    break;
                }
            }
        })
    }

    async fn run(self: Arc<Self>, mut reader: Reader<T>) {
        loop {
            let started = Instant::now();
            if let Some(next) = (reader.read)().await {
                self.tx.send_if_modified(|current| {
                    if current.as_deref() == Some(&next) {
                        return false;
                    }
                    *current = Some(Arc::new(next));
                    true
                });
            }
            let pace = self.tx.borrow().as_deref().map_or(RETRY, reader.pace);
            reader.wait(started + pace, started + MIN_GAP).await;
            let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
            if self.tx.receiver_count() == 0 {
                *running = false;
                return;
            }
        }
    }
}

/// The schema's feeds, one per subscription below.
#[derive(Default)]
pub(crate) struct LiveFeeds {
    activity: Arc<Feed<ServerActivity>>,
    streams: Arc<Feed<Vec<ActiveStream>>>,
    scanners: Arc<Feed<Vec<LibraryIndexStatus>>>,
    search: Arc<Feed<SearchIndexStatus>>,
    versions: Arc<Feed<VersionDigest>>,
    photo_models: Arc<Feed<Vec<PhotoAnalysisModel>>>,
}

/// What the server is busy with, for the status indicator in every
/// administrator's navigation.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct ServerActivity {
    pub database_healthy: bool,
    /// Plugins paused by their circuit breaker after repeated failures.
    pub plugins_paused: u32,
    /// Libraries being scanned, in library order.
    pub scans: Vec<ScanActivity>,
    /// Playbacks in progress, oldest first.
    pub streams: Vec<StreamActivity>,
    pub optimizing: OptimizingActivity,
    /// The host's overall pressure: background work waits above normal.
    pub pressure: noflex_plugin_host::pressure::Level,
    /// The server's background sweeps, running or not, in a fixed order.
    pub tasks: Vec<BackgroundTask>,
}

impl ServerActivity {
    fn busy(&self) -> bool {
        !self.scans.is_empty()
            || !self.streams.is_empty()
            || self.optimizing.running > 0
            || self.tasks.iter().any(|task| task.run.is_some())
    }
}

/// A library scan in flight.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct ScanActivity {
    pub library_id: LibraryId,
    pub library_name: String,
    /// The run observed so far; null while the scan is still looking for
    /// changes.
    pub run: Option<IndexScanRun>,
}

/// A playback in progress.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct StreamActivity {
    pub id: ID,
    /// The viewer's name.
    pub viewer: String,
    /// The work's title; null when the work is gone.
    pub title: Option<String>,
    /// Whether ffmpeg is producing it now, rather than serving the file or
    /// output already finished.
    pub transcoding: bool,
}

/// Optimized versions being made.
#[derive(SimpleObject, Debug, Clone, Default, PartialEq)]
pub struct OptimizingActivity {
    pub running: u32,
    pub queued: u32,
    /// Mean progress of the running ones, 0 to 1, in whole percent so a
    /// change shows only once it's visible.
    pub progress: f64,
}

/// Everything the feeds read, taken from the schema's data.
#[derive(Clone)]
struct Sources {
    storage: Arc<dyn Storage>,
    admin: Arc<dyn AdminStatusService>,
    playback: Option<Arc<dyn PlaybackSessionService>>,
    registry: Option<Arc<ScanRegistry>>,
    events: Option<Arc<DomainEventBus>>,
    tasks: Option<Arc<BackgroundTasks>>,
}

impl Sources {
    fn from_ctx(ctx: &Context<'_>) -> async_graphql::Result<Self> {
        Ok(Self {
            storage: ctx
                .data::<Arc<dyn Storage>>()
                .map_err(|_| async_graphql::Error::new("storage not configured"))?
                .clone(),
            admin: ctx
                .data::<Arc<dyn AdminStatusService>>()
                .map_err(|_| async_graphql::Error::new("admin status not configured"))?
                .clone(),
            playback: ctx.data_opt::<Arc<dyn PlaybackSessionService>>().cloned(),
            registry: ctx.data_opt::<Arc<ScanRegistry>>().cloned(),
            events: ctx.data_opt::<Arc<DomainEventBus>>().cloned(),
            tasks: ctx.data_opt::<Arc<BackgroundTasks>>().cloned(),
        })
    }

    fn events(&self) -> Option<&DomainEventBus> {
        self.events.as_deref()
    }

    async fn activity(&self) -> anyhow::Result<ServerActivity> {
        let status = self.admin.system_status();
        let mut scans = Vec::new();
        for library in self.storage.list_libraries().await? {
            let scan = admin_status::registry_scan(self.registry.as_deref(), library.id).await;
            let run = admin_status::running_scan(&scan, self.admin.active_scan(library.id));
            if run.is_some() || scan.state == ScanState::Running {
                scans.push(ScanActivity {
                    library_id: library.id,
                    library_name: library.name,
                    run,
                });
            }
        }
        let mut streams = Vec::new();
        if let Some(playback) = &self.playback {
            let mut names = HashMap::new();
            let mut titles = HashMap::new();
            for record in playback.active_streams().await? {
                if let Entry::Vacant(slot) = names.entry(record.user_id) {
                    let user = self.storage.get_user(record.user_id).await?;
                    slot.insert(user.map(|u| u.shown_name().to_owned()));
                }
                let Some(viewer) = names[&record.user_id].clone() else {
                    continue;
                };
                let title = match record.work_id {
                    Some(id) => {
                        if let Entry::Vacant(slot) = titles.entry(id) {
                            let work = self.storage.get_work(id).await?;
                            slot.insert(work.map(|w| w.title));
                        }
                        titles[&id].clone()
                    }
                    None => None,
                };
                streams.push(StreamActivity {
                    id: ID(record.id),
                    viewer,
                    title,
                    transcoding: record.transcode.is_some_and(|t| t.status == "running"),
                });
            }
        }
        let stats = self.storage.optimized_version_stats().await?;
        let progress = if stats.running == 0 {
            0.0
        } else {
            let running = self
                .storage
                .optimized_versions_page(Some(OptimizedVersionStatus::Running), stats.running, None)
                .await?
                .items;
            let total: f64 = running.iter().map(|v| f64::from(v.progress)).sum();
            let mean = total / running.len().max(1) as f64;
            (mean * 100.0).round() / 100.0
        };
        Ok(ServerActivity {
            database_healthy: status.server.database.healthy,
            plugins_paused: status.plugins.circuit_open,
            scans,
            streams,
            optimizing: OptimizingActivity {
                running: stats.running,
                queued: stats.queued,
                progress,
            },
            pressure: status.pressure.overall,
            tasks: self
                .tasks
                .as_deref()
                .map(BackgroundTasks::snapshot)
                .unwrap_or_default(),
        })
    }
}

/// Log a failed reading once, where it happened, and keep the last value.
fn logged<T, E: std::fmt::Display>(feed: &'static str, result: Result<T, E>) -> Option<T> {
    result
        .inspect_err(|e| tracing::warn!(feed, error = %e, "live feed: reading failed"))
        .ok()
}

fn playback_event(event: &DomainEvent) -> bool {
    matches!(
        event,
        DomainEvent::PlaybackStarted { .. } | DomainEvent::PlaybackStopped { .. }
    )
}

fn scan_event(event: &DomainEvent) -> bool {
    matches!(
        event,
        DomainEvent::ScanStarted { .. } | DomainEvent::ScanCompleted { .. }
    )
}

fn feeds<'a>(ctx: &Context<'a>) -> async_graphql::Result<&'a LiveFeeds> {
    ctx.data::<Arc<LiveFeeds>>()
        .map(Arc::as_ref)
        .map_err(|_| async_graphql::Error::new("live feeds not configured"))
}

/// Body of the `serverActivity` query.
pub(crate) async fn server_activity(ctx: &Context<'_>) -> async_graphql::Result<ServerActivity> {
    access::require_admin(ctx)?;
    Sources::from_ctx(ctx)?.activity().await.map_err(|e| {
        tracing::warn!(error = %e, "server activity: reading failed");
        async_graphql::Error::new("server activity unavailable")
    })
}

/// Body of the `serverActivity` subscription.
pub(crate) fn server_activity_feed(
    ctx: &Context<'_>,
) -> async_graphql::Result<Live<ServerActivity>> {
    access::require_admin(ctx)?;
    let sources = Sources::from_ctx(ctx)?;
    Ok(feeds(ctx)?.activity.subscribe(|| {
        let events = sources.events.clone();
        Reader::new(
            move || {
                let sources = sources.clone();
                async move { logged("serverActivity", sources.activity().await) }
            },
            |activity| Duration::from_secs(if activity.busy() { 2 } else { 5 }),
        )
        .woken_by(events.as_deref(), |e| playback_event(e) || scan_event(e))
    }))
}

/// Body of the `activeStreams` subscription.
pub(crate) fn active_streams_feed(
    ctx: &Context<'_>,
) -> async_graphql::Result<Live<Vec<ActiveStream>>> {
    access::require_admin(ctx)?;
    let sources = Sources::from_ctx(ctx)?;
    let playback = sources
        .playback
        .clone()
        .ok_or_else(|| async_graphql::Error::new("playback sessions unavailable"))?;
    Ok(feeds(ctx)?.streams.subscribe(|| {
        let storage = sources.storage.clone();
        Reader::new(
            move || {
                let (storage, playback) = (storage.clone(), playback.clone());
                async move {
                    let streams =
                        playback::read_active_streams(storage.as_ref(), playback.as_ref()).await;
                    logged("activeStreams", streams)
                }
            },
            // Transcode progress moves every second while one runs.
            |streams| Duration::from_secs(if streams.is_empty() { 5 } else { 2 }),
        )
        .woken_by(sources.events(), playback_event)
    }))
}

/// Body of the `scannerStatus` subscription.
pub(crate) fn scanner_status_feed(
    ctx: &Context<'_>,
) -> async_graphql::Result<Live<Vec<LibraryIndexStatus>>> {
    access::require_admin(ctx)?;
    let sources = Sources::from_ctx(ctx)?;
    Ok(feeds(ctx)?.scanners.subscribe(|| {
        let events = sources.events.clone();
        Reader::new(
            move || {
                let sources = sources.clone();
                async move {
                    let status = admin_status::read_scanner_status(
                        sources.admin.as_ref(),
                        sources.storage.as_ref(),
                        sources.registry.as_deref(),
                    )
                    .await;
                    logged("scannerStatus", status)
                }
            },
            // Idle, it's roots and watchers that change, and they're slow to.
            |libraries| {
                let scanning = libraries
                    .iter()
                    .any(|l| l.active_scan.is_some() || l.scan.state == ScanState::Running);
                Duration::from_secs(if scanning { 2 } else { 10 })
            },
        )
        .woken_by(events.as_deref(), scan_event)
    }))
}

/// Body of the `searchIndexStatus` subscription.
pub(crate) fn search_index_feed(
    ctx: &Context<'_>,
) -> async_graphql::Result<Live<SearchIndexStatus>> {
    access::require_admin(ctx)?;
    let sources = Sources::from_ctx(ctx)?;
    Ok(feeds(ctx)?.search.subscribe(|| {
        let events = sources.events.clone();
        let admin = sources.admin.clone();
        Reader::new(
            move || {
                let admin = admin.clone();
                async move { logged("searchIndexStatus", admin.search_index_status().await) }
            },
            // Counting the backlog pages through it, so even busy it's unhurried.
            |search| Duration::from_secs(if search.pending_works > 0 { 5 } else { 15 }),
        )
        .woken_by(events.as_deref(), |e| {
            matches!(e, DomainEvent::ScanCompleted { .. })
        })
    }))
}

/// Body of the `photoAnalysisModels` subscription.
pub(crate) fn photo_models_feed(
    ctx: &Context<'_>,
) -> async_graphql::Result<Live<Vec<PhotoAnalysisModel>>> {
    access::require_admin(ctx)?;
    let source = photo_analysis::source(ctx);
    Ok(feeds(ctx)?.photo_models.subscribe(|| {
        Reader::new(
            move || {
                let models = source.as_ref().map(|s| s.pinned()).unwrap_or_default();
                async move { Some(models) }
            },
            // A download's bytes move every second.
            |models| {
                let downloading = models
                    .iter()
                    .any(|m| m.state == PhotoModelState::Downloading);
                Duration::from_secs(if downloading { 1 } else { 5 })
            },
        )
    }))
}

/// Body of the `optimizedVersionStats` subscription.
pub(crate) fn optimized_stats_feed(
    ctx: &Context<'_>,
) -> async_graphql::Result<Live<OptimizedVersionStats>> {
    access::require_admin(ctx)?;
    let versions = optimizing(ctx)?;
    Ok(changes(versions, |digest| {
        let stats = digest.stats.clone();
        async move { Some(stats) }
    }))
}

/// Body of the `optimizedVersions` subscription: the page now, and again
/// whenever the versions change.
pub(crate) fn optimized_versions_feed(
    ctx: &Context<'_>,
    first: Option<i32>,
    after: Option<String>,
) -> async_graphql::Result<VersionPages> {
    access::require_admin(ctx)?;
    let window = crate::paging::Window::new(first, after, 25, 100)?;
    let storage = Sources::from_ctx(ctx)?.storage;
    let resumed = window.after.is_some();
    let pages = changes(optimizing(ctx)?, move |_| {
        let (storage, after) = (storage.clone(), window.after.clone());
        async move {
            let page = storage
                .optimized_versions_page(None, window.first, after)
                .await;
            logged("optimizedVersions", page).map(VersionPage)
        }
    });
    Ok(Box::pin(pages.map(move |page| {
        crate::paging::from_item_page(page.0.clone(), resumed)
    })))
}

/// The pages a subscriber to `optimizedVersions` sees.
pub(crate) type VersionPages =
    Pin<Box<dyn Stream<Item = Connection<String, OptimizedVersion>> + Send + 'static>>;

/// One page of versions, compared by what it shows.
struct VersionPage(ItemPage<OptimizedVersion>);

impl PartialEq for VersionPage {
    fn eq(&self, other: &Self) -> bool {
        self.0.items == other.0.items && self.0.has_next == other.0.has_next
    }
}

/// What tells optimized versions changed, without reading them: how many
/// there are of each kind, and how far along each running one is.
#[derive(PartialEq)]
pub(crate) struct VersionDigest {
    stats: OptimizedVersionStats,
    /// Whole percent, so a change shows only once it's visible.
    running: Vec<(OptimizedVersionId, u8)>,
}

fn optimizing(ctx: &Context<'_>) -> async_graphql::Result<Live<VersionDigest>> {
    let storage = Sources::from_ctx(ctx)?.storage;
    Ok(feeds(ctx)?.versions.subscribe(|| {
        Reader::new(
            move || {
                let storage = storage.clone();
                async move { logged("optimizedVersions", version_digest(storage.as_ref()).await) }
            },
            // Progress moves while one runs; a queue can sit for hours.
            |digest| Duration::from_secs(if digest.stats.running > 0 { 2 } else { 5 }),
        )
    }))
}

async fn version_digest(storage: &dyn Storage) -> anyhow::Result<VersionDigest> {
    let stats = storage.optimized_version_stats().await?;
    let mut running = Vec::new();
    if stats.running > 0 {
        let page = storage
            .optimized_versions_page(Some(OptimizedVersionStatus::Running), stats.running, None)
            .await?;
        running.extend(page.items.into_iter().map(|v| {
            // Clamped to 0..=100 first, so the cast can't truncate.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let percent = (v.progress.clamp(0.0, 1.0) * 100.0).round() as u8;
            (v.id, percent)
        }));
    }
    Ok(VersionDigest { stats, running })
}

/// `read` of each value `feed` pushes, pushed on only when it differs from
/// the last one: a subscriber's own view of a shared feed.
fn changes<S, T, F, Fut>(feed: Live<S>, read: F) -> Live<T>
where
    S: Send + Sync + 'static,
    T: PartialEq + Send + Sync + 'static,
    F: Fn(&S) -> Fut + Send + 'static,
    Fut: Future<Output = Option<T>> + Send,
{
    Box::pin(async_stream::stream! {
        let mut feed = feed;
        let mut last: Option<Arc<T>> = None;
        while let Some(value) = feed.next().await {
            let Some(next) = read(&value).await else { continue };
            if last.as_deref() != Some(&next) {
                let next = Arc::new(next);
                last = Some(Arc::clone(&next));
                yield next;
            }
        }
    })
}

/// The longest a tail holds a burst before sending it on.
const TAIL_GAP: Duration = Duration::from_secs(1);

/// A batch of a ring's newest entries, newest first.
pub(crate) type Tail<T> = Pin<Box<dyn Stream<Item = Vec<T>> + Send + 'static>>;

/// What arrives in a ring of numbered entries: those after `after` at once
/// (or none, without it), then each new batch as the ring grows, at most one
/// per [`TAIL_GAP`]. `head` is the newest entry's number, and `read(seen,
/// newest)` lists those numbered above `seen` up to `newest`, newest first.
/// Nothing reads while the ring is quiet.
fn tail<T, R>(mut head: watch::Receiver<u64>, after: Option<u64>, read: R) -> Tail<T>
where
    T: Send + 'static,
    R: Fn(u64, u64) -> Vec<T> + Send + 'static,
{
    // Taken now, not when the stream is first polled, so "from now on" is
    // from subscribing. A number past the head is from before a restart.
    let newest = *head.borrow_and_update();
    let mut seen = after.filter(|after| *after <= newest).unwrap_or(newest);
    Box::pin(async_stream::stream! {
        loop {
            let newest = *head.borrow_and_update();
            if newest > seen {
                let batch = read(seen, newest);
                seen = newest;
                if !batch.is_empty() {
                    yield batch;
                }
                // Whatever comes meanwhile goes out together.
                tokio::time::sleep(TAIL_GAP).await;
                continue;
            }
            if head.changed().await.is_err() {
                break;
            }
        }
    })
}

/// Walk a newest-first ring from the top down to `seen`, a page at a time.
fn walk<T>(
    seen: u64,
    newest: u64,
    seq: fn(&T) -> u64,
    page: impl Fn(Option<u64>) -> (Vec<T>, bool),
) -> Vec<T> {
    let mut out = Vec::new();
    let mut before = Some(newest + 1);
    loop {
        let (entries, more) = page(before);
        let reached = entries.last().is_none_or(|e| seq(e) <= seen + 1);
        before = entries.last().map(seq);
        out.extend(entries.into_iter().filter(|e| seq(e) > seen));
        if reached || !more {
            return out;
        }
    }
}

/// Body of the `recentLogsAdded` subscription.
pub(crate) fn recent_logs_tail(
    ctx: &Context<'_>,
    after: Option<u64>,
    filter: LogFilter,
) -> async_graphql::Result<Tail<LogEntry>> {
    access::require_admin(ctx)?;
    let admin = Sources::from_ctx(ctx)?.admin;
    Ok(tail(admin.watch_logs(), after, move |seen, newest| {
        let filter = LogFilter {
            after: Some(seen),
            ..filter.clone()
        };
        walk(
            seen,
            newest,
            |e: &LogEntry| e.seq,
            |before| {
                let page = admin.recent_logs(&filter, before, TAIL_PAGE);
                (page.entries, page.has_more)
            },
        )
    }))
}

/// Body of the `pluginEventsAdded` subscription.
pub(crate) fn plugin_events_tail(
    ctx: &Context<'_>,
    after: Option<u64>,
) -> async_graphql::Result<Tail<PluginEventEntry>> {
    access::require_admin(ctx)?;
    let admin = Sources::from_ctx(ctx)?.admin;
    Ok(tail(
        admin.watch_plugin_events(),
        after,
        move |seen, newest| {
            walk(
                seen,
                newest,
                |r: &PluginEventRecord| r.seq,
                |before| {
                    let page = admin.plugin_events(before, TAIL_PAGE);
                    (page.records, page.has_more)
                },
            )
            .into_iter()
            .map(PluginEventEntry::from)
            .collect()
        },
    ))
}

/// Entries read from a ring at a time while catching up.
const TAIL_PAGE: usize = 500;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};

    use futures::StreamExt;
    use tokio::time::sleep;

    use super::*;

    fn counting(reads: Arc<AtomicU32>, value: Arc<AtomicU32>) -> Reader<u32> {
        Reader::new(
            move || {
                reads.fetch_add(1, Ordering::SeqCst);
                let value = value.load(Ordering::SeqCst);
                async move { Some(value) }
            },
            |_| Duration::from_secs(2),
        )
    }

    #[tokio::test(start_paused = true)]
    async fn subscribers_share_one_reading_and_see_only_changes() {
        let feed = Arc::new(Feed::<u32>::default());
        let reads = Arc::new(AtomicU32::new(0));
        let value = Arc::new(AtomicU32::new(1));
        let mut first = feed.subscribe(|| counting(reads.clone(), value.clone()));
        assert_eq!(*first.next().await.expect("value"), 1);
        let mut second = feed.subscribe(|| unreachable!("the feed is running"));
        assert_eq!(*second.next().await.expect("value"), 1);

        // Unchanged readings push nothing.
        sleep(Duration::from_secs(5)).await;
        assert_eq!(reads.load(Ordering::SeqCst), 3);
        value.store(2, Ordering::SeqCst);
        assert_eq!(*first.next().await.expect("value"), 2);
        assert_eq!(*second.next().await.expect("value"), 2);
        assert_eq!(reads.load(Ordering::SeqCst), 4);
    }

    #[tokio::test(start_paused = true)]
    async fn stops_reading_once_nobody_listens_and_restarts_fresh() {
        let feed = Arc::new(Feed::<u32>::default());
        let reads = Arc::new(AtomicU32::new(0));
        let value = Arc::new(AtomicU32::new(1));
        let mut stream = feed.subscribe(|| counting(reads.clone(), value.clone()));
        stream.next().await.expect("value");
        drop(stream);
        sleep(Duration::from_secs(60)).await;
        assert_eq!(reads.load(Ordering::SeqCst), 1, "it stops at the next tick");

        value.store(7, Ordering::SeqCst);
        let mut stream = feed.subscribe(|| counting(reads.clone(), value.clone()));
        assert_eq!(*stream.next().await.expect("value"), 7, "not the stale 1");
    }

    #[tokio::test(start_paused = true)]
    async fn an_event_brings_the_next_reading_forward() {
        let bus = DomainEventBus::new(16);
        let feed = Arc::new(Feed::<u32>::default());
        let reads = Arc::new(AtomicU32::new(0));
        let value = Arc::new(AtomicU32::new(1));
        let mut stream = feed
            .subscribe(|| counting(reads.clone(), value.clone()).woken_by(Some(&bus), scan_event));
        stream.next().await.expect("value");
        sleep(MIN_GAP).await;
        value.store(2, Ordering::SeqCst);
        for _ in 0..5 {
            bus.emit(DomainEvent::ScanStarted {
                library: LibraryId::new(),
                library_name: "Films".into(),
            });
        }
        let started = Instant::now();
        assert_eq!(*stream.next().await.expect("value"), 2);
        assert!(started.elapsed() <= SETTLE, "well before the 2 s tick");
        assert_eq!(reads.load(Ordering::SeqCst), 2, "the burst is one reading");
    }

    /// A ring of numbered entries, `head` its newest, as `tail` reads them.
    fn ring(entries: &Arc<Mutex<Vec<u64>>>) -> impl Fn(u64, u64) -> Vec<u64> + use<> {
        let entries = entries.clone();
        move |seen, newest| {
            let entries = entries.lock().expect("ring");
            walk(
                seen,
                newest,
                |e| *e,
                |before| {
                    // Two at a time, so catching up takes more than one page.
                    let older: Vec<u64> = entries
                        .iter()
                        .rev()
                        .copied()
                        .filter(|e| before.is_none_or(|b| *e < b))
                        .collect();
                    (older.iter().copied().take(2).collect(), older.len() > 2)
                },
            )
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_tail_catches_up_then_sends_bursts_together() {
        let entries = Arc::new(Mutex::new((1..=5).collect::<Vec<u64>>()));
        let (head, rx) = watch::channel(5);
        let mut stream = tail(rx, Some(1), ring(&entries));
        assert_eq!(stream.next().await, Some(vec![5, 4, 3, 2]));

        let push = |n: u64| {
            entries.lock().expect("ring").push(n);
            head.send_replace(n);
        };
        push(6);
        push(7);
        sleep(TAIL_GAP / 2).await;
        push(8);
        let started = Instant::now();
        assert_eq!(stream.next().await, Some(vec![8, 7, 6]), "one batch");
        assert!(started.elapsed() <= TAIL_GAP);
    }

    #[tokio::test(start_paused = true)]
    async fn a_tail_without_a_start_or_from_another_run_begins_now() {
        let entries = Arc::new(Mutex::new((1..=3).collect::<Vec<u64>>()));
        let (head, rx) = watch::channel(3);
        // 90 is past the head: the server restarted since the client read it.
        let mut stream = tail(rx, Some(90), ring(&entries));
        entries.lock().expect("ring").push(4);
        head.send_replace(4);
        assert_eq!(stream.next().await, Some(vec![4]));
        drop(head);
        assert_eq!(stream.next().await, None, "ends with the ring");
    }
}
