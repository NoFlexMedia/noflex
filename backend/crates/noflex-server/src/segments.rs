// SPDX-License-Identifier: AGPL-3.0-only
//
// Finds episodes' intros and credits from the audio they share with their
// neighbours, and any film's or episode's credits from its picture. Each
// episode's first part is printed once per version of the file (the start and
// end of its audio, see `noflex_segments::audio`), and every series that gains
// a print is detected again from what's stored, so an episode arriving next
// week costs one decode, not a season's. The picture needs no neighbours: each
// version of a first part is searched once (`noflex_segments::video`).
//
// When detection is the fallback to marker providers, an edition waits for
// their answer and gets only the passes that find what they lack. An episode
// the audio pass is needed for gets its nearest neighbours printed too, as
// those providers cover aren't printed for themselves.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
};

use noflex_core::{
    DomainEvent, DomainEventBus, EditionId, Segment, SegmentKind, SegmentSource, WorkId,
    turns::Turns,
};
use noflex_plugin_host::{
    BackgroundGate, BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle,
    RunGuard,
    pressure::Resource,
    segment_providers::{LocalDetection, SegmentSettings},
};
use noflex_segments::{
    audio::AudioPrint,
    detect,
    video::{CreditSearch, FrameStats, Raster},
};
use noflex_storage::{
    Storage, StorageError,
    domain::{AudioPrints, Edition, EpisodeAudioPrints, MediaFile, SegmentFetchOutcome, VideoScan},
};
use noflex_transcoder::hwdecode::HwDecoder;
use time::OffsetDateTime;
use tokio::{
    io::{AsyncReadExt, BufReader},
    sync::{Notify, broadcast::error::RecvError, mpsc},
    task::JoinHandle,
    time::{Duration, Instant, interval_at},
};

use crate::subprocess::{CommandError, background_command, command_output, decode_args};

