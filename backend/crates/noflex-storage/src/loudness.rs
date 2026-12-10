// SPDX-License-Identifier: AGPL-3.0-only
//
// Music loudness: what the server's loudness sweep keeps of each track's
// `noflex/loudness` result, an album's loudness merged from its tracks', and
// the ReplayGain 2.0 gains and crossfade edges clients play by.

use async_graphql::SimpleObject;
use noflex_core::{LibraryId, MediaFileId, WorkId, WorkKind};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::{domain::MediaFile, plugin_analysis::Loudness};

/// Bins in [`Loudness::histogram`]: 0.1 LU each from -70 to +5 LUFS.
pub const HISTOGRAM_BINS: usize = 750;
/// The time between envelope values.
pub const ENVELOPE_STEP_MS: u32 = 100;
/// Most values in [`Loudness::intro`] or [`Loudness::outro`]: 30 s.
pub const ENVELOPE_VALUES: usize = 300;
/// ReplayGain 2.0's reference loudness, which gains bring a track to.
pub const REFERENCE_LUFS: f32 = -18.0;
/// The level silence measures, in LUFS, dBTP or dBFS.
pub const SILENCE: f32 = -120.0;

/// BS.1770's absolute gate, and the histogram's floor.
const FLOOR: f64 = -70.0;

impl Loudness {
    /// Whether a provider's result is one a measurement of at most
    /// `interval_ms` of audio could give, so nothing stored is out of range.
    pub fn is_plausible(&self, interval_ms: u64) -> bool {
        let level = |value: f32| value.is_finite() && (SILENCE..=30.0).contains(&value);
        let counted: u64 = self.histogram.iter().map(|&n| u64::from(n)).sum();
        let envelope = |values: &[i16]| {
            values.len() <= ENVELOPE_VALUES
                && values
                    .iter()
                    .all(|&value| value >= (SILENCE * 100.0) as i16)
        };
        (self.integrated_lufs == SILENCE
            || (self.integrated_lufs.is_finite() && (-70.0..=30.0).contains(&self.integrated_lufs)))
            && level(self.true_peak_dbtp)
            && level(self.sample_peak_dbfs)
            && self.sample_peak_dbfs <= self.true_peak_dbtp
            && self.range_lu.is_finite()
            && (0.0..=100.0).contains(&self.range_lu)
            && self.duration_ms <= interval_ms
            && u64::from(self.blocks) <= self.duration_ms / u64::from(ENVELOPE_STEP_MS)
            && self.histogram.len() == HISTOGRAM_BINS
            && counted <= u64::from(self.blocks)
            && u64::from(self.lead_silence_ms) <= self.duration_ms
            && u64::from(self.trail_silence_ms) <= self.duration_ms
            && envelope(&self.intro)
            && envelope(&self.outro)
    }

    /// The gain that brings the track to [`REFERENCE_LUFS`], dB; none for
    /// silence, which no gain makes audible.
    pub fn track_gain_db(&self) -> f32 {
        if self.integrated_lufs == SILENCE {
            0.0
        } else {
            REFERENCE_LUFS - self.integrated_lufs
        }
    }
}

/// Integrated loudness of `tracks` played as one programme, LUFS: their
/// gating blocks gated together, as BS.1770 gates an album. `None` when no
/// block of any passes the absolute gate. Within 0.05 LU of an exact gate,
/// as each block counts at its bin's middle.
pub fn album_integrated_lufs<'a>(tracks: impl IntoIterator<Item = &'a Loudness>) -> Option<f32> {
    let mut histogram = [0u64; HISTOGRAM_BINS];
    for track in tracks {
        for (sum, &n) in histogram.iter_mut().zip(&track.histogram) {
            *sum += u64::from(n);
        }
    }
    let bin_power = |bin: usize| 10f64.powf((FLOOR + (bin as f64 + 0.5) / 10.0 + 0.691) / 10.0);
    let mean_from = |from: usize| {
        let (power, count) = histogram
            .iter()
            .enumerate()
            .skip(from)
            .fold((0.0, 0u64), |(power, count), (bin, &n)| {
                (power + n as f64 * bin_power(bin), count + n)
            });
        (count > 0).then(|| -0.691 + 10.0 * (power / count as f64).log10())
    };
    let gate = mean_from(0)? - 10.0;
    let from = if gate <= FLOOR {
        0
    } else {
        (((gate - FLOOR) * 10.0).ceil() as usize).min(HISTOGRAM_BINS)
    };
    mean_from(from).map(|lufs| lufs as f32)
}

