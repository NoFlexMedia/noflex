// SPDX-License-Identifier: AGPL-3.0-only

//! Music waveforms: how loud each track's file is along its length, in
//! [`WAVEFORM_BINS`] bins, for players' waveform seek bars.
//!
//! ffmpeg decodes a file to mono 16-bit PCM at [`SAMPLE_RATE`] on a pipe,
//! one thread at background priority; the samples are folded into short
//! blocks as they arrive, so a file of any length is read in bounded memory,
//! and the blocks into bins at the end. A five-minute track reads in well
//! under a second. Nothing needs a plugin: the server reads every music
//! track's files once, and again only when a file changes.
//!
//! Two ways in. `MediaFile.waveform` asks for a file it finds unread
//! ([`WaveformRequests::want`]), which is read in the background at most
//! [`ASKED_AT_ONCE`] at a time, as a request can't wait on a decode. And a
//! sweep fills in every music library after scans and hourly, a file per
//! turn at reading media, at the background gate for the processor and disk.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use noflex_core::{DomainEvent, DomainEventBus, MediaFileId, turns::Turns};
use noflex_plugin_host::{
    BackgroundStep, BackgroundTaskHandle, BackgroundTaskKind, PressureHandle, pressure::Resource,
};
use noflex_storage::{
    Storage,
    domain::MediaFile,
    waveform::{MediaWaveform, WAVEFORM_BINS, Waveform, WaveformRequests},
};
use noflex_transcoder::TranscodeInput;
use time::OffsetDateTime;
use tokio::{
    io::AsyncReadExt as _,
    sync::{Semaphore, broadcast::error::RecvError},
    task::JoinHandle,
    time::{Instant, interval_at},
};

use crate::subprocess::background_command;

/// Samples a second a file is decoded to. A bin of a three-minute track is
/// 900 ms, so 8 kHz keeps every peak a seek bar can show while costing a
/// fraction of decoding at the file's own rate.
const SAMPLE_RATE: u32 = 8_000;
/// Samples in a block as they arrive: 10 ms.
const BLOCK: usize = 80;
/// Most blocks held: past it, neighbours merge and blocks double, so an
/// hours-long mix is read in a megabyte.
const MAX_BLOCKS: usize = 1 << 16;
/// How long one file's read may take: a five-minute track takes under a
/// second, so only something wrong takes this long.
const READ_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// Files read at once for requests. Each is one ffmpeg thread.
const ASKED_AT_ONCE: usize = 2;
/// Requested files waiting at most; more are left to the sweep.
const MAX_WAITING: usize = 64;
/// Files listed at a time.
const PAGE: u32 = 50;
/// Due work is looked for this often without a scan to prompt it.
const SWEEP_INTERVAL: Duration = Duration::from_secs(60 * 60);
/// How long a file with nothing to read waits to be tried again, in case
/// what failed was passing (its disk away, say).
const UNREADABLE_RETRY: time::Duration = time::Duration::days(7);

/// What a read got wrong that may pass, so nothing is kept for the file.
#[derive(Debug, thiserror::Error)]
pub enum ReadError {
    #[error("ffmpeg didn't start: {0}")]
    Spawn(std::io::Error),
}

/// Blocks of decoded samples, folded as they arrive.
#[derive(Debug)]
struct Envelope {
    /// Samples a whole block holds.
    block: usize,
    /// Each whole block's highest absolute sample.
    peaks: Vec<u16>,
    /// Each whole block's sum of squares.
    squares: Vec<f64>,
    /// The block being filled.
    peak: u16,
    square: f64,
    fill: usize,
    samples: u64,
}

impl Envelope {
    fn new() -> Self {
        Self {
            block: BLOCK,
            peaks: Vec::new(),
            squares: Vec::new(),
            peak: 0,
            square: 0.0,
            fill: 0,
            samples: 0,
        }
    }

    fn push(&mut self, sample: i16) {
        self.peak = self.peak.max(sample.unsigned_abs());
        self.square += f64::from(sample).powi(2);
        self.fill += 1;
        self.samples += 1;
        if self.fill < self.block {
            return;
        }
        self.peaks.push(self.peak);
        self.squares.push(self.square);
        (self.peak, self.square, self.fill) = (0, 0.0, 0);
        if self.peaks.len() >= MAX_BLOCKS {
            self.peaks = self
                .peaks
                .chunks(2)
                .map(|pair| pair.iter().copied().max().unwrap_or(0))
                .collect();
            self.squares = self
                .squares
                .chunks(2)
                .map(|pair| pair.iter().sum())
                .collect();
            self.block *= 2;
        }
    }

