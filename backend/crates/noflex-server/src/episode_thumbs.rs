// SPDX-License-Identifier: AGPL-3.0-only
//
// Fallback thumbnails for episodes the scanner found no local `Thumb`
// for: one frame grabbed ~20% into the runtime, written under the image
// cache as a `Generated`-source row. Runs as a background sweep (after
// each scan and hourly) so it never slows a scan. Episodes holding a
// thumb from any source are skipped; a local or provider thumb found
// later outranks the generated one, which the scanner never deletes.

use std::{collections::HashMap, path::PathBuf, sync::Arc};

use noflex_core::{DomainEvent, DomainEventBus, ImageKind, WorkId, WorkKind, turns::Turns};
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle, pressure::Resource,
};
use noflex_storage::{
    Storage,
    domain::{Image, ImageSource, ImageTarget, MediaFile, Work},
};
use noflex_transcoder::hwdecode::HwDecoder;
use tokio::{
    sync::{broadcast::error::RecvError, mpsc},
    task::JoinHandle,
    time::{Duration, Instant, interval_at},
};

use crate::subprocess::{
    CommandError, FRAME_TO_STDOUT, FrameError, TO_RGB, decode_args, even_height, frame_jpeg,
    is_hdr, keyframe_output, sdr_scale, video_size,
};

const SWEEP_PAGE: u32 = 32;
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// A single-frame grab after an input seek decodes one GOP at most.
const GRAB_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// The listing has no failure state, so failures are remembered in
/// memory to avoid re-running ffmpeg on them every sweep.
const FAILURE_BACKOFF: Duration = Duration::from_secs(24 * 60 * 60);
const THUMB_WIDTH: u32 = 640;
/// zenjpeg's quality: SSIMULACRA2 about 84 on episode stills, a point above
/// what ffmpeg's `-q:v 3` reached before, in about 90% of its bytes.
const JPEG_QUALITY: u8 = 85;
/// Directory under the image cache root holding `<work id>.jpg`.
pub const THUMB_DIR: &str = "episode-thumbs";

#[derive(Debug, thiserror::Error)]
pub enum EpisodeThumbError {
    #[error("storage: {0}")]
    Storage(#[from] noflex_storage::StorageError),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("thumbnails are only generated for episodes")]
    NotEpisode,
    #[error("episode has no media file")]
    NoMedia,
    #[error("media has no usable duration")]
    MissingDuration,
    #[error("no frame came out of the source")]
    NoFrame,
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Command(#[from] CommandError),
}

#[derive(Clone)]
pub struct EpisodeThumbWorker {
    storage: Arc<dyn Storage>,
    ffmpeg_path: PathBuf,
    cache_root: PathBuf,
    /// Decodes on the GPU what it proved it can.
    decoder: HwDecoder,
    /// Each sweep waits between items while the host is under pressure.
    pressure: PressureHandle,
    turns: Turns,
    backoff: Arc<std::sync::Mutex<HashMap<WorkId, Instant>>>,
    task: BackgroundTaskHandle,
}

impl EpisodeThumbWorker {
    /// `cache_root` is the image cache dir the image route serves from.
    pub fn new(storage: Arc<dyn Storage>, ffmpeg_path: PathBuf, cache_root: PathBuf) -> Self {
        Self {
            storage,
            ffmpeg_path,
            cache_root,
            decoder: HwDecoder::default(),
            pressure: PressureHandle::unmonitored(),
            turns: Turns::new(),
            backoff: Arc::default(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::EpisodeThumbnails),
        }
    }

    /// Decode sources on the GPU where `decoder` proved it can.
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

    /// Sweep once now, then after every `ScanCompleted` and hourly.
    pub fn spawn(self: Arc<Self>, events: &DomainEventBus) -> JoinHandle<()> {
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(forward_events(events.clone(), tx.clone()));
        tokio::spawn(self.run(rx, tx))
    }

    async fn run(self: Arc<Self>, mut rx: mpsc::Receiver<()>, _keepalive: mpsc::Sender<()>) {
        let mut tick = interval_at(Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
        self.run_sweep().await;
        loop {
            tokio::select! {
                message = rx.recv() => match message {
                    Some(()) => self.run_sweep().await,
                    None => break,
                },
                _ = tick.tick() => self.run_sweep().await,
            }
        }
    }

    /// Generate a thumb for every episode still lacking one. Episodes
    /// that failed within the last day are skipped.
    pub async fn run_sweep(&self) {
        let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
        let run = self.task.start();
        run.step(BackgroundStep::EpisodeThumbnails, None);
        let mut cursor = None;
        loop {
            let page = match self
                .storage
                .works_missing_image(
                    WorkKind::Episode,
                    ImageKind::Thumb,
                    ImageSource::ALL,
                    SWEEP_PAGE,
                    cursor,
                )
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "episode thumb sweep listing failed");
                    return;
                }
            };
            for work in &page.items {
                if self.backed_off(work.id) {
                    continue;
                }
                let _turn = run.take_turn(&self.turns, &mut gate).await;
                run.working_on(Some(work));
                let generated = self.generate(work).await;
                run.working_on(None);
                run.finished(generated.is_ok());
                if let Err(error) = generated {
                    tracing::warn!(work = %work.id, %error, "episode thumb generation failed");
                    self.park(work.id);
                }
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => return,
            }
        }
    }

