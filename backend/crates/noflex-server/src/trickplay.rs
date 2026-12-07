// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use noflex_core::{
    DomainEvent, DomainEventBus, EditionId, WorkKind, events::AnalysisFeature, turns::Turns,
};
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle, pressure::Resource,
};
use noflex_storage::{
    Storage,
    domain::{Edition, MediaFile, TrickplayAsset, TrickplayChapterCue, TrickplaySheet},
};
use noflex_transcoder::hwdecode::HwDecoder;
use time::OffsetDateTime;
use tokio::{
    sync::{broadcast::error::RecvError, mpsc},
    task::JoinHandle,
    time::{Duration, Instant, interval_at},
};

use crate::subprocess::{
    CommandError, Decoded, FRAME_TO_STDOUT, FrameError, TO_RGB, command_output, decode_args,
    decode_output, even_height, frame_jpeg, is_hdr, keyframe_output, sdr_scale,
};

const INTERVAL_MS: u64 = 10_000;
const THUMB_WIDTH: u32 = 160;
const TILE_COLUMNS: u32 = 10;
const TILE_ROWS: u32 = 10;
/// zenjpeg's quality: SSIMULACRA2 about 81 on sheets of episode stills, 3
/// points under ffmpeg's `-q:v 3` before, in 80% of its bytes. Tiles are
/// 160 px glimpses while scrubbing; matching the old score (q90) saved
/// nothing, as a grid of small tiles is all edges.
const JPEG_QUALITY: u8 = 85;
const SWEEP_PAGE: u32 = 32;
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// One sheet reads at most `TILE_COLUMNS * TILE_ROWS * INTERVAL_MS` (~17 min)
/// of source and decodes only its keyframes, so a fixed bound is generous
/// even for 4K on the CPU; past it the decode is hung.
const SHEET_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const PROBE_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// The storage listing has no failure state, so the sweep remembers
/// failures in memory to avoid re-running ffmpeg on them every hour.
const FAILURE_BACKOFF: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Debug, thiserror::Error)]
pub enum TrickplayError {
    #[error("storage: {0}")]
    Storage(#[from] noflex_storage::StorageError),
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("probe output: {0}")]
    ProbeJson(#[from] serde_json::Error),
    #[error("media has no usable video duration")]
    MissingDuration,
    #[error("media has no usable video dimensions")]
    MissingDimensions,
    #[error("trickplay is only generated for movies and episodes")]
    NotVideo,
    #[error("no frame came out of the source")]
    NoFrame,
    #[error(transparent)]
    Frame(#[from] FrameError),
    #[error(transparent)]
    Command(#[from] CommandError),
}

#[derive(Clone)]
pub struct TrickplayWorker {
    storage: Arc<dyn Storage>,
    ffmpeg_path: PathBuf,
    ffprobe_path: PathBuf,
    cache_root: PathBuf,
    /// Decodes on the GPU what it proved it can.
    decoder: HwDecoder,
    /// Each sweep waits between items while the host is under pressure.
    pressure: PressureHandle,
    turns: Turns,
    /// Edition → earliest next sweep attempt. Non-video editions are
    /// parked for the process lifetime.
    backoff: Arc<std::sync::Mutex<std::collections::HashMap<EditionId, Option<Instant>>>>,
    task: BackgroundTaskHandle,
}

impl TrickplayWorker {
    pub fn new(storage: Arc<dyn Storage>, ffmpeg_path: PathBuf, cache_root: PathBuf) -> Self {
        let ffprobe_path = ffmpeg_path.with_file_name(if cfg!(windows) {
            "ffprobe.exe"
        } else {
            "ffprobe"
        });
        Self {
            storage,
            ffmpeg_path,
            ffprobe_path,
            cache_root,
            decoder: HwDecoder::default(),
            pressure: PressureHandle::unmonitored(),
            turns: Turns::new(),
            backoff: Arc::default(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::Trickplay),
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

    /// Probe with `path` rather than the ffprobe beside `ffmpeg_path`.
    pub fn with_ffprobe_path(mut self, path: PathBuf) -> Self {
        self.ffprobe_path = path;
        self
    }

    pub fn spawn(self: Arc<Self>, events: &DomainEventBus) -> JoinHandle<()> {
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(forward_events(events.clone(), tx.clone()));
        tokio::spawn(self.run(rx, tx, events.clone()))
    }

    async fn run(
        self: Arc<Self>,
        mut rx: mpsc::Receiver<()>,
        _keepalive: mpsc::Sender<()>,
        events: DomainEventBus,
    ) {
        let mut tick = interval_at(Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
        self.run_sweep_on(Some(&events)).await;
        loop {
            tokio::select! {
                message = rx.recv() => match message {
                    Some(()) => self.run_sweep_on(Some(&events)).await,
                    None => break,
                },
                _ = tick.tick() => self.run_sweep_on(Some(&events)).await,
            }
        }
    }

    /// Run a standalone sweep without an event bus.
    pub async fn run_sweep(&self) {
        self.run_sweep_on(None).await;
    }

    async fn run_sweep_on(&self, events: Option<&DomainEventBus>) {
        let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
        let run = self.task.start();
        run.step(BackgroundStep::Trickplay, None);
        let mut cursor = None;
        loop {
            let page = match self
                .storage
                .editions_missing_trickplay(SWEEP_PAGE, cursor)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "trickplay sweep listing failed");
                    return;
                }
            };
            if page.items.is_empty() {
                return;
            }
            let next = page.next_cursor;
            for edition in page.items {
                if self.backed_off(edition.id) {
                    continue;
                }
                let _turn = run.take_turn(&self.turns, &mut gate).await;
                let work = self.storage.get_work(edition.work_id).await.ok().flatten();
                run.working_on(work.as_ref());
                match self.generate(&edition).await {
                    Ok(_) => {
                        run.finished(true);
                        if let (Some(bus), Some(work)) = (events, work.as_ref())
                            && matches!(work.kind, WorkKind::Movie | WorkKind::Episode)
                        {
                            bus.emit(DomainEvent::AnalysisCompleted {
                                library: work.library_id,
                                work: work.id,
                                kind: work.kind,
                                feature: AnalysisFeature::Trickplay,
                            });
                        }
                    }
                    Err(TrickplayError::NotVideo) => self.park(edition.id, None),
                    Err(error) => {
                        tracing::warn!(edition = %edition.id, %error, "trickplay generation failed");
                        self.park(edition.id, Some(Instant::now() + FAILURE_BACKOFF));
                        run.finished(false);
                    }
                }
                run.working_on(None);
            }
            match next {
                Some(next) => cursor = Some(next),
                None => return,
            }
        }
    }

    fn backed_off(&self, edition: EditionId) -> bool {
        let Ok(mut backoff) = self.backoff.lock() else {
            return false;
        };
        match backoff.get(&edition) {
            Some(None) => true,
            Some(Some(until)) if *until > Instant::now() => true,
            Some(Some(_)) => {
                backoff.remove(&edition);
                false
            }
            None => false,
        }
    }

    fn park(&self, edition: EditionId, until: Option<Instant>) {
        if let Ok(mut backoff) = self.backoff.lock() {
            backoff.insert(edition, until);
        }
    }

    /// Render and persist trickplay for `edition`.
    ///
    /// # Errors
    /// [`TrickplayError::NotVideo`] unless the edition's work is a movie
    /// or episode; ffmpeg/ffprobe failures and timeouts otherwise.
    pub async fn generate(&self, edition: &Edition) -> Result<TrickplayAsset, TrickplayError> {
        let is_video = self
            .storage
            .get_work(edition.work_id)
            .await?
            .is_some_and(|work| matches!(work.kind, WorkKind::Movie | WorkKind::Episode));
        if !is_video {
            return Err(TrickplayError::NotVideo);
        }
        let Some(media) = self
            .storage
            .media_files_for_edition(edition.id)
            .await?
            .into_iter()
            .min_by_key(|media| media.part_index)
        else {
            return Err(TrickplayError::MissingDuration);
        };
        let stored_probe = stored_probe_info(&media);
        let needs_probe = edition.runtime_ms.is_none() && stored_probe.duration_ms.is_none()
            || stored_probe.width.is_none()
            || stored_probe.height.is_none();
        let probe = if needs_probe {
            self.probe(&media).await?
        } else {
            ProbeInfo::default()
        };
        let duration_ms = edition
            .runtime_ms
            .and_then(|value| u64::try_from(value).ok())
            .or(stored_probe.duration_ms)
            .or(probe.duration_ms)
            .filter(|duration| *duration > 0)
            .ok_or(TrickplayError::MissingDuration)?;
        let source_width = stored_probe
            .width
            .or(probe.width)
            .filter(|width| *width > 0);
        let source_height = stored_probe
            .height
            .or(probe.height)
            .filter(|height| *height > 0);
        let (source_width, source_height) = source_width
            .zip(source_height)
            .ok_or(TrickplayError::MissingDimensions)?;
        let thumb_height = even_height(source_width, source_height, THUMB_WIDTH);
        let frame_count = duration_ms.div_ceil(INTERVAL_MS).max(1);
        let tiles_per_sheet = u64::from(TILE_COLUMNS * TILE_ROWS);
        let sheet_count = frame_count.div_ceil(tiles_per_sheet);

        let root = self.cache_root.join("trickplay");
        tokio::fs::create_dir_all(&root).await?;
        let edition_dir = root.join(edition.id.to_string());
        tokio::fs::create_dir_all(&edition_dir).await?;
        let nonce = uuid::Uuid::now_v7();
        let temp_dir = edition_dir.join(format!(".{nonce}.tmp"));
        tokio::fs::create_dir(&temp_dir).await?;
        let generated = self
            .render_sheets(
                &media,
                edition.id,
                &temp_dir,
                frame_count,
                tiles_per_sheet,
                thumb_height,
            )
            .await;
        if let Err(error) = generated {
            let _ = tokio::fs::remove_dir_all(&temp_dir).await;
            return Err(error);
        }

        let vtt = build_vtt(
            edition.id,
            duration_ms,
            frame_count,
            thumb_height,
            tiles_per_sheet,
        );
        tokio::fs::write(temp_dir.join("index.vtt"), vtt).await?;
        // Versioned directories keep the previously published manifest
        // readable until the replacement is committed to storage.
        let final_dir = edition_dir.join(nonce.to_string());
        if let Err(error) = tokio::fs::rename(&temp_dir, &final_dir).await {
            let _ = tokio::fs::remove_dir_all(&temp_dir).await;
            return Err(error.into());
        }

        let sheets = (0..sheet_count)
            .map(|index| TrickplaySheet {
                edition_id: edition.id,
                index: index as u32,
                path: final_dir
                    .join(format!("sheet-{index:04}.jpg"))
                    .to_string_lossy()
                    .into_owned(),
                tile_count: (frame_count - index * tiles_per_sheet).min(tiles_per_sheet) as u32,
            })
            .collect();
        let asset = TrickplayAsset {
            edition_id: edition.id,
            vtt_path: final_dir.join("index.vtt").to_string_lossy().into_owned(),
            thumb_width: THUMB_WIDTH,
            thumb_height,
            tile_columns: TILE_COLUMNS,
            tile_rows: TILE_ROWS,
            interval_ms: INTERVAL_MS,
            source_media_mtime: media.mtime,
            source_fingerprint: source_fingerprint(&media),
            generated_at: OffsetDateTime::now_utc(),
            sheets,
            chapter_cues: chapter_cues(
                edition,
                frame_count,
                duration_ms,
                thumb_height,
                tiles_per_sheet,
            ),
        };
        if let Err(error) = self.storage.upsert_trickplay(&asset).await {
            let _ = tokio::fs::remove_dir_all(&final_dir).await;
            return Err(error.into());
        }
        cleanup_version_dirs(&root, &edition_dir, &final_dir).await;
        Ok(asset)
    }

    async fn render_sheets(
        &self,
        media: &MediaFile,
        edition: EditionId,
        output_dir: &Path,
        frame_count: u64,
        tiles_per_sheet: u64,
        thumb_height: u32,
    ) -> Result<(), TrickplayError> {
        let sheet_count = frame_count.div_ceil(tiles_per_sheet);
        let decode = decode_args(&self.decoder, media);
        let scale = sdr_scale(is_hdr(&media.probe.0), THUMB_WIDTH, thumb_height);
        let mut decoded = Decoded::Keyframes;
        for index in 0..sheet_count {
            let tile_count = (frame_count - index * tiles_per_sheet).min(tiles_per_sheet);
            let start_ms = index * tiles_per_sheet * INTERVAL_MS;
            let sheet_path = output_dir.join(format!("sheet-{index:04}.jpg"));
            let filter = format!(
                "fps=1/{}:start_time=0,{scale},tile={}x{}:nb_frames={}:padding=0:margin=0,{TO_RGB}",
                INTERVAL_MS / 1000,
                TILE_COLUMNS,
                TILE_ROWS,
                tile_count
            );
            // A tile only has to show about where it is: keyframes alone are
            // a fraction of the decoding, and every tile still lands within
            // a GOP of its time. A source without them is decoded whole for
            // every sheet once one sheet found none.
            let mut args = vec![
                "-hide_banner".to_string(),
                "-loglevel".to_string(),
                "error".to_string(),
                "-ss".to_string(),
                format_seconds(start_ms),
                "-i".to_string(),
                media.path.clone(),
                "-an".to_string(),
                "-sn".to_string(),
                "-vf".to_string(),
                filter,
                "-frames:v".to_string(),
                "1".to_string(),
            ];
            args.extend(FRAME_TO_STDOUT.map(String::from));
            let rendered = match decoded {
                Decoded::Keyframes => {
                    keyframe_output(&self.ffmpeg_path, &decode, &args, SHEET_TIMEOUT).await
                }
                Decoded::Every => decode_output(&self.ffmpeg_path, &decode, &args, SHEET_TIMEOUT)
                    .await
                    .map(|output| (Decoded::Every, output)),
            };
            let (sheet_decoded, output) = rendered.inspect_err(|_| {
                tracing::debug!(%edition, sheet = index, "ffmpeg trickplay sheet failed");
            })?;
            decoded = sheet_decoded;
            let jpeg = frame_jpeg(output.stdout, JPEG_QUALITY)
                .await?
                .ok_or(TrickplayError::NoFrame)?;
            tokio::fs::write(sheet_path, jpeg).await?;
        }
        Ok(())
    }

    async fn probe(&self, media: &MediaFile) -> Result<ProbeInfo, TrickplayError> {
        let args = vec![
            "-v".to_string(),
            "error".to_string(),
            "-select_streams".to_string(),
            "v:0".to_string(),
            "-show_entries".to_string(),
            "format=duration:stream=width,height".to_string(),
            "-of".to_string(),
            "json".to_string(),
            media.path.clone(),
        ];
        let output = command_output(&self.ffprobe_path, &args, PROBE_TIMEOUT).await?;
        let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        Ok(ProbeInfo {
            duration_ms: value
                .pointer("/format/duration")
                .and_then(json_number)
                .map(|seconds| (seconds * 1000.0).ceil() as u64),
            width: value
                .pointer("/streams/0/width")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32),
            height: value
                .pointer("/streams/0/height")
                .and_then(|v| v.as_u64())
                .map(|v| v as u32),
        })
    }
}

#[derive(Default)]
struct ProbeInfo {
    duration_ms: Option<u64>,
    width: Option<u32>,
    height: Option<u32>,
}

async fn cleanup_version_dirs(root: &Path, edition_dir: &Path, retained: &Path) {
    let (Ok(root), Ok(edition_dir), Ok(retained)) = (
        tokio::fs::canonicalize(root).await,
        tokio::fs::canonicalize(edition_dir).await,
        tokio::fs::canonicalize(retained).await,
    ) else {
        return;
    };
    if edition_dir.parent() != Some(root.as_path())
        || retained.parent() != Some(edition_dir.as_path())
    {
        tracing::warn!(path = %edition_dir.display(), "refusing to clean trickplay cache outside root");
        return;
    }
    let mut entries = match tokio::fs::read_dir(&edition_dir).await {
        Ok(entries) => entries,
        Err(error) => {
            tracing::warn!(%error, path = %edition_dir.display(), "trickplay cache listing failed");
            return;
        }
    };
    loop {
        let entry = match entries.next_entry().await {
            Ok(Some(entry)) => entry,
            Ok(None) => break,
            Err(error) => {
                tracing::warn!(%error, path = %edition_dir.display(), "trickplay cache listing failed");
                break;
            }
        };
        let Ok(file_type) = entry.file_type().await else {
            continue;
        };
        let path = entry.path();
        if !file_type.is_dir() || path == retained {
            continue;
        }
        if let Err(error) = tokio::fs::remove_dir_all(&path).await {
            tracing::warn!(%error, path = %path.display(), "trickplay cache cleanup failed");
        }
    }
}

async fn forward_events(bus: DomainEventBus, tx: mpsc::Sender<()>) {
    let mut rx = bus.subscribe();
    loop {
        match rx.recv().await {
            Ok(DomainEvent::ScanCompleted { .. }) => {
                if let Err(error) = tx.try_send(()) {
                    tracing::warn!(%error, "trickplay sweep trigger dropped");
                }
            }
            Ok(_) => {}
            Err(RecvError::Lagged(missed)) => {
                tracing::warn!(missed, "trickplay worker lagged; events dropped");
            }
            Err(RecvError::Closed) => break,
        }
    }
}

fn stored_probe_info(media: &MediaFile) -> ProbeInfo {
    ProbeInfo {
        duration_ms: media
            .probe
            .0
            .pointer("/duration_ms")
            .and_then(|value| value.as_u64()),
        width: media
            .probe
            .0
            .pointer("/video/width")
            .or_else(|| media.probe.0.pointer("/streams/0/width"))
            .and_then(|value| value.as_u64())
            .map(|value| value as u32),
        height: media
            .probe
            .0
            .pointer("/video/height")
            .or_else(|| media.probe.0.pointer("/streams/0/height"))
            .and_then(|value| value.as_u64())
            .map(|value| value as u32),
    }
}

fn json_number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|value| value.parse().ok()))
        .filter(|value| value.is_finite() && *value > 0.0)
}