/// The most of each end of an episode printed. Intros start within it after
/// the longest cold opens; credits and what follows them end within it.
const WINDOW_MS: i64 = 12 * 60 * 1_000;
/// Neither window passes this share of the runtime, so the two never overlap
/// in a short episode.
const WINDOW_SHARE: f64 = 0.4;
/// Episodes each one is compared with, nearest in viewing order first.
const NEIGHBOURS: usize = 8;
const SWEEP_PAGE: u32 = 32;
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// Decoding twelve minutes of audio takes seconds even from a 4K remux;
/// past this the read is stuck.
const DECODE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long a failed pass leaves its edition alone; the other pass isn't held up.
const FAILURE_BACKOFF: Duration = Duration::from_secs(24 * 60 * 60);
/// Frames are measured this small: the smallest credits stay a few pixels
/// tall, and a frame is 130 KB.
const FRAME_WIDTH: usize = 480;
const FRAME_HEIGHT: usize = 270;
/// Reading a half hour of keyframes, or a few seconds of every frame, takes
/// seconds even from a 4K AV1 remux; past this the read is stuck.
const FRAMES_TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Debug, thiserror::Error)]
pub enum SegmentError {
    #[error("storage: {0}")]
    Storage(#[from] StorageError),
    #[error(transparent)]
    Command(#[from] CommandError),
    #[error("the edition has no media file")]
    NoMedia,
    #[error("the edition's runtime isn't known")]
    NoRuntime,
    #[error("the episode isn't in a series")]
    NoSeries,
    #[error("fingerprinting panicked")]
    Panicked,
    #[error("reading frames: {0}")]
    Frames(std::io::Error),
}

/// What a failure backs off from: an edition can fail one and not the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Pass {
    Audio,
    Video,
}

/// Prints episodes' audio and detects their intros and credits from it, and
/// searches films' and episodes' pictures for credits.
pub struct SegmentWorker {
    storage: Arc<dyn Storage>,
    ffmpeg_path: PathBuf,
    /// Decodes on the GPU what it proved it can.
    decoder: HwDecoder,
    /// Each sweep waits between items while the host is under pressure.
    pressure: PressureHandle,
    turns: Turns,
    /// Editions that failed a pass, and when to try them again. In memory, as
    /// the listings have no failure state; a restart tries them all once
    /// more.
    backoff: Mutex<HashMap<(Pass, EditionId), Instant>>,
    task: BackgroundTaskHandle,
    /// Whether a marker provider is loaded, for fallback detection to wait
    /// for.
    providers_loaded: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl SegmentWorker {
    pub fn new(storage: Arc<dyn Storage>, ffmpeg_path: PathBuf) -> Self {
        Self {
            storage,
            ffmpeg_path,
            decoder: HwDecoder::default(),
            pressure: PressureHandle::unmonitored(),
            turns: Turns::new(),
            backoff: Mutex::default(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::Segments),
            providers_loaded: Arc::new(|| false),
        }
    }

    /// Decode pictures on the GPU where `decoder` proved it can.
    pub fn with_decoder(mut self, decoder: HwDecoder) -> Self {
        self.decoder = decoder;
        self
    }

    /// Hold sweeps back while the host is under pressure.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    /// Read media only in turn with the server's other media sweeps, and
    /// never while a library scans.
    pub fn with_turns(mut self, turns: Turns) -> Self {
        self.turns = turns;
        self
    }

    /// Report each sweep's progress through `task`.
    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    /// Ask `loaded` whether a marker provider is loaded. Until it says one
    /// is, fallback detection runs as [`LocalDetection::Always`] does.
    pub fn with_marker_providers(
        mut self,
        loaded: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        self.providers_loaded = Arc::new(loaded);
        self
    }

    /// Sweeps now, after every scan, whenever `wake` is notified, and hourly.
    pub fn spawn(self: Arc<Self>, events: &DomainEventBus, wake: Arc<Notify>) -> JoinHandle<()> {
        let (tx, rx) = mpsc::channel(1);
        tokio::spawn(forward_scans(events.clone(), tx.clone()));
        tokio::spawn(forward_wakes(wake, tx.clone()));
        tokio::spawn(self.run(rx, tx))
    }

    async fn run(self: Arc<Self>, mut rx: mpsc::Receiver<()>, _keepalive: mpsc::Sender<()>) {
        let mut tick = interval_at(Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
        self.sweep().await;
        loop {
            tokio::select! {
                message = rx.recv() => match message {
                    Some(()) => self.sweep().await,
                    None => break,
                },
                _ = tick.tick() => self.sweep().await,
            }
        }
    }

    /// Prints every episode missing a current print, then detects each
    /// series that gained one, then searches every edition missing a current
    /// scan. Failures are logged and backed off.
    ///
    /// As the fallback to loaded marker providers, an edition they haven't
    /// answered for, or failed to, waits; the audio pass skips an episode
    /// whose intro and credits they time, and the video pass an edition
    /// whose credits they time.
    pub async fn sweep(&self) {
        let settings = SegmentSettings::load(self.storage.as_ref())
            .await
            .unwrap_or_default();
        if settings.local_detection == LocalDetection::Off {
            return;
        }
        let fallback = settings.local_detection == LocalDetection::Fallback
            && settings.remote
            && (self.providers_loaded)();
        let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
        let run = self.task.start();
        run.step(BackgroundStep::AudioPrints, None);
        let mut printed: HashSet<WorkId> = HashSet::new();
        // Neighbours printed ahead of their place in a page listed before.
        let mut ahead: HashSet<EditionId> = HashSet::new();
        let mut cursor = None;
        loop {
            let page = match self
                .storage
                .editions_missing_audio_prints(SWEEP_PAGE, cursor)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "segments: listing unprinted episodes failed");
                    break;
                }
            };
            for edition in &page.items {
                if self.backed_off(Pass::Audio, edition.id) || ahead.contains(&edition.id) {
                    continue;
                }
                if fallback {
                    let timed = self.provider_kinds(edition.id).await;
                    if timed.is_none_or(|k| {
                        k.contains(&SegmentKind::Intro) && k.contains(&SegmentKind::Credits)
                    }) {
                        continue;
                    }
                }
                let Some(series) = self.print_in_turn(&run, &mut gate, edition).await else {
                    continue;
                };
                printed.insert(series);
                if fallback {
                    self.print_neighbours(&run, &mut gate, edition, series, &mut ahead)
                        .await;
                }
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        run.step(
            BackgroundStep::DetectingSegments,
            u32::try_from(printed.len()).ok(),
        );
        for series in printed {
            run.admit(&mut gate).await;
            self.working_on(&run, series).await;
            let detected = self.detect_series(series).await;
            run.working_on(None);
            run.finished(detected.is_ok());
            if let Err(error) = detected {
                tracing::warn!(%series, %error, "segments: detecting a series failed");
            }
        }
        self.scan_missing(&run, &mut gate, fallback).await;
    }

    /// The kinds marker providers time for `edition`, a 0–0 "none" among
    /// them; `None` while they may yet time anything, as before they answer
    /// or when they last failed to.
    async fn provider_kinds(&self, edition: EditionId) -> Option<HashSet<SegmentKind>> {
        match self.storage.segment_fetch(edition).await {
            Ok(Some(fetch)) if fetch.outcome == SegmentFetchOutcome::Failed => None,
            Ok(None) => None,
            Ok(Some(_)) | Err(_) => Some(
                self.storage
                    .edition_segments(edition)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|s| s.source == SegmentSource::Remote)
                    .map(|s| s.kind)
                    .collect(),
            ),
        }
    }