    /// Little-endian 16-bit samples; an odd byte at the end is ignored.
    fn push_bytes(&mut self, bytes: &[u8]) {
        for pair in bytes.as_chunks::<2>().0 {
            self.push(i16::from_le_bytes(*pair));
        }
    }

    /// The bins, or `None` with no samples at all.
    fn finish(mut self) -> Option<Waveform> {
        if self.samples == 0 {
            return None;
        }
        if self.fill > 0 {
            self.peaks.push(self.peak);
            self.squares.push(self.square);
        }
        let total = self.samples;
        let block = self.block as u64;
        let bins = WAVEFORM_BINS as u64;
        let mut peaks = Vec::with_capacity(WAVEFORM_BINS);
        let mut rms = Vec::with_capacity(WAVEFORM_BINS);
        for bin in 0..bins {
            // A bin takes every block it overlaps, and at least the one its
            // start falls in, so a track shorter than a block a bin still
            // fills every bin.
            let start = (total * bin / bins).min(total - 1);
            let end = (total * (bin + 1) / bins).max(start + 1);
            let (first, last) = (start / block, (end - 1) / block);
            let (mut peak, mut square, mut count) = (0u16, 0.0f64, 0u64);
            for b in first..=last {
                let b = b as usize;
                peak = peak.max(self.peaks[b]);
                square += self.squares[b];
                count += block.min(total - b as u64 * block);
            }
            peaks.push(peak);
            rms.push((square / count as f64).sqrt());
        }
        let loudest = peaks.iter().copied().max().unwrap_or(0);
        let scale = |value: f64| {
            if loudest == 0 {
                0
            } else {
                (value * 255.0 / f64::from(loudest))
                    .round()
                    .clamp(0.0, 255.0) as u8
            }
        };
        let peaks: Vec<u8> = peaks.into_iter().map(|p| scale(f64::from(p))).collect();
        let rms = rms
            .into_iter()
            .zip(&peaks)
            .map(|(r, &peak)| scale(r).min(peak))
            .collect();
        Some(Waveform {
            peaks,
            rms,
            duration_ms: total * 1000 / u64::from(SAMPLE_RATE),
        })
    }
}