fn format_seconds(milliseconds: u64) -> String {
    format!("{}.{:03}", milliseconds / 1000, milliseconds % 1000)
}

fn source_fingerprint(media: &MediaFile) -> String {
    noflex_storage::canonical::media_source_fingerprint(&media.path, media.size_bytes, media.mtime)
}

fn format_vtt_time(milliseconds: u64) -> String {
    let hours = milliseconds / 3_600_000;
    let minutes = (milliseconds / 60_000) % 60;
    let seconds = (milliseconds / 1000) % 60;
    let millis = milliseconds % 1000;
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

pub fn build_vtt(
    edition: EditionId,
    duration_ms: u64,
    frame_count: u64,
    thumb_height: u32,
    tiles_per_sheet: u64,
) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for frame in 0..frame_count {
        let start = frame * INTERVAL_MS;
        let end = ((frame + 1) * INTERVAL_MS).min(duration_ms);
        let in_sheet = frame % tiles_per_sheet;
        let sheet = frame / tiles_per_sheet;
        let x = (in_sheet % u64::from(TILE_COLUMNS)) * u64::from(THUMB_WIDTH);
        let y = (in_sheet / u64::from(TILE_COLUMNS)) * u64::from(thumb_height);
        out.push_str(&format!(
            "{} --> {}\n/trickplay/{edition}/sheets/{sheet}#xywh={x},{y},{THUMB_WIDTH},{thumb_height}\n\n",
            format_vtt_time(start),
            format_vtt_time(end),
        ));
    }
    out
}