/// What the loudness sweep keeps of one media file's measurement, for the
/// bytes it measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaLoudness {
    pub file: MediaFileId,
    /// The file's size and modification time when measured; a file that
    /// differs from them now is measured again.
    pub size_bytes: u64,
    pub mtime: OffsetDateTime,
    /// The plugin that measured it, and its claim's model.
    pub provider: String,
    pub model: String,
    /// `None` when the provider couldn't measure it (no audio track, say),
    /// so it isn't asked again until the file or model changes.
    pub value: Option<Loudness>,
    pub measured_at: OffsetDateTime,
}

/// A music track's file the loudness sweep has yet to measure.
#[derive(Debug, Clone)]
pub struct LoudnessCandidate {
    pub library: LibraryId,
    pub work: WorkId,
    pub file: MediaFile,
}

/// What's measured of an album's tracks: one current measurement per track.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AlbumLoudness {
    /// Tracks with no current measurement yet, or no file.
    pub pending: u32,
    /// Each measured track's, from one of its files.
    pub measured: Vec<Loudness>,
}

/// A music track's loudness for leveling (ReplayGain 2.0 gains at -18 LUFS)
/// and for crossfades that follow how one track ends and the next begins.
#[derive(Debug, Clone, PartialEq, SimpleObject)]
pub struct MusicLoudness {
    /// Gated integrated loudness, LUFS (EBU R128); -120 for silence.
    pub integrated_lufs: f32,
    /// Highest level of the signal oversampled four times, dBTP.
    pub true_peak_db: f32,
    /// The same as a linear amplitude, 1.0 at full scale: ReplayGain's peak.
    pub true_peak: f32,
    /// Loudness range, LU (EBU Tech 3342).
    pub range_lu: f32,
    /// The gain that brings the track to -18 LUFS, dB; 0 for silence.
    pub track_gain_db: f32,
    /// The gain that brings the whole album to -18 LUFS, dB. Null until
    /// every track on the album is measured, and for a track on no album.
    pub album_gain_db: Option<f32>,
    /// The album's highest true peak, dBTP, when `albumGainDb` is known.
    pub album_true_peak_db: Option<f32>,
    /// Audio measured, which can end before the container's duration.
    pub duration_ms: u64,
    /// Time before the first 100 ms louder than silence: 30 LU under the
    /// integrated loudness, and never louder than -70 LUFS.
    pub lead_silence_ms: u32,
    /// Time after the last 100 ms louder than silence.
    pub trail_silence_ms: u32,
    /// Momentary loudness (a 400 ms window), LUFS, every `envelopeStepMs`
    /// over the first 30 s: value i for the window ending (i + 1) steps in,
    /// which before 400 ms holds only the audio so far.
    pub intro: Vec<f32>,
    /// The same over the last 30 s: the last value is for the window ending
    /// at the last whole step of `durationMs`.
    pub outro: Vec<f32>,
    /// Milliseconds between envelope values.
    pub envelope_step_ms: u32,
}

impl MusicLoudness {
    /// `track`'s loudness, with album gain from `album` once every track on
    /// it is measured.
    pub fn new(track: &Loudness, album: Option<&AlbumLoudness>) -> Self {
        let (album_gain_db, album_true_peak_db) = album
            .filter(|album| album.pending == 0)
            .and_then(|album| {
                let peak = album
                    .measured
                    .iter()
                    .map(|track| track.true_peak_dbtp)
                    .fold(SILENCE, f32::max);
                Some((
                    REFERENCE_LUFS - album_integrated_lufs(&album.measured)?,
                    peak,
                ))
            })
            .unzip();
        let lufs = |values: &[i16]| values.iter().map(|&v| f32::from(v) / 100.0).collect();
        Self {
            integrated_lufs: track.integrated_lufs,
            true_peak_db: track.true_peak_dbtp,
            true_peak: 10f32.powf(track.true_peak_dbtp / 20.0),
            range_lu: track.range_lu,
            track_gain_db: track.track_gain_db(),
            album_gain_db,
            album_true_peak_db,
            duration_ms: track.duration_ms,
            lead_silence_ms: track.lead_silence_ms,
            trail_silence_ms: track.trail_silence_ms,
            intro: lufs(&track.intro),
            outro: lufs(&track.outro),
            envelope_step_ms: ENVELOPE_STEP_MS,
        }
    }

