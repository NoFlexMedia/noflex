// SPDX-License-Identifier: AGPL-3.0-only
//
// What the server's own background sweeps are doing, so an administrator can
// see why a title still says it's finding details: which sweep is running,
// how far it is through what it found to do, the title in hand, and whether
// it's held back while the host is busy. In memory; a restart starts every
// sweep again anyway.

use std::sync::{Arc, Mutex, PoisonError};

use async_graphql::{Enum, SimpleObject};
use noflex_core::{
    WorkId,
    turns::{Turn, Turns, Wait},
};
use noflex_storage::domain::Work;
use time::OffsetDateTime;

use crate::BackgroundGate;

/// One of the server's background sweeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Enum)]
pub enum BackgroundTaskKind {
    /// Matching new titles with metadata providers, then filling in
    /// provider artwork and ratings.
    Metadata,
    /// Generating episode thumbnails where the files bring none.
    EpisodeThumbnails,
    /// Generating posters and backdrops for films nothing else has art for.
    MovieArt,
    /// Rendering the seek-bar previews.
    Trickplay,
    /// Finding intros, recaps and credits.
    Segments,
    /// Asking marker providers (TheIntroDB, ...) for intros, recaps and
    /// credits.
    SegmentProviders,
    /// Handing approved requests to acquisition services and following
    /// them until the library plays them.
    Requests,
    /// Running granted media analysis providers.
    MediaAnalysis,
    /// Measuring music tracks' loudness, for leveling and crossfades,
    /// through the media analysis queue.
    MusicLoudness,
    /// Hearing music tracks with a sound model, for music that sounds
    /// alike, searching music by its sound, and moods and styles.
    MusicSonic,
    /// Reading music tracks' waveforms, for players' seek bars.
    MusicWaveforms,
    /// Bringing Google Takeouts and attached folders into Photos libraries.
    PhotoImports,
    /// Making thumbnails and previews for Photos libraries.
    PhotoPictures,
    /// Making the storage saver's copies of photos and videos, and
    /// discarding originals once they're due.
    PhotoOptimize,
    /// Rendering photos' edits.
    PhotoEdits,
    /// Reading people's photos for search, faces, pets, text, labels and
    /// places. Never names a photo: they're their owners' alone.
    PhotoAnalysis,
    /// Grouping the faces and animals analysis finds into people and pets.
    PhotoPeople,
    /// Clearing photo uploads abandoned part way.
    PhotoUploads,
    /// Deleting photos trashed long enough ago.
    PhotoTrash,
    /// Encrypting or decrypting a Photos library's files on disk after its
    /// owner changed whether they're encrypted.
    PhotoEncryption,
    /// Removing what deleted accounts left behind: their activity and
    /// files on disk.
    AccountPurge,
    /// Removing expired plugin notifications and idle delivery cursors.
    PluginEventRetention,
}

impl BackgroundTaskKind {
    /// Its place in line for a turn at reading media ([`Turns`]): lowest
    /// first. Pictures a library shows go first, being quick and the first
    /// thing anyone sees; sweeps of the same rank alternate item by item.
    pub fn turn_rank(self) -> u8 {
        match self {
            Self::EpisodeThumbnails | Self::MovieArt => 0,
            _ => 1,
        }
    }
}

/// What a run is waiting for before its next item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum BackgroundWait {
    /// A library scan to finish, so titles land before the work on them.
    Scan,
    /// Another sweep's turn at reading media to end.
    Turn,
    /// The host to quiet down.
    Host,
}

/// What a run is doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Enum)]
pub enum BackgroundStep {
    /// Films, series, artists, albums and audiobooks.
    MatchingTitles,
    MatchingSeasons,
    MatchingEpisodes,
    FetchingArtwork,
    FetchingRatings,
    /// Asking more providers for what a title's match left empty, such as
    /// a book's series.
    FillingInDetails,
    EpisodeThumbnails,
    MovieArt,
    Trickplay,
    /// Fingerprinting episodes' audio.
    AudioPrints,
    /// Comparing a series' episodes for intros, recaps and credits.
    DetectingSegments,
    /// Reading the picture for end credits.
    ReadingCredits,
    /// Asking marker providers about films and episodes.
    FetchingMarkers,
    /// Submitting and syncing requests with acquisition services.
    SyncingRequests,
    /// Checking requests against what the library now holds.
    CheckingRequests,
    /// Advancing media analysis jobs by one checkpoint.
    AnalysingMedia,
    /// Measuring music tracks' loudness.
    MeasuringLoudness,
    /// Hearing music tracks with the sound model.
    AnalysingMusic,
    /// Reading music tracks' waveforms.
    ReadingWaveforms,
    /// Reading what an import holds and pairing Takeout's sidecars.
    ListingPhotos,
    /// Sealing and adding an import's photos and videos.
    ImportingPhotos,
    /// Making photos' and videos' thumbnails and previews.
    PhotoPictures,
    /// Making optimized copies of photos and videos.
    PhotoOptimizing,
    /// Checking optimized copies and discarding the originals they replace.
    PhotoDiscarding,
    /// Rendering photos as they were edited.
    PhotoEditing,
    /// Running Photos' models over new photos.
    AnalysingPhotos,
    /// Grouping faces and pets into people and pets.
    GroupingFaces,
    /// Removing photo uploads nobody finished.
    ClearingUploads,
    /// Deleting expired photos from the trash.
    EmptyingTrash,
    /// Writing a library's photos again, encrypted or not.
    ConvertingPhotos,
    /// Removing a deleted account's activity and files.
    PurgingAccounts,
    /// Removing expired plugin event delivery state.
    PruningPluginEvents,
}