/// `path`'s first audio track's waveform, or `None` when ffmpeg finds none
/// to decode, fails part way, or outlasts [`READ_TIMEOUT`].
///
/// # Errors
/// ffmpeg not starting, which may pass.
pub async fn read_waveform(ffmpeg: &Path, path: &Path) -> Result<Option<Waveform>, ReadError> {
    let input = TranscodeInput::File(path.to_path_buf());
    let mut command = background_command(ffmpeg);
    command
        .args(["-hide_banner", "-nostdin", "-loglevel", "error"])
        // One thread for decoding and one for the resampler, so reads
        // never crowd out playback's transcodes.
        .args(["-threads", "1", "-filter_threads", "1"])
        .args(["-protocol_whitelist", input.protocol_whitelist(), "-i"])
        .arg(input.ffmpeg_arg())
        .args(["-map", "0:a:0", "-vn", "-sn", "-dn", "-ac", "1", "-ar"])
        .arg(SAMPLE_RATE.to_string())
        .args(["-f", "s16le", "pipe:1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(ReadError::Spawn)?;
    let Some(mut stdout) = child.stdout.take() else {
        return Ok(None);
    };
    let read = async {
        let mut envelope = Envelope::new();
        let mut buffer = vec![0u8; 64 * 1024];
        // A sample can straddle two reads.
        let mut carry: Option<u8> = None;
        loop {
            let n = stdout.read(&mut buffer).await?;
            if n == 0 {
                break;
            }
            let mut bytes = &buffer[..n];
            if let Some(low) = carry.take() {
                envelope.push(i16::from_le_bytes([low, bytes[0]]));
                bytes = &bytes[1..];
            }
            if bytes.len() % 2 == 1 {
                carry = bytes.last().copied();
            }
            envelope.push_bytes(bytes);
        }
        let status = child.wait().await?;
        std::io::Result::Ok(status.success().then_some(envelope))
    };
    match tokio::time::timeout(READ_TIMEOUT, read).await {
        Ok(Ok(Some(envelope))) => Ok(envelope.finish()),
        Ok(Ok(None)) => Ok(None),
        Ok(Err(error)) => {
            tracing::debug!(%error, "music waveform: reading ffmpeg's output failed");
            Ok(None)
        }
        Err(_) => {
            tracing::info!(path = %path.display(), "music waveform: the read timed out");
            Ok(None)
        }
    }
}

/// What both ways in share: the store, ffmpeg, and the files being read.
struct Shared {
    storage: Arc<dyn Storage>,
    ffmpeg: PathBuf,
    asked: Semaphore,
    /// Files being read or waiting to be, so none is read twice at once.
    reading: Mutex<HashSet<MediaFileId>>,
}

/// A file being read, until it drops.
struct Claim {
    shared: Arc<Shared>,
    file: MediaFileId,
}

impl Drop for Claim {
    fn drop(&mut self) {
        self.shared
            .reading
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.file);
    }
}

impl Shared {
    /// Claim `file` for reading, unless it's being read; `None` too when
    /// `at_most` files are already claimed.
    fn claim(self: &Arc<Self>, file: MediaFileId, at_most: usize) -> Option<Claim> {
        let mut reading = self.reading.lock().unwrap_or_else(PoisonError::into_inner);
        if reading.len() >= at_most || !reading.insert(file) {
            return None;
        }
        Some(Claim {
            shared: self.clone(),
            file,
        })
    }

    /// Read `file`'s waveform and keep it, or that there was none to read.
    /// `Ok(true)` when a waveform was kept.
    async fn read_and_keep(&self, file: &MediaFile) -> Result<bool, ReadError> {
        let value = read_waveform(&self.ffmpeg, Path::new(&file.path)).await?;
        let read = value.is_some();
        let kept = MediaWaveform {
            file: file.id,
            size_bytes: file.size_bytes,
            mtime: file.mtime,
            value,
            measured_at: OffsetDateTime::now_utc(),
        };
        match self.storage.keep_media_waveform(&kept).await {
            Ok(kept) => Ok(read && kept),
            Err(error) => {
                tracing::warn!(file = %file.id, %error, "music waveform: keeping failed");
                Ok(false)
            }
        }
    }
}

/// Reads music tracks' waveforms on request and in a sweep; see the module
/// docs.
pub struct MusicWaveforms {
    shared: Arc<Shared>,
    pressure: PressureHandle,
    turns: Turns,
    task: BackgroundTaskHandle,
}

impl MusicWaveforms {
    /// Reads `storage`'s music tracks with `ffmpeg`.
    pub fn new(storage: Arc<dyn Storage>, ffmpeg: PathBuf) -> Self {
        Self {
            shared: Arc::new(Shared {
                storage,
                ffmpeg,
                asked: Semaphore::new(ASKED_AT_ONCE),
                reading: Mutex::default(),
            }),
            pressure: PressureHandle::unmonitored(),
            turns: Turns::new(),
            task: BackgroundTaskHandle::unlisted(BackgroundTaskKind::MusicWaveforms),
        }
    }

    /// Hold the sweep back while the host is under pressure.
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

    /// Sweeps now, after every scan, and hourly. Events arriving mid-sweep
    /// wait in the bus and start the next.
    pub fn spawn(self: Arc<Self>, events: &DomainEventBus) -> JoinHandle<()> {
        let bus = events.clone();
        tokio::spawn(async move {
            let mut rx = bus.subscribe();
            let mut tick = interval_at(Instant::now() + SWEEP_INTERVAL, SWEEP_INTERVAL);
            loop {
                self.sweep().await;
                tokio::select! {
                    event = rx.recv() => match event {
                        Ok(DomainEvent::ScanCompleted { .. }) | Err(RecvError::Lagged(_)) => {}
                        Ok(_) => continue,
                        Err(RecvError::Closed) => break,
                    },
                    _ = tick.tick() => {}
                }
            }
        })
    }

    /// Read every music track's file with no current waveform.
    pub async fn sweep(&self) {
        let mut gate = self.pressure.gate(&[Resource::Cpu, Resource::Disk]);
        let mut run = None;
        let mut after = None;
        'pages: loop {
            let unreadable_since = OffsetDateTime::now_utc() - UNREADABLE_RETRY;
            let page = match self
                .shared
                .storage
                .music_files_missing_waveform(unreadable_since, after, PAGE)
                .await
            {
                Ok(page) => page,
                Err(error) => {
                    tracing::warn!(%error, "music waveform: listing tracks failed");
                    break;
                }
            };
            let Some(last) = page.last() else {
                break;
            };
            after = Some(last.work);
            let guard = run.get_or_insert_with(|| {
                let guard = self.task.start();
                guard.step(BackgroundStep::ReadingWaveforms, None);
                guard
            });
            for candidate in page {
                // One asked for is being read already.
                let Some(claim) = self.shared.claim(candidate.file.id, usize::MAX) else {
                    continue;
                };
                let turn = guard.take_turn(&self.turns, &mut gate).await;
                let work = self
                    .shared
                    .storage
                    .get_work(candidate.work)
                    .await
                    .ok()
                    .flatten();
                guard.working_on(work.as_ref());
                let outcome = self.shared.read_and_keep(&candidate.file).await;
                guard.working_on(None);
                drop((turn, claim));
                match outcome {
                    Ok(read) => guard.finished(read),
                    Err(error) => {
                        tracing::warn!(%error, "music waveform: stopping the sweep");
                        guard.finished(false);
                        break 'pages;
                    }
                }
            }
        }
    }
}

