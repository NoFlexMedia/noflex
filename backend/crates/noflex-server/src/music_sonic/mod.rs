// SPDX-License-Identifier: AGPL-3.0-only

//! Music's sonic analysis: CLAP hears every track, so tracks, albums and
//! artists can be found by how they sound, alike or as described, and
//! tagged with the moods and styles it hears.
//!
//! A track is heard from a few 10 s windows spread over its middle (its
//! first and last tenths left out, silent windows dropped), each decoded
//! by ffmpeg to 48 kHz and turned into CLAP's log-mel features
//! ([`clap`]); the audio tower's vectors are averaged into the track's, and
//! the text tower's captions ([`prompts`]) say which tags it carries. The
//! store keeps the vector under the pinned model's name, works out albums'
//! and artists' from their tracks', and lists only tracks whose file or
//! model changed since, so a sweep over a library already heard is a scan
//! of its tracks and nothing more.
//!
//! The sweep runs once a music library exists and both towers are in
//! place: after scans, when a plugin loads or a model lands, and hourly. It reads each track whole within its turn at reading
//! media, at the background gate for the processor and disk.

pub mod clap;
mod prompts;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use futures::StreamExt as _;
use noflex_core::{DomainEvent, DomainEventBus, WorkId, turns::Turns};
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PluginRegistry, PressureHandle,
    inference::{Needs, Workload},
    pressure::Resource,
};
use noflex_storage::{
    Storage,
    domain::LibraryKind,
    music_sonic::{SonicCandidate, SonicRecord, mean_direction},
};
use noflex_transcoder::ProbeReport;
use noflex_vision::Runner;
use serde::Deserialize as _;
use time::OffsetDateTime;
use tokio::{
    sync::{broadcast::error::RecvError, watch},
    task::JoinHandle,
    time::interval_at,
};

use self::prompts::{BANKS, Prompts, captions, version};
use crate::models::{Feature, ModelStore};

/// The audio tower, as `<pinned dir>/<file>`.
pub const AUDIO_MODEL: &str = "clap-music-speech/audio_model.onnx";

/// The sound model's name: its pinned dir, which every sonic vector is
/// kept under and the text tower's `[embedding] namespace` must be.
pub fn model() -> &'static str {
    AUDIO_MODEL.split('/').next().unwrap_or(AUDIO_MODEL)
}

/// The audio tower runs as its own workload, so an administrator chooses
/// its device (Administration → Acceleration); the text tower runs in the
/// `clap-text` plugin as `noflex_plugin_host::MUSIC_SEARCH_WORKLOAD`. The
/// id is stored with that choice; never rename it.
pub mod workloads {
    use super::{Needs, Workload};

    pub const AUDIO: Workload = Workload {
        id: "music.audio",
        label: "Music: sound",
        description: "Hears what each track sounds like, for music that sounds alike, searching music by its sound, and its moods and styles (CLAP's audio tower).",
        needs: Needs::ANY,
    };
}

/// Tracks taken from the store at a time; their albums and artists are
/// worked out again after each page.
const PAGE: u32 = 16;
/// Due work is looked for this often without a scan to prompt it.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// How long a track the model failed on waits before it's tried again.
const RETRY_AFTER: Duration = Duration::from_secs(30 * 60);
/// How long a track with nothing to hear waits to be tried again, in case
/// what failed was passing (its disk away, say).
const UNHEARD_RETRY: time::Duration = time::Duration::days(7);
/// Windows heard of a track longer than one.
const WINDOWS: usize = 4;
/// Window decodes running at once for one track.
const DECODES: usize = 2;
/// How long one window's decode may take.
const DECODE_TIMEOUT: Duration = Duration::from_secs(60);
/// A window this quiet, RMS, is silence (-60 dBFS): a fade, a hidden
/// track's gap.
const SILENCE_RMS: f64 = 1e-3;
/// A window shorter than this is no window: half a second.
const SHORTEST: usize = clap::SAMPLE_RATE as usize / 2;
/// Tracks retagged at a time, between averaging their albums and artists.
const RETAG_PAGE: u32 = 200;
/// Captions embedded per text-tower call, within the host's batch cap.
const CAPTION_BATCH: usize = 32;

/// Where the pinned audio tower is, and asking for it.
#[async_trait]
pub trait SonicModels: Send + Sync {
    /// The audio tower's file, once it's in place.
    fn audio(&self) -> Option<PathBuf>;
    /// A music library exists: download the models if the settings allow.
    fn want(&self);
    /// Changes whenever a model lands.
    fn changes(&self) -> Option<watch::Receiver<u64>>;
}

/// [`ModelStore`]'s pins, as [`SonicModels`].
pub struct PinnedModels(pub Arc<ModelStore>);