/// A sweep and how it's going.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct BackgroundTask {
    pub kind: BackgroundTaskKind,
    /// The run under way; null while the sweep is idle.
    pub run: Option<BackgroundRun>,
    /// The last finished run that handled anything. A run with nothing to
    /// do leaves it as it was.
    pub last_run: Option<BackgroundRunSummary>,
}

/// A sweep's run in progress.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct BackgroundRun {
    pub started_at: OffsetDateTime,
    /// Null until the run has found what to do first.
    pub step: Option<BackgroundStep>,
    /// Items the step has finished with, failures included.
    pub step_done: u32,
    /// Items the step set out to do; null when it finds them as it goes.
    pub step_total: Option<u32>,
    /// Items the run has finished with, over every step.
    pub done: u32,
    /// Of `done`, those that failed. They're retried after a day.
    pub failed: u32,
    /// When the run began waiting before its next item. Waiting for the
    /// host, it runs one item anyway after `backgroundPriority.maxDeferSecs`
    /// (six times that while critical).
    pub waiting_since: Option<OffsetDateTime>,
    /// What it's waiting for, while it waits.
    pub waiting_for: Option<BackgroundWait>,
    /// The title in hand, as it was when the run took it up: the latest
    /// one taken up while it has several. Null between items.
    pub work: Option<Work>,
    /// Every title in hand, in the order they were taken up.
    #[graphql(skip)]
    in_hand: Vec<Work>,
}

/// A sweep's finished run.
#[derive(SimpleObject, Debug, Clone, PartialEq)]
pub struct BackgroundRunSummary {
    pub started_at: OffsetDateTime,
    pub finished_at: OffsetDateTime,
    pub done: u32,
    pub failed: u32,
}

/// Every sweep's [`BackgroundTaskHandle`], read for `serverActivity`.
#[derive(Default)]
pub struct BackgroundTasks {
    tasks: Mutex<Vec<Arc<Mutex<BackgroundTask>>>>,
    events: Option<noflex_core::DomainEventBus>,
}

impl BackgroundTasks {
    /// Announce aggregate completions of automatable sweeps, not personal Photos work.
    pub fn with_events(mut self, events: noflex_core::DomainEventBus) -> Self {
        self.events = Some(events);
        self
    }

    /// A handle for one sweep to report through. Registering a kind twice
    /// lists it twice.
    pub fn register(&self, kind: BackgroundTaskKind) -> BackgroundTaskHandle {
        let mut handle = BackgroundTaskHandle::unlisted(kind);
        handle.events = self.events.clone();
        lock(&self.tasks).push(handle.task.clone());
        handle
    }

    /// Every registered sweep, in [`BackgroundTaskKind`] order.
    pub fn snapshot(&self) -> Vec<BackgroundTask> {
        let mut tasks: Vec<BackgroundTask> = lock(&self.tasks)
            .iter()
            .map(|task| lock(task).clone())
            .collect();
        tasks.sort_by_key(|task| task.kind);
        tasks
    }
}

/// One sweep's side of [`BackgroundTasks`]. Cheap to clone.
#[derive(Clone)]
pub struct BackgroundTaskHandle {
    task: Arc<Mutex<BackgroundTask>>,
    events: Option<noflex_core::DomainEventBus>,
}

impl BackgroundTaskHandle {
    /// A handle nothing reads, for a sweep run outside the server.
    pub fn unlisted(kind: BackgroundTaskKind) -> Self {
        Self {
            task: Arc::new(Mutex::new(BackgroundTask {
                kind,
                run: None,
                last_run: None,
            })),
            events: None,
        }
    }

