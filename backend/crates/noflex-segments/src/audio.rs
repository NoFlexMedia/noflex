// SPDX-License-Identifier: AGPL-3.0-only
//
// Audio fingerprints, and the runs two of them share. Three are here while
// they're measured against each other on real episodes; see README.md.

use audiofp::{
    Fingerprinter, SampleRate,
    classical::{Panako, Wang},
};
use rusty_chromaprint::{Configuration, Fingerprinter as Chromaprinter};

use crate::{
    align::{AlignConfig, SharedRun, shared_runs},
    landmarks::{Landmark, LandmarkConfig, shared_landmark_runs},
};

/// A fingerprint algorithm, with the PCM it wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hash {
    /// Chromaprint's chroma classifiers (`rusty-chromaprint`, algorithm 2):
    /// one dense 32-bit frame about every 124 ms.
    Chromaprint,
    /// Spectral peak triplets (`audiofp`, `panako-v2`), 16 ms frames.
    Panako,
    /// Spectral peak pairs (`audiofp`, `wang-v1`), 16 ms frames.
    Wang,
}

/// A fingerprint of some audio.
#[derive(Debug, Clone)]
pub enum Print {
    Dense(Vec<u32>),
    Landmarks(Vec<Landmark>),
}

impl Hash {
    pub const ALL: [Hash; 3] = [Hash::Chromaprint, Hash::Panako, Hash::Wang];

    /// Mono sample rate [`Hash::fingerprint`] takes.
    pub fn sample_rate(self) -> u32 {
        match self {
            Self::Chromaprint => 11_025,
            Self::Panako | Self::Wang => 8_000,
        }
    }

    pub fn frames_per_sec(self) -> f64 {
        match self {
            // Chromaprint hops a third of its 4096-sample frame, rounded down.
            Self::Chromaprint => 11_025.0 / 1_365.0,
            Self::Panako | Self::Wang => 8_000.0 / 128.0,
        }
    }

    /// Fingerprints mono PCM at [`Hash::sample_rate`]. Too little audio
    /// for one frame is an empty fingerprint.
    pub fn fingerprint(self, pcm: &[i16]) -> Print {
        let float = || -> Vec<f32> { pcm.iter().map(|&s| f32::from(s) / 32_768.0).collect() };
        match self {
            Self::Chromaprint => {
                let mut printer = Chromaprinter::new(&Configuration::preset_test2());
                if printer.start(self.sample_rate(), 1).is_err() {
                    return Print::Dense(Vec::new());
                }
                printer.consume(pcm);
                printer.finish();
                Print::Dense(printer.fingerprint().to_vec())
            }
            Self::Panako => {
                let mut p = Panako::new(audiofp::classical::PanakoConfig {
                    max_input_samples: None,
                    max_hashes: None,
                    ..Default::default()
                });
                let hashes = p
                    .extract(&float(), SampleRate::HZ_8000)
                    .map(|fp| fp.hashes)
                    .unwrap_or_default();
                Print::Landmarks(sorted(hashes.iter().map(|h| (h.hash, h.t_anchor))))
            }
            Self::Wang => {
                let mut w = Wang::new(audiofp::classical::WangConfig {
                    max_input_samples: None,
                    max_hashes: None,
                    ..Default::default()
                });
                let hashes = w
                    .extract(&float(), SampleRate::HZ_8000)
                    .map(|fp| fp.hashes)
                    .unwrap_or_default();
                Print::Landmarks(sorted(hashes.iter().map(|h| (h.hash, h.t_anchor))))
            }
        }
    }

    /// Runs of audio `a` and `b` share, each a chain of what aligns.
    pub fn shared(self, a: &Print, b: &Print) -> Vec<SharedRun> {
        let fps = self.frames_per_sec();
        let secs = |s: f64| (s * fps).round() as usize;
        let runs = match (a, b) {
            (Print::Dense(a), Print::Dense(b)) => shared_runs(
                a,
                b,
                &AlignConfig {
                    max_errors: 10,
                    bridge_frames: secs(1.5),
                    min_frames: secs(4.0),
                    max_diagonals: 24,
                    diagonal_spread: 1,
                },
            ),
            (Print::Landmarks(a), Print::Landmarks(b)) => shared_landmark_runs(
                a,
                b,
                &LandmarkConfig {
                    frames_per_sec: fps,
                    diagonal_tolerance: 2,
                    bridge_secs: 4,
                    min_secs: 4.0,
                    max_diagonals: 24,
                },
            ),
            _ => Vec::new(),
        };
        crate::align::chain(runs, secs(15.0), secs(3.0))
    }
}

fn sorted(hashes: impl Iterator<Item = (u32, u32)>) -> Vec<Landmark> {
    let mut landmarks: Vec<Landmark> = hashes
        .map(|(hash, frame)| Landmark { hash, frame })
        .collect();
    landmarks.sort_by_key(|l| l.frame);
    landmarks
}