    /// Prints `edition` in its turn, backing it off if that fails, and
    /// returns the series to detect again.
    async fn print_in_turn(
        &self,
        run: &RunGuard<'_>,
        gate: &mut BackgroundGate,
        edition: &Edition,
    ) -> Option<WorkId> {
        let _turn = run.take_turn(&self.turns, gate).await;
        self.working_on(run, edition.work_id).await;
        let printing = self.print(edition).await;
        run.working_on(None);
        run.finished(printing.is_ok());
        match printing {
            Ok(series) => Some(series),
            Err(error) => {
                tracing::warn!(edition = %edition.id, %error, "segments: printing audio failed");
                self.back_off(Pass::Audio, edition.id);
                None
            }
        }
    }

    /// Prints the episodes of `series` that [`detect_episodes`] would
    /// compare `edition` with and that have no current print, adding each
    /// to `printed`.
    async fn print_neighbours(
        &self,
        run: &RunGuard<'_>,
        gate: &mut BackgroundGate,
        edition: &Edition,
        series: WorkId,
        printed: &mut HashSet<EditionId>,
    ) {
        let episodes = match self.storage.series_episode_editions(series).await {
            Ok(episodes) => episodes,
            Err(error) => {
                tracing::warn!(%series, %error, "segments: listing a series' episodes failed");
                return;
            }
        };
        let Some(i) = episodes.iter().position(|e| e.edition.id == edition.id) else {
            return;
        };
        let place = (episodes[i].season, episodes[i].episode);
        let mut others: Vec<usize> = (0..episodes.len())
            .filter(|&j| (episodes[j].season, episodes[j].episode) != place)
            .collect();
        others.sort_by_key(|&j| (j.abs_diff(i), j));
        others.truncate(NEIGHBOURS);
        for j in others {
            let neighbour = &episodes[j].edition;
            if !episodes[j].printed
                && !self.backed_off(Pass::Audio, neighbour.id)
                && self.print_in_turn(run, gate, neighbour).await.is_some()
            {
                printed.insert(neighbour.id);
            }
        }
    }

    /// Shows `work` as the one in hand, when it can be read.
    async fn working_on(&self, run: &RunGuard<'_>, work: WorkId) {
        let work = self.storage.get_work(work).await.ok().flatten();
        run.working_on(work.as_ref());
    }

    async fn scan_missing(&self, run: &RunGuard<'_>, gate: &mut BackgroundGate, fallback: bool) {
        run.step(BackgroundStep::ReadingCredits, None);
        let mut cursor = None;
        loop {
            let page = match self
                .storage
                .editions_missing_video_scans(SWEEP_PAGE, cursor)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "segments: listing unscanned editions failed");
                    break;
                }
            };
            for edition in &page.items {
                if self.backed_off(Pass::Video, edition.id) {
                    continue;
                }
                if fallback
                    && self
                        .provider_kinds(edition.id)
                        .await
                        .is_none_or(|k| k.contains(&SegmentKind::Credits))
                {
                    continue;
                }
                let _turn = run.take_turn(&self.turns, gate).await;
                self.working_on(run, edition.work_id).await;
                let scanned = self.scan(edition).await;
                run.working_on(None);
                run.finished(scanned.is_ok());
                if let Err(error) = scanned {
                    tracing::warn!(edition = %edition.id, %error, "segments: searching the picture failed");
                    self.back_off(Pass::Video, edition.id);
                }
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
    }

    fn backed_off(&self, pass: Pass, edition: EditionId) -> bool {
        let Ok(mut backoff) = self.backoff.lock() else {
            return false;
        };
        match backoff.get(&(pass, edition)) {
            Some(until) if *until > Instant::now() => true,
            Some(_) => {
                backoff.remove(&(pass, edition));
                false
            }
            None => false,
        }
    }

    fn back_off(&self, pass: Pass, edition: EditionId) {
        if let Ok(mut backoff) = self.backoff.lock() {
            backoff.insert((pass, edition), Instant::now() + FAILURE_BACKOFF);
        }
    }