impl SonicModels for PinnedModels {
    fn audio(&self) -> Option<PathBuf> {
        self.0.path(AUDIO_MODEL)
    }

    fn want(&self) {
        self.0.want_all(Feature::Music);
    }

    fn changes(&self) -> Option<watch::Receiver<u64>> {
        Some(self.0.subscribe())
    }
}

/// The text tower: each text's unit vector, and the namespace it's in.
#[async_trait]
pub trait TextTower: Send + Sync {
    /// `Ok(None)` when no music embedder is loaded.
    ///
    /// # Errors
    /// The embedder's failure, as text for the log.
    async fn embed(&self, texts: Vec<String>) -> Result<Option<(String, Vec<Vec<f32>>)>, String>;
}

/// The loaded `music` embedder plugin, as a [`TextTower`].
pub struct PluginText(pub Arc<PluginRegistry>);

#[async_trait]
impl TextTower for PluginText {
    async fn embed(&self, texts: Vec<String>) -> Result<Option<(String, Vec<Vec<f32>>)>, String> {
        noflex_plugin_host::embed_music_texts(&self.0, texts)
            .await
            .map(|outcome| outcome.map(|outcome| (outcome.namespace, outcome.vectors)))
            .map_err(|e| e.to_string())
    }
}

/// The sweep. See the module docs.
pub struct MusicSonicWorker {
    storage: Arc<dyn Storage>,
    models: Arc<dyn SonicModels>,
    text: Arc<dyn TextTower>,
    runner: Arc<dyn Runner>,
    ffmpeg: PathBuf,
    pressure: PressureHandle,
    turns: Turns,
    task: BackgroundTaskHandle,
    /// The captions' vectors, once the text tower gave them.
    prompts: tokio::sync::Mutex<Option<Arc<Prompts>>>,
    /// Tracks the model failed on, and until when they wait.
    parked: std::sync::Mutex<HashMap<WorkId, Instant>>,
}

impl MusicSonicWorker {
    /// A sweep running `runner` (the audio tower's workload) over the
    /// tracks in `storage`, decoding with `ffmpeg`.
    pub fn new(
        storage: Arc<dyn Storage>,
        models: Arc<dyn SonicModels>,
        text: Arc<dyn TextTower>,
        runner: Arc<dyn Runner>,
        ffmpeg: PathBuf,
    ) -> Self {
        Self {
            storage,
            models,
            text,
            runner,
            ffmpeg,
            pressure: PressureHandle::unmonitored(),
            turns: Turns::new(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::MusicSonic),
            prompts: tokio::sync::Mutex::default(),
            parked: std::sync::Mutex::default(),
        }
    }

    /// Hold tracks back while the host is under pressure.
    pub fn with_pressure(mut self, pressure: PressureHandle) -> Self {
        self.pressure = pressure;
        self
    }

    /// Take turns at reading media with the other sweeps that do.
    pub fn with_turns(mut self, turns: Turns) -> Self {
        self.turns = turns;
        self
    }

    /// Report each sweep's progress through `task`.
    pub fn with_task(mut self, task: BackgroundTaskHandle) -> Self {
        self.task = task;
        self
    }

