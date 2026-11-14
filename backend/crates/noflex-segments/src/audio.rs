// SPDX-License-Identifier: AGPL-3.0-only
//
// Chromaprint fingerprints of a window of an episode's audio, and the runs two
// of them share. README.md has why Chromaprint and not a landmark hash.

use rusty_chromaprint::{Configuration, Fingerprinter};

use crate::align::{AlignConfig, SharedRun, chain, shared_runs};

/// Chromaprint's algorithm 2 over a window of mono audio: one 32-bit frame
/// every 1365 samples at [`AudioPrint::SAMPLE_RATE`], about every 124 ms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioPrint(Vec<u32>);

/// Mismatching audio a run bridges: a line read differently, a sound effect
/// laid over the theme.
const BRIDGE_SECS: f64 = 1.5;
/// Pieces shorter than this aren't reported, though a chain of them may be.
const MIN_RUN_SECS: f64 = 4.0;
/// Chained pieces may sit this far apart, and this far off one another's
/// alignment, as when an intro's narration is re-timed or it cuts to the
/// episode's own footage.
const CHAIN_GAP_SECS: f64 = 15.0;
const CHAIN_SKEW_SECS: f64 = 3.0;

impl AudioPrint {
    /// Mono sample rate [`AudioPrint::from_pcm`] takes.
    pub const SAMPLE_RATE: u32 = 11_025;
    const HOP: u32 = 1_365;

    /// Fingerprints mono signed 16-bit PCM at [`AudioPrint::SAMPLE_RATE`].
    /// Less than one frame of audio is an empty print.
    pub fn from_pcm(pcm: &[i16]) -> Self {
        let mut printer = Fingerprinter::new(&Configuration::preset_test2());
        if printer.start(Self::SAMPLE_RATE, 1).is_err() {
            return Self::default();
        }
        printer.consume(pcm);
        printer.finish();
        Self(printer.fingerprint().to_vec())
    }

    /// Reads what [`AudioPrint::to_bytes`] wrote. `None` unless the length
    /// is a whole number of frames.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let (frames, rest) = bytes.as_chunks::<4>();
        rest.is_empty()
            .then(|| Self(frames.iter().map(|&b| u32::from_le_bytes(b)).collect()))
    }

    /// Little-endian frames, four bytes each.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.iter().flat_map(|f| f.to_le_bytes()).collect()
    }

    #[cfg(test)]
    pub(crate) fn from_frames(frames: Vec<u32>) -> Self {
        Self(frames)
    }

    pub fn frames(&self) -> &[u32] {
        &self.0
    }

    /// Where `frame` starts, in milliseconds into the window.
    pub fn frame_ms(frame: usize) -> i64 {
        (frame as u64 * u64::from(Self::HOP) * 1_000 / u64::from(Self::SAMPLE_RATE)) as i64
    }

    /// Frames in `secs` seconds, rounded.
    pub fn frames_in(secs: f64) -> usize {
        (secs * f64::from(Self::SAMPLE_RATE) / f64::from(Self::HOP)).round() as usize
    }

    /// The runs of audio this window shares with `other`, in this window's
    /// frames, each a chain of what aligns.
    pub fn shared(&self, other: &AudioPrint) -> Vec<SharedRun> {
        let runs = shared_runs(
            &self.0,
            &other.0,
            &AlignConfig {
                max_errors: 10,
                bridge_frames: Self::frames_in(BRIDGE_SECS),
                min_frames: Self::frames_in(MIN_RUN_SECS),
                max_diagonals: 24,
                diagonal_spread: 1,
            },
        );
        chain(
            runs,
            Self::frames_in(CHAIN_GAP_SECS),
            Self::frames_in(CHAIN_SKEW_SECS),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_round_trip_and_reject_a_torn_frame() {
        let print = AudioPrint(vec![0, 1, u32::MAX, 0xDEAD_BEEF]);
        assert_eq!(AudioPrint::from_bytes(&print.to_bytes()), Some(print));
        assert_eq!(AudioPrint::from_bytes(&[1, 2, 3]), None);
    }
}