    /// The first part of `edition` and its runtime.
    async fn first_part(&self, edition: &Edition) -> Result<(MediaFile, i64), SegmentError> {
        let media = self
            .storage
            .media_files_for_edition(edition.id)
            .await?
            .into_iter()
            .min_by_key(|m| (m.part_index, m.id.into_uuid()))
            .ok_or(SegmentError::NoMedia)?;
        let runtime_ms = edition
            .runtime_ms
            .filter(|ms| *ms > 0)
            .ok_or(SegmentError::NoRuntime)?;
        Ok((media, runtime_ms))
    }

    /// Prints the start and end of `edition`'s first part and stores them,
    /// returning the series to detect again.
    ///
    /// # Errors
    /// [`SegmentError`] when the edition has no media, runtime or series, or
    /// ffmpeg fails. A file without audio isn't an error: it gets empty
    /// prints.
    pub async fn print(&self, edition: &Edition) -> Result<WorkId, SegmentError> {
        let series = self.series_of(edition).await?;
        let (media, runtime_ms) = self.first_part(edition).await?;
        let window_ms = WINDOW_MS.min((runtime_ms as f64 * WINDOW_SHARE) as i64);
        let tail_start_ms = runtime_ms - window_ms;
        let head = self.decode(&media, 0, window_ms).await?;
        let tail = self.decode(&media, tail_start_ms, window_ms).await?;
        let (head, tail) = tokio::task::spawn_blocking(move || {
            (
                AudioPrint::from_pcm(&head).to_bytes(),
                AudioPrint::from_pcm(&tail).to_bytes(),
            )
        })
        .await
        .map_err(|_| SegmentError::Panicked)?;
        self.storage
            .upsert_audio_prints(&AudioPrints {
                media_file_id: media.id,
                source_fingerprint: noflex_storage::canonical::media_source_fingerprint(
                    &media.path,
                    media.size_bytes,
                    media.mtime,
                ),
                head,
                tail,
                tail_start_ms,
                runtime_ms,
                printed_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(series)
    }

    /// Searches the picture of `edition`'s first part for credits, replaces
    /// its video segments with what's found, and records the version
    /// searched, returning how many runs of credits there are.
    ///
    /// # Errors
    /// [`SegmentError`] when the edition has no media or runtime, ffmpeg
    /// fails, or storing fails.
    pub async fn scan(&self, edition: &Edition) -> Result<usize, SegmentError> {
        let (media, runtime_ms) = self.first_part(edition).await?;
        let mut raster = Raster::new(FRAME_WIDTH, FRAME_HEIGHT);
        let from_ms = CreditSearch::window_start_ms(runtime_ms);
        let keyframes = self.frames(&media, from_ms, None, &mut raster).await?;
        let search = CreditSearch::new(&raster, &keyframes, runtime_ms);
        let mut dense = Vec::new();
        for span in search.spans() {
            let len_ms = span.end_ms - span.start_ms;
            let frames = self
                .frames(&media, span.start_ms, Some(len_ms), &mut raster)
                .await?;
            dense.push((span, frames));
        }
        let segments: Vec<Segment> = search
            .credits(&raster, &dense)
            .into_iter()
            .map(|(start_ms, end_ms)| Segment {
                kind: SegmentKind::Credits,
                source: SegmentSource::Video,
                start_ms,
                end_ms,
            })
            .collect();
        self.storage
            .replace_edition_segments(edition.id, SegmentSource::Video, &segments)
            .await?;
        self.storage
            .upsert_video_scan(&VideoScan {
                media_file_id: media.id,
                source_fingerprint: noflex_storage::canonical::media_source_fingerprint(
                    &media.path,
                    media.size_bytes,
                    media.mtime,
                ),
                scanned_at: OffsetDateTime::now_utc(),
            })
            .await?;
        Ok(segments.len())
    }

    /// Frames of the file's first video track from `from_ms`, each measured
    /// into `raster` as it's read, with when it shows: every keyframe to the
    /// end, or for `len_ms` [`CreditSearch::DENSE_FPS`] a second.
    ///
    /// Decoded on the GPU where the decoder proved it can, and on the CPU
    /// if that fails.
    ///
    /// # Errors
    /// [`SegmentError`] when ffmpeg fails, as it does for a file without a
    /// video track, or outlives [`FRAMES_TIMEOUT`].
    async fn frames(
        &self,
        media: &MediaFile,
        from_ms: i64,
        len_ms: Option<i64>,
        raster: &mut Raster,
    ) -> Result<Vec<(i64, FrameStats)>, SegmentError> {
        let decode = decode_args(&self.decoder, media);
        if !decode.is_empty() {
            let before = raster.clone();
            match self
                .frames_with(&decode, media, from_ms, len_ms, raster)
                .await
            {
                Err(SegmentError::Command(CommandError::Process { stderr, .. })) => {
                    tracing::debug!(%stderr, "decoding on the GPU failed; retrying on the CPU");
                    *raster = before;
                }
                done => return done,
            }
        }
        self.frames_with(&[], media, from_ms, len_ms, raster).await
    }

    /// [`Self::frames`], with `decode` in front of the input.
    async fn frames_with(
        &self,
        decode: &[String],
        media: &MediaFile,
        from_ms: i64,
        len_ms: Option<i64>,
        raster: &mut Raster,
    ) -> Result<Vec<(i64, FrameStats)>, SegmentError> {
        let secs = |ms: i64| format!("{}.{:03}", ms / 1000, ms % 1000);
        let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-nostats", "-loglevel", "info"]
            .map(String::from)
            .to_vec();
        args.extend_from_slice(decode);
        let mut filter = format!("scale={FRAME_WIDTH}:{FRAME_HEIGHT},format=gray,showinfo");
        match len_ms {
            None => args.extend(["-skip_frame".into(), "nokey".into()]),
            Some(_) => filter = format!("fps={},{filter}", CreditSearch::DENSE_FPS),
        }
        args.extend(["-ss".into(), secs(from_ms), "-i".into(), media.path.clone()]);
        if let Some(len_ms) = len_ms {
            args.extend(["-t".into(), secs(len_ms)]);
        }
        args.extend(
            [
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                &filter,
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "-",
            ]
            .map(String::from),
        );
        let program = self.ffmpeg_path.display().to_string();
        let mut child = background_command(&self.ffmpeg_path)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|source| CommandError::Spawn {
                program: program.clone(),
                source,
            })?;
        let (Some(stdout), Some(mut stderr)) = (child.stdout.take(), child.stderr.take()) else {
            return Err(SegmentError::Frames(std::io::ErrorKind::BrokenPipe.into()));
        };
        let read = async {
            // A frame is measured as it arrives, so a long window never holds
            // more than one.
            let measure = async {
                let mut stdout = BufReader::new(stdout);
                let mut frame = vec![0; raster.frame_len()];
                let mut stats = Vec::new();
                loop {
                    match stdout.read_exact(&mut frame).await {
                        Ok(_) => stats.push(raster.measure(&frame)),
                        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                        Err(e) => return Err(e),
                    }
                }
                Ok(stats)
            };
            let mut log = String::new();
            let (stats, logged) = tokio::join!(measure, stderr.read_to_string(&mut log));
            logged?;
            Ok::<_, std::io::Error>((stats?, log, child.wait().await?))
        };
        let (stats, log, status) = tokio::time::timeout(FRAMES_TIMEOUT, read)
            .await
            .map_err(|_| CommandError::Timeout {
                program: program.clone(),
                timeout: FRAMES_TIMEOUT,
            })?
            .map_err(SegmentError::Frames)?;
        if !status.success() {
            // Every frame logs a line; what went wrong is at the end.
            let tail: Vec<&str> = log.lines().rev().take(5).collect();
            return Err(CommandError::Process {
                program,
                status,
                stderr: tail.into_iter().rev().collect::<Vec<_>>().join("\n"),
            }
            .into());
        }
        let shown = log.lines().filter_map(|line| {
            let secs: f64 = line
                .split("pts_time:")
                .nth(1)?
                .split_whitespace()
                .next()?
                .parse()
                .ok()?;
            Some(from_ms + (secs * 1000.0).round() as i64)
        });
        Ok(shown.zip(stats).collect())
    }

    async fn series_of(&self, edition: &Edition) -> Result<WorkId, SegmentError> {
        let season = self
            .storage
            .get_work(edition.work_id)
            .await?
            .and_then(|episode| episode.parent_id)
            .ok_or(SegmentError::NoSeries)?;
        self.storage
            .get_work(season)
            .await?
            .and_then(|season| season.parent_id)
            .ok_or(SegmentError::NoSeries)
    }

    /// Mono 16-bit PCM of `len_ms` of the file's first audio track from
    /// `from_ms`, at the fingerprint's rate. Empty without an audio track.
    async fn decode(
        &self,
        media: &MediaFile,
        from_ms: i64,
        len_ms: i64,
    ) -> Result<Vec<i16>, SegmentError> {
        let secs = |ms: i64| format!("{}.{:03}", ms / 1000, ms % 1000);
        let args: Vec<String> = [
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-ss",
            &secs(from_ms),
            "-i",
            &media.path,
            "-t",
            &secs(len_ms),
            "-map",
            "0:a:0?",
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "1",
            "-ar",
            &AudioPrint::SAMPLE_RATE.to_string(),
            "-f",
            "s16le",
            "-",
        ]
        .map(String::from)
        .to_vec();
        let output = command_output(&self.ffmpeg_path, &args, DECODE_TIMEOUT).await?;
        Ok(output
            .stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| i16::from_le_bytes(b))
            .collect())
    }