    /// Start a run, which ends when the returned guard drops. A run already
    /// under way is replaced.
    pub fn start(&self) -> RunGuard<'_> {
        lock(&self.task).run = Some(BackgroundRun {
            started_at: OffsetDateTime::now_utc(),
            step: None,
            step_done: 0,
            step_total: None,
            done: 0,
            failed: 0,
            waiting_since: None,
            waiting_for: None,
            work: None,
            in_hand: Vec::new(),
        });
        RunGuard { task: self }
    }

    fn with_run(&self, change: impl FnOnce(&mut BackgroundRun)) {
        if let Some(run) = lock(&self.task).run.as_mut() {
            change(run);
        }
    }
}

/// A run in progress; dropping it records the run as finished.
pub struct RunGuard<'a> {
    task: &'a BackgroundTaskHandle,
}

impl RunGuard<'_> {
    /// Move on to `step`, which sets out to do `total` items when that's
    /// known.
    pub fn step(&self, step: BackgroundStep, total: Option<u32>) {
        self.task.with_run(|run| {
            run.step = Some(step);
            run.step_done = 0;
            run.step_total = total;
            run.work = None;
            run.in_hand.clear();
        });
    }

    /// The title the run has taken up, or `None` between items, for a run
    /// that takes up one at a time.
    pub fn working_on(&self, work: Option<&Work>) {
        let in_hand: Vec<Work> = work.into_iter().cloned().collect();
        self.task.with_run(|run| {
            run.work = in_hand.last().cloned();
            run.in_hand = in_hand;
        });
    }

    /// Take up `work` alongside whatever else is in hand, until the returned
    /// guard drops.
    pub fn take_up(&self, work: &Work) -> InHand<'_> {
        self.task.with_run(|run| {
            run.in_hand.push(work.clone());
            run.work = Some(work.clone());
        });
        InHand {
            task: self.task,
            work: work.id,
        }
    }

    /// One item done with, successfully or not.
    pub fn finished(&self, ok: bool) {
        self.task.with_run(|run| {
            run.step_done += 1;
            run.done += 1;
            if !ok {
                run.failed += 1;
            }
        });
    }

    /// [`BackgroundGate::admit`], showing the wait while there is one.
    pub async fn admit(&self, gate: &mut BackgroundGate) {
        if gate.try_admit() {
            return;
        }
        self.waiting(BackgroundWait::Host);
        gate.admit().await;
        self.done_waiting();
    }

    /// Waits for the turn at reading media, then for the host
    /// ([`Self::admit`]), showing either wait. The item runs while the
    /// returned turn is held.
    pub async fn take_turn(&self, turns: &Turns, gate: &mut BackgroundGate) -> Turn {
        let rank = lock(&self.task.task).kind.turn_rank();
        let take = turns.take(rank);
        tokio::pin!(take);
        // What it waits for can change: a scan can start while it's in line.
        let mut check = tokio::time::interval(std::time::Duration::from_secs(1));
        let turn = loop {
            tokio::select! {
                biased;
                turn = &mut take => break turn,
                _ = check.tick() => match turns.wait() {
                    Some(Wait::Scan) => self.waiting(BackgroundWait::Scan),
                    Some(Wait::Turn) => self.waiting(BackgroundWait::Turn),
                    None => {}
                },
            }
        };
        self.done_waiting();
        self.admit(gate).await;
        turn
    }

    fn waiting(&self, wait: BackgroundWait) {
        self.task.with_run(|run| {
            run.waiting_since
                .get_or_insert_with(OffsetDateTime::now_utc);
            run.waiting_for = Some(wait);
        });
    }

    fn done_waiting(&self) {
        self.task.with_run(|run| {
            run.waiting_since = None;
            run.waiting_for = None;
        });
    }
}

impl Drop for RunGuard<'_> {
    fn drop(&mut self) {
        let mut task = lock(&self.task.task);
        let Some(run) = task.run.take() else {
            return;
        };
        if run.done == 0 {
            return;
        }
        task.last_run = Some(BackgroundRunSummary {
            started_at: run.started_at,
            finished_at: OffsetDateTime::now_utc(),
            done: run.done,
            failed: run.failed,
        });
        let kind = task.kind;
        drop(task);
        if let Some(bus) = &self.task.events
            && let Some(task) = public_task(kind)
        {
            bus.emit(noflex_core::DomainEvent::BackgroundCompleted {
                task,
                done: run.done,
                failed: run.failed,
            });
        }
    }
}

fn public_task(kind: BackgroundTaskKind) -> Option<noflex_core::events::BackgroundEventTask> {
    use noflex_core::events::BackgroundEventTask as Public;
    Some(match kind {
        BackgroundTaskKind::Metadata => Public::Metadata,
        BackgroundTaskKind::EpisodeThumbnails => Public::EpisodeThumbnails,
        BackgroundTaskKind::MovieArt => Public::MovieArt,
        BackgroundTaskKind::Trickplay => Public::Trickplay,
        BackgroundTaskKind::Segments => Public::Segments,
        BackgroundTaskKind::MediaAnalysis => Public::MediaAnalysis,
        _ => return None,
    })
}

