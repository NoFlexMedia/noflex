// SPDX-License-Identifier: AGPL-3.0-only
//
// Finds episodes' intros and credits from the audio they share with their
// neighbours. Each episode's first part is printed once per version of the
// file (the start and end of its audio, see `noflex_segments::audio`), and
// every series that gains a print is detected again from what's stored, so an
// episode arriving next week costs one decode, not a season's.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use noflex_core::{
    DomainEvent, DomainEventBus, EditionId, Segment, SegmentKind, SegmentSource, WorkId,
};
use noflex_segments::{audio::AudioPrint, detect};
use noflex_storage::{
    Storage, StorageError,
    domain::{AudioPrints, Edition, EpisodeAudioPrints, MediaFile},
};
use time::OffsetDateTime;
use tokio::{
    sync::{Notify, broadcast::error::RecvError, mpsc},
    task::JoinHandle,
    time::{Duration, Instant, interval_at},
};

use crate::subprocess::{CommandError, command_output};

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
const FAILURE_BACKOFF: Duration = Duration::from_secs(24 * 60 * 60);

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
}

/// Prints episodes' audio and detects their intros and credits from it.
pub struct SegmentWorker {
    storage: Arc<dyn Storage>,
    ffmpeg_path: PathBuf,
    /// Editions that failed, and when to try them again. In memory, as the
    /// listing has no failure state; a restart tries them all once more.
    backoff: Mutex<HashMap<EditionId, Instant>>,
}

impl SegmentWorker {
    pub fn new(storage: Arc<dyn Storage>, ffmpeg_path: PathBuf) -> Self {
        Self {
            storage,
            ffmpeg_path,
            backoff: Mutex::default(),
        }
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
    /// series that gained one. Failures are logged and backed off.
    pub async fn sweep(&self) {
        let mut printed: HashSet<WorkId> = HashSet::new();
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
                if self.backed_off(edition.id) {
                    continue;
                }
                match self.print(edition).await {
                    Ok(series) => {
                        printed.insert(series);
                    }
                    Err(error) => {
                        tracing::warn!(edition = %edition.id, %error, "segments: printing audio failed");
                        self.back_off(edition.id);
                    }
                }
            }
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        for series in printed {
            if let Err(error) = self.detect_series(series).await {
                tracing::warn!(%series, %error, "segments: detecting a series failed");
            }
        }
    }

    fn backed_off(&self, edition: EditionId) -> bool {
        let Ok(mut backoff) = self.backoff.lock() else {
            return false;
        };
        match backoff.get(&edition) {
            Some(until) if *until > Instant::now() => true,
            Some(_) => {
                backoff.remove(&edition);
                false
            }
            None => false,
        }
    }

    fn back_off(&self, edition: EditionId) {
        if let Ok(mut backoff) = self.backoff.lock() {
            backoff.insert(edition, Instant::now() + FAILURE_BACKOFF);
        }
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