    /// `MediaFile.loudness`: `file`'s current measurement, when it's a music
    /// track's the caller can see.
    pub(crate) async fn for_file(
        ctx: &async_graphql::Context<'_>,
        file: &MediaFile,
    ) -> async_graphql::Result<Option<Self>> {
        let user = crate::access::request_user(ctx)?;
        let storage = crate::domain::complex_storage(ctx)?;
        let internal = |e: crate::StorageError| {
            tracing::error!(media = %file.id, error = %e, "loudness lookup failed");
            async_graphql::Error::new("storage error")
        };
        let Some(MediaLoudness {
            value: Some(track), ..
        }) = storage.media_loudness(file.id).await.map_err(internal)?
        else {
            return Ok(None);
        };
        let Some(edition) = storage
            .get_edition(file.edition_id)
            .await
            .map_err(internal)?
        else {
            return Ok(None);
        };
        let Some(work) = storage.get_work(edition.work_id).await.map_err(internal)? else {
            return Ok(None);
        };
        if work.kind != WorkKind::Track
            || !crate::access::user_can_access_work(storage.as_ref(), user, work.id)
                .await
                .map_err(internal)?
        {
            return Ok(None);
        }
        let album = storage.album_loudness(file.id).await.map_err(internal)?;
        Ok(Some(Self::new(&track, album.as_ref())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A track whose every gating block measured `lufs`.
    fn steady(lufs: f64, blocks: u32) -> Loudness {
        let mut histogram = vec![0; HISTOGRAM_BINS];
        histogram[((lufs - FLOOR) * 10.0) as usize] = blocks;
        Loudness {
            integrated_lufs: lufs as f32,
            true_peak_dbtp: -1.0,
            sample_peak_dbfs: -1.5,
            range_lu: 0.0,
            duration_ms: u64::from(blocks + 3) * 100,
            blocks,
            histogram,
            lead_silence_ms: 0,
            trail_silence_ms: 0,
            intro: vec![-2_000; 30],
            outro: vec![-2_000; 30],
        }
    }

    #[test]
    fn an_album_gates_its_tracks_as_one_programme() {
        let loud = steady(-10.0, 1000);
        let quiet = steady(-30.0, 1000);
        // Alone, the quiet track is its own loudness; on the album it falls
        // under the relative gate and leaves the loud one's.
        let one = album_integrated_lufs([&quiet]).unwrap();
        assert!((one + 30.0).abs() < 0.06, "{one}");
        let both = album_integrated_lufs([&loud, &quiet]).unwrap();
        assert!((both + 10.0).abs() < 0.06, "{both}");
        // Two tracks 6 LU apart both pass the gate: the album is their mean
        // power.
        let near = steady(-16.0, 1000);
        let mixed = album_integrated_lufs([&loud, &near]).unwrap();
        let power = |lufs: f64| 10f64.powf((lufs + 0.691) / 10.0);
        let expected = -0.691 + 10.0 * ((power(-10.0) + power(-16.0)) / 2.0).log10();
        assert!(
            (f64::from(mixed) - expected).abs() < 0.06,
            "{mixed} vs {expected}"
        );
        assert_eq!(album_integrated_lufs([&steady(-90.0, 0)]), None);
    }

    #[test]
    fn gains_level_to_minus_18_and_wait_for_the_whole_album() {
        let track = steady(-8.0, 100);
        let pending = AlbumLoudness {
            pending: 1,
            measured: vec![track.clone()],
        };
        let shown = MusicLoudness::new(&track, Some(&pending));
        assert!((shown.track_gain_db + 10.0).abs() < 1e-4);
        assert_eq!(shown.album_gain_db, None);
        assert!((shown.true_peak - 10f32.powf(-0.05)).abs() < 1e-6);
        assert_eq!(shown.intro.first(), Some(&-20.0));
        let done = AlbumLoudness {
            pending: 0,
            measured: vec![track.clone(), steady(-8.0, 300)],
        };
        let shown = MusicLoudness::new(&track, Some(&done));
        assert!((shown.album_gain_db.unwrap() + 10.0).abs() < 0.06);
        assert_eq!(shown.album_true_peak_db, Some(-1.0));
        let mut silent = steady(-90.0, 0);
        silent.integrated_lufs = SILENCE;
        assert_eq!(silent.track_gain_db(), 0.0);
    }

    #[test]
    fn implausible_results_are_refused() {
        let track = steady(-14.0, 100);
        assert!(track.is_plausible(track.duration_ms));
        assert!(!track.is_plausible(track.duration_ms - 1));
        let mut short = track.clone();
        short.histogram.pop();
        assert!(!short.is_plausible(u64::MAX));
        let mut overcounted = track.clone();
        overcounted.histogram[0] = 1;
        assert!(!overcounted.is_plausible(u64::MAX));
        let mut nan = track.clone();
        nan.range_lu = f32::NAN;
        assert!(!nan.is_plausible(u64::MAX));
        let mut long = track;
        long.outro = vec![0; ENVELOPE_VALUES + 1];
        assert!(!long.is_plausible(u64::MAX));
    }
}