fn chapter_cues(
    edition: &Edition,
    frame_count: u64,
    duration_ms: u64,
    thumb_height: u32,
    tiles_per_sheet: u64,
) -> Vec<TrickplayChapterCue> {
    edition
        .chapters
        .iter()
        .filter(|chapter| chapter.position_ms >= 0)
        .map(|chapter| {
            let position = chapter.position_ms as u64;
            let frame = (position / INTERVAL_MS).min(frame_count - 1);
            let in_sheet = frame % tiles_per_sheet;
            TrickplayChapterCue {
                edition_id: edition.id,
                position_ms: chapter.position_ms,
                title: chapter.title.clone(),
                cue_start_ms: (frame * INTERVAL_MS) as i64,
                cue_end_ms: ((frame + 1) * INTERVAL_MS).min(duration_ms) as i64,
                sheet_index: (frame / tiles_per_sheet) as u32,
                x: (in_sheet % u64::from(TILE_COLUMNS)) as u32 * THUMB_WIDTH,
                y: (in_sheet / u64::from(TILE_COLUMNS)) as u32 * thumb_height,
                width: THUMB_WIDTH,
                height: thumb_height,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vtt_rolls_over_to_the_next_sheet() {
        let edition = EditionId::new();
        let vtt = build_vtt(edition, 1_010_000, 101, 90, 100);
        assert!(vtt.starts_with("WEBVTT\n\n"));
        assert!(vtt.contains(&format!(
            "/trickplay/{edition}/sheets/0#xywh=1440,810,160,90"
        )));
        assert!(vtt.contains(&format!("/trickplay/{edition}/sheets/1#xywh=0,0,160,90")));
        assert!(vtt.contains("00:16:40.000 --> 00:16:50.000"));
    }
}