    /// Sweeps now, after every scan, when a plugin loads (the text tower's
    /// may come after the start), when a model lands, and hourly.
    pub fn spawn(self: Arc<Self>, events: &DomainEventBus) -> JoinHandle<()> {
        let bus = events.clone();
        tokio::spawn(async move {
            let mut rx = bus.subscribe();
            let mut models = self.models.changes();
            let mut tick =
                interval_at(tokio::time::Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
            loop {
                self.sweep().await;
                let landed = async {
                    match models.as_mut() {
                        Some(models) => models.changed().await.is_ok(),
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    event = rx.recv() => match event {
                        Ok(DomainEvent::ScanCompleted { .. } | DomainEvent::PluginLoaded { .. })
                        | Err(RecvError::Lagged(_)) => {}
                        Ok(_) => continue,
                        Err(RecvError::Closed) => break,
                    },
                    live = landed => if !live {
                        models = None;
                    },
                    _ = tick.tick() => {}
                }
            }
        })
    }

    /// Whether any library is a music library.
    async fn music_exists(&self) -> bool {
        self.storage.list_libraries().await.is_ok_and(|libraries| {
            libraries
                .iter()
                .any(|library| library.kind == LibraryKind::Music)
        })
    }

    /// The captions' vectors, asked of the text tower until it gives them.
    async fn prompts(&self) -> Option<Arc<Prompts>> {
        let mut held = self.prompts.lock().await;
        if let Some(prompts) = held.as_ref() {
            return Some(prompts.clone());
        }
        let mut vectors = Vec::new();
        for batch in captions(&BANKS).chunks(CAPTION_BATCH) {
            match self.text.embed(batch.to_vec()).await {
                Ok(Some((namespace, embedded))) if namespace == model() => {
                    vectors.extend(embedded);
                }
                Ok(Some((namespace, _))) => {
                    tracing::warn!(%namespace, model = model(),
                        "music sonic: the text tower isn't the sound model's; waiting");
                    return None;
                }
                Ok(None) => {
                    tracing::debug!("music sonic: no music embedder loaded; waiting");
                    return None;
                }
                Err(error) => {
                    tracing::info!(%error, "music sonic: embedding the tag captions failed; waiting");
                    return None;
                }
            }
        }
        let prompts = Arc::new(Prompts::new(&BANKS, vectors)?);
        *held = Some(prompts.clone());
        Some(prompts)
    }

    fn parked(&self, work: WorkId) -> bool {
        let mut parked = self.parked.lock().unwrap_or_else(|e| e.into_inner());
        parked.retain(|_, until| *until > Instant::now());
        parked.contains_key(&work)
    }

    fn park(&self, work: WorkId) {
        self.parked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(work, Instant::now() + RETRY_AFTER);
    }

    /// Hear every track without a current analysis; see the module docs.
    pub async fn sweep(&self) {
        if !self.music_exists().await {
            return;
        }
        self.models.want();
        let Some(audio) = self.models.audio() else {
            return;
        };
        let Some(prompts) = self.prompts().await else {
            return;
        };
        let model = model();
        let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
        let mut run = None;
        let mut after = None;
        loop {
            let unheard_before = OffsetDateTime::now_utc() - UNHEARD_RETRY;
            let page = match self
                .storage
                .music_tracks_missing_sonic(model, unheard_before, after, PAGE)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "music sonic: listing tracks failed");
                    break;
                }
            };
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.work);
            let page: Vec<SonicCandidate> = page
                .into_iter()
                .filter(|candidate| !self.parked(candidate.work))
                .collect();
            if page.is_empty() {
                continue;
            }
            let guard = run.get_or_insert_with(|| {
                let guard = self.task.start();
                guard.step(BackgroundStep::AnalysingMusic, None);
                guard
            });
            let mut heard = Vec::with_capacity(page.len());
            for candidate in page {
                let turn = guard.take_turn(&self.turns, &mut gate).await;
                let work = self.storage.get_work(candidate.work).await.ok().flatten();
                guard.working_on(work.as_ref());
                let ok = match self.hear(&audio, &prompts, &candidate).await {
                    Ok(record) => match self.storage.record_music_sonic(&record).await {
                        Ok(recorded) => {
                            heard.push(candidate.work);
                            recorded
                        }
                        Err(error) => {
                            tracing::warn!(work = %candidate.work, %error,
                                "music sonic: recording failed");
                            self.park(candidate.work);
                            false
                        }
                    },
                    Err(error) => {
                        tracing::warn!(work = %candidate.work, %error,
                            "music sonic: the model couldn't run");
                        self.park(candidate.work);
                        false
                    }
                };
                guard.working_on(None);
                guard.finished(ok);
                drop(turn);
            }
            if let Err(error) = self.storage.roll_up_music_sonic(model, &heard).await {
                tracing::warn!(%error, "music sonic: averaging albums and artists failed");
            }
        }
        self.retag(&prompts, model).await;
        if run.is_some()
            && let Err(error) = self.storage.prune_music_sonic().await
        {
            tracing::warn!(%error, "music sonic: pruning vectors failed");
        }
    }

    /// Tag again every track heard under other captions or thresholds, from
    /// the vector kept for it: a dot product per caption, no decoding and no
    /// model, so a library is retagged in moments. Albums and artists are
    /// averaged again after each page.
    async fn retag(&self, prompts: &Prompts, model: &str) {
        let tagged_with = version(&BANKS);
        let mut after = None;
        loop {
            let page = match self
                .storage
                .music_sonic_to_retag(model, &tagged_with, after, RETAG_PAGE)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "music sonic: listing tracks to retag failed");
                    return;
                }
            };
            let Some(last) = page.last() else {
                return;
            };
            after = Some(last.work);
            let mut retagged = Vec::with_capacity(page.len());
            for track in page {
                match self
                    .storage
                    .retag_music_sonic(track.work, &prompts.tags(&track.vector), &tagged_with)
                    .await
                {
                    Ok(()) => retagged.push(track.work),
                    Err(error) => {
                        tracing::warn!(work = %track.work, %error, "music sonic: retagging failed");
                    }
                }
            }
            if let Err(error) = self.storage.roll_up_music_sonic(model, &retagged).await {
                tracing::warn!(%error, "music sonic: averaging albums and artists failed");
            }
        }
    }

    /// What the model hears of `candidate`'s file. A file with no audio,
    /// one ffmpeg can't read, or silence is heard as nothing.
    ///
    /// # Errors
    /// The model failing to run, which leaves the track to try again.
    async fn hear(
        &self,
        audio: &Path,
        prompts: &Prompts,
        candidate: &SonicCandidate,
    ) -> Result<SonicRecord, String> {
        let file = &candidate.file;
        let duration_ms = ProbeReport::deserialize(&file.probe.0)
            .ok()
            .and_then(|probe| probe.duration_ms);
        let path = Path::new(&file.path);
        let clips: Vec<Vec<f32>> = futures::stream::iter(window_starts(duration_ms))
            .map(|start| self.decode(path, start))
            .buffered(DECODES)
            .filter_map(|clip| async move {
                match clip {
                    Ok(clip) if !silent(&clip) => Some(clip),
                    Ok(_) => None,
                    Err(error) => {
                        tracing::debug!(%error, "music sonic: a window didn't decode");
                        None
                    }
                }
            })
            .collect()
            .await;
        let windows = tokio::task::spawn_blocking(move || {
            clips
                .iter()
                .map(|clip| clap::log_mel(clip))
                .collect::<Vec<_>>()
        })
        .await
        .map_err(|e| e.to_string())?;
        let vector = if windows.is_empty() {
            None
        } else {
            let vectors = clap::embed(self.runner.as_ref(), audio, &windows)
                .await
                .map_err(|e| e.to_string())?;
            mean_direction(vectors.iter().map(Vec::as_slice))
        };
        Ok(SonicRecord {
            work: candidate.work,
            file: file.id,
            size_bytes: file.size_bytes,
            mtime: file.mtime,
            model: model().to_string(),
            tags: vector
                .as_deref()
                .map(|vector| prompts.tags(vector))
                .unwrap_or_default(),
            tagged_with: version(&BANKS),
            vector,
            analysed_at: OffsetDateTime::now_utc(),
        })
    }

    /// Up to 10 s of `path`'s first audio track from `start` seconds, mono
    /// at [`clap::SAMPLE_RATE`]: the mean of its left and right, as
    /// `librosa` makes mono, after ffmpeg mixes anything wider to stereo.
    async fn decode(&self, path: &Path, start: f64) -> Result<Vec<f32>, String> {
        let args: Vec<String> = [
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-ss",
            &format!("{start:.3}"),
            "-i",
            &path.to_string_lossy(),
            "-t",
            "10",
            "-map",
            "0:a:0?",
            "-vn",
            "-sn",
            "-dn",
            "-ac",
            "2",
            "-ar",
            &clap::SAMPLE_RATE.to_string(),
            "-f",
            "f32le",
            "-",
        ]
        .map(String::from)
        .to_vec();
        let output = crate::subprocess::command_output(&self.ffmpeg, &args, DECODE_TIMEOUT)
            .await
            .map_err(|e| e.to_string())?;
        Ok(output
            .stdout
            .as_chunks::<8>()
            .0
            .iter()
            .take(clap::WINDOW_SAMPLES)
            .map(|frame| {
                let left = f32::from_le_bytes([frame[0], frame[1], frame[2], frame[3]]);
                let right = f32::from_le_bytes([frame[4], frame[5], frame[6], frame[7]]);
                (left + right) / 2.0
            })
            .collect())
    }
}