    fn backed_off(&self, work: WorkId) -> bool {
        let Ok(mut backoff) = self.backoff.lock() else {
            return false;
        };
        match backoff.get(&work) {
            Some(until) if *until > Instant::now() => true,
            Some(_) => {
                backoff.remove(&work);
                false
            }
            None => false,
        }
    }

    fn park(&self, work: WorkId) {
        if let Ok(mut backoff) = self.backoff.lock() {
            backoff.insert(work, Instant::now() + FAILURE_BACKOFF);
        }
    }

    /// Grab a frame of `episode`'s first media part into the image cache
    /// and record it as the episode's `Thumb`. Returns `None` without
    /// writing a row when a `Thumb` appeared meanwhile (e.g. a scan found
    /// a local one).
    ///
    /// # Errors
    /// [`EpisodeThumbError::NotEpisode`] for other work kinds;
    /// [`EpisodeThumbError::MissingDuration`] when neither the edition
    /// nor the stored probe knows the runtime; ffmpeg failures otherwise.
    /// No partial file is left behind on error.
    pub async fn generate(&self, episode: &Work) -> Result<Option<Image>, EpisodeThumbError> {
        if episode.kind != WorkKind::Episode {
            return Err(EpisodeThumbError::NotEpisode);
        }
        let (media, duration_ms) = self.source(episode.id).await?;

        let dir = self.cache_root.join(THUMB_DIR);
        tokio::fs::create_dir_all(&dir).await?;
        let dest = dir.join(format!("{}.jpg", episode.id));
        let decode = decode_args(&self.decoder, &media);
        let jpeg = self
            .grab(
                &media.path,
                &decode,
                &scale_filter(&media.probe.0),
                seek_ms(duration_ms),
            )
            .await?;

        let target = ImageTarget::Work(episode.id);
        if self
            .storage
            .image(target, ImageKind::Thumb, ImageSource::ALL)
            .await?
            .is_some()
        {
            return Ok(None);
        }
        // Unique temp sibling + rename: concurrent sweeps never publish a
        // partial file.
        let tmp = dir.join(format!(".{}.{}.jpg", episode.id, uuid::Uuid::now_v7()));
        let written = tokio::fs::write(&tmp, jpeg).await;
        if let Err(error) = written.and(tokio::fs::rename(&tmp, &dest).await) {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(error.into());
        }
        let image = Image {
            target,
            kind: ImageKind::Thumb,
            source: ImageSource::Generated,
            path: dest.to_string_lossy().into_owned(),
            width: None,
            height: None,
            language: None,
            provider: None,
        };
        self.storage.upsert_image(&image).await?;
        Ok(Some(image))
    }