    /// Detects every printed episode of `series` from its neighbours and
    /// replaces its audio segments, returning how many episodes have any.
    ///
    /// # Errors
    /// [`SegmentError::Storage`] when reading the prints or writing an
    /// episode's segments fails; episodes before it keep what was written.
    pub async fn detect_series(&self, series: WorkId) -> Result<usize, SegmentError> {
        let episodes = self.storage.series_audio_prints(series).await?;
        let found = tokio::task::spawn_blocking(move || detect_episodes(&episodes))
            .await
            .map_err(|_| SegmentError::Panicked)?;
        let mut marked = 0;
        for (edition, segments) in found {
            marked += usize::from(!segments.is_empty());
            self.storage
                .replace_edition_segments(edition, SegmentSource::Audio, &segments)
                .await?;
        }
        tracing::info!(%series, marked, "segments: series detected");
        Ok(marked)
    }
}

/// Each episode's intro and credits, from up to [`NEIGHBOURS`] other
/// episodes nearest it in viewing order. Another edition of the same
/// episode isn't a neighbour: it shares everything.
fn detect_episodes(episodes: &[EpisodeAudioPrints]) -> Vec<(EditionId, Vec<Segment>)> {
    let decoded: Vec<(AudioPrint, AudioPrint)> = episodes
        .iter()
        .map(|e| {
            (
                AudioPrint::from_bytes(&e.prints.head).unwrap_or_default(),
                AudioPrint::from_bytes(&e.prints.tail).unwrap_or_default(),
            )
        })
        .collect();
    episodes
        .iter()
        .enumerate()
        .map(|(i, episode)| {
            let mut others: Vec<usize> = (0..episodes.len())
                .filter(|&j| {
                    let other = &episodes[j];
                    (other.season, other.episode) != (episode.season, episode.episode)
                        && !decoded[j].0.frames().is_empty()
                })
                .collect();
            others.sort_by_key(|&j| (j.abs_diff(i), j));
            others.truncate(NEIGHBOURS);
            let heads: Vec<&AudioPrint> = others.iter().map(|&j| &decoded[j].0).collect();
            let tails: Vec<&AudioPrint> = others.iter().map(|&j| &decoded[j].1).collect();
            let (head, tail) = &decoded[i];
            let runtime_ms = episode.prints.runtime_ms;
            let found = [
                (SegmentKind::Intro, detect::intro(head, &heads)),
                (
                    SegmentKind::Credits,
                    detect::credits(tail, episode.prints.tail_start_ms, runtime_ms, &tails),
                ),
            ];
            let segments = found
                .into_iter()
                .filter_map(|(kind, detection)| {
                    let d = detection?;
                    let (start_ms, end_ms) = (d.start_ms.max(0), d.end_ms.min(runtime_ms));
                    (end_ms > start_ms).then_some(Segment {
                        kind,
                        source: SegmentSource::Audio,
                        start_ms,
                        end_ms,
                    })
                })
                .collect();
            (episode.edition_id, segments)
        })
        .collect()
}

async fn forward_wakes(wake: Arc<Notify>, tx: mpsc::Sender<()>) {
    loop {
        wake.notified().await;
        if tx.is_closed() {
            break;
        }
        let _ = tx.try_send(());
    }
}

async fn forward_scans(bus: DomainEventBus, tx: mpsc::Sender<()>) {
    let mut rx = bus.subscribe();
    loop {
        match rx.recv().await {
            // A sweep already queued covers this scan too.
            Ok(DomainEvent::ScanCompleted { .. }) => {
                let _ = tx.try_send(());
            }
            Ok(_) => {}
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(missed, "segments: worker lagged; events dropped");
            }
            Err(RecvError::Closed) => break,
        }
    }
}