/// Where each window starts, in seconds: up to [`WINDOWS`], none
/// overlapping, spread evenly from a tenth in to 10 s before the last
/// tenth; one in the middle when only one fits there, and the whole of a
/// track of 10 s or less, or of unknown length.
fn window_starts(duration_ms: Option<u64>) -> Vec<f64> {
    let Some(duration) = duration_ms.map(|ms| ms as f64 / 1000.0) else {
        return vec![0.0];
    };
    let window = clap::WINDOW_SAMPLES as f64 / f64::from(clap::SAMPLE_RATE);
    if duration <= window {
        return vec![0.0];
    }
    let first = duration * 0.1;
    let last = duration * 0.9 - window;
    let fit = if last > first {
        ((last - first) / window) as usize + 1
    } else {
        1
    };
    let count = fit.min(WINDOWS);
    if count == 1 {
        return vec![(duration - window) / 2.0];
    }
    (0..count)
        .map(|n| first + (last - first) * n as f64 / (count - 1) as f64)
        .collect()
}

/// Whether `clip` is too short or too quiet to hear.
fn silent(clip: &[f32]) -> bool {
    if clip.len() < SHORTEST {
        return true;
    }
    let power = clip.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / clip.len() as f64;
    power.sqrt() < SILENCE_RMS
}

#[cfg(test)]
mod tests;
