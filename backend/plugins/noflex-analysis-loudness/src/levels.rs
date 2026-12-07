// SPDX-License-Identifier: AGPL-3.0-only

const FULL_SCALE: u16 = 32768;
const SILENCE: f32 = -120.0;

#[derive(Default)]
pub(crate) struct Levels {
    count: u64,
    squares: u128,
    peak: u16,
}

impl Levels {
    /// Resume the accumulator from a previous checkpoint, or start empty.
    pub(crate) fn resume(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() {
            return Some(Self::default());
        }
        let (count, bytes) = bytes.split_first_chunk::<8>()?;
        let (squares, bytes) = bytes.split_first_chunk::<16>()?;
        let count = u64::from_le_bytes(*count);
        let squares = u128::from_le_bytes(*squares);
        let peak = u16::from_le_bytes(bytes.try_into().ok()?);
        let largest_square = u128::from(peak).pow(2);
        if peak > FULL_SCALE
            || squares > u128::from(count) * largest_square
            || largest_square > squares
        {
            return None;
        }
        Some(Self {
            count,
            squares,
            peak,
        })
    }

    /// Accumulate the actual sample count, including quantized silence.
    pub(crate) fn add(&mut self, samples: &[i16]) -> Option<()> {
        self.count = self.count.checked_add(u64::try_from(samples.len()).ok()?)?;
        for &sample in samples {
            let magnitude = sample.unsigned_abs();
            self.peak = self.peak.max(magnitude);
            self.squares += u128::from(magnitude).pow(2);
        }
        Some(())
    }

    /// Encode integer totals so resuming does not round the running sum.
    pub(crate) fn checkpoint(&self) -> Vec<u8> {
        let mut state = Vec::with_capacity(26);
        state.extend_from_slice(&self.count.to_le_bytes());
        state.extend_from_slice(&self.squares.to_le_bytes());
        state.extend_from_slice(&self.peak.to_le_bytes());
        state
    }

    /// RMS and peak relative to full scale; no result if the source had no samples.
    pub(crate) fn finish(&self) -> Option<(f32, f32)> {
        if self.count == 0 {
            return None;
        }
        let rms = (self.squares as f64 / self.count as f64).sqrt();
        Some((dbfs(rms), dbfs(f64::from(self.peak))))
    }
}

fn dbfs(amplitude: f64) -> f32 {
    (20.0 * (amplitude / f64::from(FULL_SCALE)).log10()).max(f64::from(SILENCE)) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_using_sample_weighted_rms_and_full_scale_peak() {
        let mut first = Levels::default();
        first.add(&[i16::MIN]).unwrap();
        let mut second = Levels::resume(&first.checkpoint()).unwrap();
        second.add(&[0, 0, 0]).unwrap();
        let (rms, peak) = second.finish().unwrap();
        assert!((rms + 6.0206).abs() < 0.0001);
        assert_eq!(peak, 0.0);
    }

    #[test]
    fn silence_is_not_an_absent_audio_stream() {
        let mut levels = Levels::resume(&[]).unwrap();
        assert!(levels.finish().is_none());
        levels.add(&[0, 0]).unwrap();
        assert_eq!(levels.finish(), Some((SILENCE, SILENCE)));
    }

    #[test]
    fn rejects_inconsistent_checkpoint_totals() {
        let mut levels = Levels::default();
        levels.add(&[3]).unwrap();
        let mut state = levels.checkpoint();
        state[24] = 4;
        assert!(Levels::resume(&state).is_none());
        assert!(Levels::resume(&state[..25]).is_none());
    }
}