    /// The episode's first media part and its runtime.
    async fn source(&self, episode: WorkId) -> Result<(MediaFile, u64), EpisodeThumbError> {
        let mut editions = self.storage.editions_for_work(episode).await?;
        editions.sort_by_key(|e| e.id.into_uuid());
        for edition in editions {
            let Some(media) = self
                .storage
                .media_files_for_edition(edition.id)
                .await?
                .into_iter()
                .min_by_key(|m| m.part_index)
            else {
                continue;
            };
            let duration_ms = edition
                .runtime_ms
                .and_then(|ms| u64::try_from(ms).ok())
                .or_else(|| {
                    media
                        .probe
                        .0
                        .pointer("/duration_ms")
                        .and_then(|v| v.as_u64())
                })
                .filter(|ms| *ms > 0)
                .ok_or(EpisodeThumbError::MissingDuration)?;
            return Ok((media, duration_ms));
        }
        Err(EpisodeThumbError::NoMedia)
    }

    /// The first keyframe from `at_ms`, decoded with `decode` in front, as a
    /// JPEG.
    async fn grab(
        &self,
        source: &str,
        decode: &[String],
        scale: &str,
        at_ms: u64,
    ) -> Result<Vec<u8>, EpisodeThumbError> {
        // Only keyframes are decoded, so the seek doesn't decode its way
        // through a GOP of 4K to reach one exact frame nobody needs.
        let mut args = vec![
            "-hide_banner".to_string(),
            "-loglevel".to_string(),
            "error".to_string(),
            "-ss".to_string(),
            format!("{}.{:03}", at_ms / 1000, at_ms % 1000),
            "-i".to_string(),
            source.to_string(),
            "-an".to_string(),
            "-sn".to_string(),
            "-dn".to_string(),
            "-vf".to_string(),
            format!("{scale},{TO_RGB}"),
            "-frames:v".to_string(),
            "1".to_string(),
        ];
        args.extend(FRAME_TO_STDOUT.map(String::from));
        let (_, output) = keyframe_output(&self.ffmpeg_path, decode, &args, GRAB_TIMEOUT).await?;
        // ffmpeg exits 0 without writing when the seek lands past the
        // last frame.
        frame_jpeg(output.stdout, JPEG_QUALITY)
            .await?
            .ok_or(EpisodeThumbError::NoFrame)
    }
}

/// Scales to [`THUMB_WIDTH`], tone-mapping HDR to SDR where the probe has the
/// size the tone-mapper needs.
fn scale_filter(probe: &serde_json::Value) -> String {
    match video_size(probe) {
        Some((width, height)) => sdr_scale(
            is_hdr(probe),
            THUMB_WIDTH,
            even_height(width, height, THUMB_WIDTH),
        ),
        None => format!("scale={THUMB_WIDTH}:-2"),
    }
}

/// 20% into the runtime, which skips cold opens and title cards, kept
/// at least a second before the end so the seek always lands on a frame.
pub fn seek_ms(duration_ms: u64) -> u64 {
    (duration_ms / 5).min(duration_ms.saturating_sub(1000))
}

async fn forward_events(bus: DomainEventBus, tx: mpsc::Sender<()>) {
    let mut rx = bus.subscribe();
    loop {
        match rx.recv().await {
            Ok(DomainEvent::ScanCompleted { .. }) => {
                // A full channel already holds a pending sweep.
                let _ = tx.try_send(());
            }
            Ok(_) => {}
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(missed, "episode thumb worker lagged; events dropped");
            }
            Err(RecvError::Closed) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::seek_ms;

    #[test]
    fn seek_is_a_fifth_in_and_clamped_before_the_end() {
        assert_eq!(seek_ms(2_700_000), 540_000);
        assert_eq!(seek_ms(1_100), 100);
        assert_eq!(seek_ms(1_000), 0);
        assert_eq!(seek_ms(500), 0);
    }
}