impl WaveformRequests for MusicWaveforms {
    fn want(&self, file: &MediaFile) {
        let Some(claim) = self.shared.claim(file.id, MAX_WAITING) else {
            return;
        };
        let shared = self.shared.clone();
        let file = file.clone();
        tokio::spawn(async move {
            let Ok(_permit) = shared.asked.acquire().await else {
                return;
            };
            if let Err(error) = shared.read_and_keep(&file).await {
                tracing::warn!(file = %file.id, %error, "music waveform: read on request failed");
            }
            drop(claim);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn envelope(samples: impl IntoIterator<Item = i16>) -> Envelope {
        let mut envelope = Envelope::new();
        for sample in samples {
            envelope.push(sample);
        }
        envelope
    }

    #[test]
    fn bins_follow_the_sound_scaled_to_its_loudest() {
        // Two seconds loud at half scale, two silent: the first half of the
        // bins peak at 255, the second are silent.
        let rate = SAMPLE_RATE as usize;
        let tone = (0..2 * rate).map(|n| if n % 2 == 0 { 16_384 } else { -16_384 });
        let waveform = envelope(tone.chain(std::iter::repeat_n(0, 2 * rate)))
            .finish()
            .unwrap();
        assert_eq!(waveform.duration_ms, 4_000);
        assert_eq!(waveform.peaks.len(), WAVEFORM_BINS);
        assert_eq!(waveform.rms.len(), WAVEFORM_BINS);
        let half = WAVEFORM_BINS / 2;
        assert!(waveform.peaks[..half].iter().all(|&p| p == 255));
        assert!(
            waveform.rms[..half].iter().all(|&r| r == 255),
            "a square wave's RMS is its peak"
        );
        assert!(waveform.peaks[half..].iter().all(|&p| p == 0));
    }

    #[test]
    fn rms_sits_under_the_peak() {
        // A sine's RMS is its peak over √2.
        let samples = (0..SAMPLE_RATE * 3)
            .map(|n| (f64::from(n) * 0.3).sin() * 20_000.0)
            .map(|s| s as i16);
        let waveform = envelope(samples).finish().unwrap();
        for (&peak, &rms) in waveform.peaks.iter().zip(&waveform.rms) {
            assert!(peak >= 250, "{peak}");
            assert!((175..=185).contains(&rms), "{rms}");
        }
    }

    #[test]
    fn a_long_read_merges_blocks_and_a_short_one_fills_every_bin() {
        // Past MAX_BLOCKS blocks, merging keeps the loudest moment in place.
        let blocks = MAX_BLOCKS * 3;
        let total = blocks * BLOCK;
        let loud_at = total * 3 / 4;
        let mut long = Envelope::new();
        for n in 0..total {
            long.push(if n == loud_at { i16::MIN } else { 100 });
        }
        assert!(long.peaks.len() < MAX_BLOCKS && long.block > BLOCK);
        let waveform = long.finish().unwrap();
        let loudest = waveform.peaks.iter().position(|&p| p == 255).unwrap();
        assert_eq!(loudest, WAVEFORM_BINS * 3 / 4);
        assert_eq!(waveform.peaks.iter().filter(|&&p| p == 255).count(), 1);

        // Fewer samples than bins: every bin still has one.
        let short = envelope([1000, -2000, 500]).finish().unwrap();
        assert!(short.peaks.iter().all(|&p| p > 0));
        assert_eq!(short.peaks.iter().max(), Some(&255));

        assert_eq!(envelope([]).finish(), None);
        assert!(
            envelope([0; 4000])
                .finish()
                .unwrap()
                .peaks
                .iter()
                .all(|&p| p == 0)
        );
    }

    #[test]
    fn bytes_split_anywhere_read_alike() {
        let samples: Vec<i16> = (0..1000).map(|n| (n * 37 % 2000 - 1000) as i16).collect();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let whole = envelope(samples.iter().copied()).finish();
        let mut split = Envelope::new();
        split.push_bytes(&bytes);
        assert_eq!(split.finish(), whole);
    }
}