/// A title a run has taken up with [`RunGuard::take_up`].
pub struct InHand<'a> {
    task: &'a BackgroundTaskHandle,
    work: WorkId,
}

impl Drop for InHand<'_> {
    fn drop(&mut self) {
        self.task.with_run(|run| {
            if let Some(at) = run.in_hand.iter().position(|w| w.id == self.work) {
                run.in_hand.remove(at);
            }
            run.work = run.in_hand.last().cloned();
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announces_aggregate_sweeps_but_not_personal_photo_activity() {
        use noflex_core::{DomainEvent, DomainEventBus, events::BackgroundEventTask};

        let bus = DomainEventBus::new(4);
        let mut events = bus.subscribe();
        let tasks = BackgroundTasks::default().with_events(bus);
        tasks
            .register(BackgroundTaskKind::MediaAnalysis)
            .start()
            .finished(false);
        tasks
            .register(BackgroundTaskKind::PhotoAnalysis)
            .start()
            .finished(true);
        assert!(matches!(
            events.try_recv().unwrap(),
            DomainEvent::BackgroundCompleted {
                task: BackgroundEventTask::MediaAnalysis,
                done: 1,
                failed: 1,
            }
        ));
        assert!(events.try_recv().is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn a_run_shows_what_holds_it_back() {
        let tasks = BackgroundTasks::default();
        let handle = tasks.register(BackgroundTaskKind::Trickplay);
        let turns = Turns::new();
        let scan = turns.scanning();
        let waiting_for = || tasks.snapshot()[0].run.as_ref().and_then(|r| r.waiting_for);
        let taking = {
            let turns = turns.clone();
            let handle = handle.clone();
            tokio::spawn(async move {
                let run = handle.start();
                let mut gate = crate::PressureHandle::unmonitored().gate(&[]);
                drop(run.take_turn(&turns, &mut gate).await);
            })
        };
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        assert_eq!(waiting_for(), Some(BackgroundWait::Scan));
        drop(scan);
        taking.await.unwrap();
        assert_eq!(tasks.snapshot()[0].run, None);
    }

    #[test]
    fn a_run_with_nothing_to_do_keeps_the_last_one_that_did() {
        let tasks = BackgroundTasks::default();
        let handle = tasks.register(BackgroundTaskKind::Trickplay);
        {
            let run = handle.start();
            run.step(BackgroundStep::Trickplay, Some(2));
            run.finished(true);
            run.finished(false);
            let live = &tasks.snapshot()[0];
            let progress = live.run.as_ref().expect("running");
            assert_eq!((progress.step_done, progress.step_total), (2, Some(2)));
        }
        let finished = tasks.snapshot()[0].clone();
        assert_eq!(finished.run, None);
        let last = finished.last_run.expect("recorded");
        assert_eq!((last.done, last.failed), (2, 1));

        drop(handle.start());
        assert_eq!(tasks.snapshot()[0].last_run, Some(last));
    }

    #[test]
    fn a_run_with_several_in_hand_shows_the_latest_still_going() {
        let work = |title: &str| {
            let now = OffsetDateTime::now_utc();
            Work {
                id: WorkId::new(),
                kind: noflex_core::WorkKind::Episode,
                parent_id: None,
                library_id: noflex_core::LibraryId::new(),
                title: title.into(),
                sort_title: title.into(),
                year: None,
                release_date: None,
                overview: None,
                tagline: None,
                original_title: None,
                community_rating: None,
                external_ids: vec![],
                index_number: None,
                index_end: None,
                parent_index: None,
                metadata_status: noflex_core::MetadataStatus::Unconfirmed,
                locked_fields: vec![],
                metadata_provider: None,
                scan_key: None,
                added_at: now,
                updated_at: now,
            }
        };
        let tasks = BackgroundTasks::default();
        let handle = tasks.register(BackgroundTaskKind::Metadata);
        let run = handle.start();
        let shown = || {
            tasks.snapshot()[0]
                .run
                .clone()
                .and_then(|r| r.work)
                .map(|w| w.title)
        };
        let (first, second) = (work("Pilot"), work("Ghosts"));

        let pilot = run.take_up(&first);
        let ghosts = run.take_up(&second);
        assert_eq!(shown().as_deref(), Some("Ghosts"));
        drop(ghosts);
        assert_eq!(
            shown().as_deref(),
            Some("Pilot"),
            "back to the one still going"
        );
        drop(pilot);
        assert_eq!(shown(), None);
    }
}
