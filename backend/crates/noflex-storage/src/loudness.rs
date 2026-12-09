// SPDX-License-Identifier: AGPL-3.0-only
//
// Music loudness: what a `noflex/loudness` result may hold.

use crate::plugin_analysis::Loudness;

/// Bins in [`Loudness::histogram`]: 0.1 LU each from -70 to +5 LUFS.
pub const HISTOGRAM_BINS: usize = 750;
/// The time between envelope values.
pub const ENVELOPE_STEP_MS: u32 = 100;
/// Most values in [`Loudness::intro`] or [`Loudness::outro`]: 30 s.
pub const ENVELOPE_VALUES: usize = 300;
/// The level silence measures, in LUFS, dBTP or dBFS.
pub const SILENCE: f32 = -120.0;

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
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A track whose every gating block measured `lufs`.
    fn steady(lufs: f64, blocks: u32) -> Loudness {
        let mut histogram = vec![0; HISTOGRAM_BINS];
        histogram[((lufs + 70.0) * 10.0) as usize] = blocks;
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
