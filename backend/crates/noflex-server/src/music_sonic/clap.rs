// SPDX-License-Identifier: AGPL-3.0-only

//! What CLAP's audio tower reads, and what it answers: the log-mel features
//! `transformers`' `ClapFeatureExtractor` computes for an unfused model
//! (48 kHz, 10 s, a 1024-point Hann STFT every 480 samples, 64 Slaney mel
//! bands from 50 Hz to 14 kHz, in dB), and a track's vector pooled from its
//! windows'.
//!
//! A clip shorter than 10 s is repeated whole as often as it fits and padded
//! with silence (`repeatpad`); the extractor's `rand_trunc` of a longer one
//! is a random 10 s, which the caller makes deterministic by cutting each
//! window itself.

use std::{path::Path, sync::LazyLock};

use noflex_core::tensor::{Tensor, TensorData};
use noflex_vision::{Runner, VisionError};

/// The rate the model hears at.
pub const SAMPLE_RATE: u32 = 48_000;
/// Samples in one window: 10 s.
pub const WINDOW_SAMPLES: usize = 480_000;
/// Frames in one window's features: one every 480 samples, centred, so
/// one more than the hops.
pub const FRAMES: usize = WINDOW_SAMPLES / HOP + 1;
/// Mel bands in a frame.
pub const MELS: usize = 64;
/// Windows run through the model at once, which bounds its activations.
pub const BATCH: usize = 4;

const FFT: usize = 1024;
const HOP: usize = 480;
const BINS: usize = FFT / 2 + 1;
const MEL_LOW_HZ: f64 = 50.0;
const MEL_HIGH_HZ: f64 = 14_000.0;
/// The power every band is floored at, so silence reads -100 dB.
const FLOOR: f64 = 1e-10;

/// Slaney's mel scale: linear to 1 kHz, logarithmic above.
fn hz_to_mel(hz: f64) -> f64 {
    const LOG_STEP: f64 = 27.0;
    if hz >= 1000.0 {
        15.0 + (hz / 1000.0).ln() * LOG_STEP / 6.4f64.ln()
    } else {
        3.0 * hz / 200.0
    }
}

fn mel_to_hz(mel: f64) -> f64 {
    const LOG_STEP: f64 = 27.0;
    if mel >= 15.0 {
        1000.0 * (6.4f64.ln() / LOG_STEP * (mel - 15.0)).exp()
    } else {
        200.0 * mel / 3.0
    }
}

/// `[bin][mel]` triangular filters, each scaled to unit area (Slaney's
/// norm), as `transformers`' `mel_filter_bank` builds them.
static FILTERS: LazyLock<Vec<[f64; MELS]>> = LazyLock::new(|| {
    let (low, high) = (hz_to_mel(MEL_LOW_HZ), hz_to_mel(MEL_HIGH_HZ));
    let edges: Vec<f64> = (0..MELS + 2)
        .map(|i| mel_to_hz(low + (high - low) * i as f64 / (MELS + 1) as f64))
        .collect();
    (0..BINS)
        .map(|bin| {
            let hz = bin as f64 * f64::from(SAMPLE_RATE / 2) / (BINS - 1) as f64;
            let mut row = [0.0; MELS];
            for (mel, weight) in row.iter_mut().enumerate() {
                let down = (hz - edges[mel]) / (edges[mel + 1] - edges[mel]);
                let up = (edges[mel + 2] - hz) / (edges[mel + 2] - edges[mel + 1]);
                let area = 2.0 / (edges[mel + 2] - edges[mel]);
                *weight = down.min(up).max(0.0) * area;
            }
            row
        })
        .collect()
});

/// The periodic Hann window, as `np.hanning(FFT + 1)[:-1]`.
static WINDOW: LazyLock<Vec<f64>> = LazyLock::new(|| {
    (0..FFT)
        .map(|n| 0.5 - 0.5 * (std::f64::consts::TAU * n as f64 / FFT as f64).cos())
        .collect()
});

/// What every transform of [`FFT`] points shares.
struct Plan {
    /// `cos` and `sin` of each twiddle `e^{-2πik/FFT}`.
    twiddles: Vec<(f64, f64)>,
    /// Where each input lands: its index's bits reversed.
    reversed: Vec<usize>,
}

static PLAN: LazyLock<Plan> = LazyLock::new(|| {
    let bits = FFT.trailing_zeros();
    Plan {
        twiddles: (0..FFT / 2)
            .map(|k| {
                let angle = -std::f64::consts::TAU * k as f64 / FFT as f64;
                (angle.cos(), angle.sin())
            })
            .collect(),
        reversed: (0..FFT)
            .map(|i| i.reverse_bits() >> (usize::BITS - bits))
            .collect(),
    }
});

/// The power of each of the [`BINS`] frequencies of `frame`, in place of
/// `re` and `im` (radix-2, decimation in time).
fn power_spectrum(frame: &[f64], re: &mut [f64; FFT], im: &mut [f64; FFT], power: &mut [f64]) {
    let Plan { twiddles, reversed } = &*PLAN;
    for (i, &from) in reversed.iter().enumerate() {
        re[i] = frame[from];
        im[i] = 0.0;
    }
    let mut size = 2;
    while size <= FFT {
        let half = size / 2;
        let stride = FFT / size;
        for start in (0..FFT).step_by(size) {
            for k in 0..half {
                let (cos, sin) = twiddles[k * stride];
                let (a, b) = (start + k, start + k + half);
                let tr = re[b] * cos - im[b] * sin;
                let ti = re[b] * sin + im[b] * cos;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        size *= 2;
    }
    for (bin, p) in power.iter_mut().enumerate() {
        *p = re[bin] * re[bin] + im[bin] * im[bin];
    }
}

/// `clip` as the model hears a window of it: cut to 10 s, or repeated whole
/// and padded with silence to 10 s.
fn fill(clip: &[f32]) -> Vec<f64> {
    let mut window: Vec<f64> = Vec::with_capacity(WINDOW_SAMPLES);
    if clip.is_empty() {
        window.resize(WINDOW_SAMPLES, 0.0);
        return window;
    }
    let repeats = if clip.len() < WINDOW_SAMPLES {
        WINDOW_SAMPLES / clip.len()
    } else {
        1
    };
    for _ in 0..repeats {
        window.extend(clip.iter().take(WINDOW_SAMPLES).map(|&s| f64::from(s)));
    }
    window.resize(WINDOW_SAMPLES, 0.0);
    window
}

/// The `[FRAMES][MELS]` log-mel features of one window of `clip`, mono at
/// [`SAMPLE_RATE`], row by row.
pub fn log_mel(clip: &[f32]) -> Vec<f32> {
    let window = fill(clip);
    // Centred frames: reflected half a frame at each end, edges excluded.
    let pad = FFT / 2;
    let mut padded = Vec::with_capacity(WINDOW_SAMPLES + FFT);
    padded.extend((1..=pad).rev().map(|i| window[i]));
    padded.extend_from_slice(&window);
    padded.extend((1..=pad).map(|i| window[WINDOW_SAMPLES - 1 - i]));
    let filters = &*FILTERS;
    let hann = &*WINDOW;
    let mut frame = vec![0.0; FFT];
    let (mut re, mut im) = ([0.0; FFT], [0.0; FFT]);
    let mut power = vec![0.0; BINS];
    let mut out = Vec::with_capacity(FRAMES * MELS);
    for t in 0..FRAMES {
        let start = t * HOP;
        for (n, sample) in frame.iter_mut().enumerate() {
            *sample = padded[start + n] * hann[n];
        }
        power_spectrum(&frame, &mut re, &mut im, &mut power);
        let mut mels = [0.0f64; MELS];
        for (p, row) in power.iter().zip(filters) {
            if *p == 0.0 {
                continue;
            }
            for (mel, weight) in mels.iter_mut().zip(row) {
                *mel += p * weight;
            }
        }
        out.extend(mels.iter().map(|&m| (10.0 * m.max(FLOOR).log10()) as f32));
    }
    out
}

/// Each window's vector from the audio tower at `model`, unit length, at
/// most [`BATCH`] windows a run.
///
/// # Errors
/// [`VisionError::Model`] when a run fails, [`VisionError::Output`] when the
/// model answers in a shape the pinned export doesn't.
pub async fn embed(
    runner: &dyn Runner,
    model: &Path,
    windows: &[Vec<f32>],
) -> Result<Vec<Vec<f32>>, VisionError> {
    let mut vectors = Vec::with_capacity(windows.len());
    for batch in windows.chunks(BATCH) {
        let features: Vec<f32> = batch
            .iter()
            .flat_map(|window| {
                debug_assert_eq!(window.len(), FRAMES * MELS);
                window.iter().copied()
            })
            .collect();
        let input = Tensor {
            shape: vec![batch.len(), 1, FRAMES, MELS],
            data: TensorData::F32(features),
        };
        let mut outputs = runner
            .run(model, vec![("input_features".to_string(), input)])
            .await?;
        let output = outputs
            .remove("audio_embeds")
            .ok_or_else(|| VisionError::Output("CLAP gave no audio_embeds".into()))?;
        let TensorData::F32(values) = output.data else {
            return Err(VisionError::Output("CLAP's audio_embeds aren't f32".into()));
        };
        let width = match output.shape.as_slice() {
            [rows, width] if *rows == batch.len() && *width > 0 => *width,
            shape => {
                return Err(VisionError::Output(format!(
                    "CLAP's audio_embeds are {shape:?} for {} windows",
                    batch.len()
                )));
            }
        };
        for vector in values.chunks_exact(width) {
            vectors.push(unit(vector.to_vec()));
        }
    }
    Ok(vectors)
}

/// `vector` at unit length; all zeros stays so.
fn unit(mut vector: Vec<f32>) -> Vec<f32> {
    let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 && norm.is_finite() {
        vector.iter_mut().for_each(|v| *v /= norm);
    }
    vector
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, sync::Mutex};

    use async_trait::async_trait;

    use super::*;

    fn sine(hz: f64, amplitude: f64, samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|i| {
                (amplitude * (std::f64::consts::TAU * hz * i as f64 / f64::from(SAMPLE_RATE)).sin())
                    as f32
            })
            .collect()
    }

    fn at(features: &[f32], frame: usize, mel: usize) -> f32 {
        features[frame * MELS + mel]
    }

    /// Values `transformers` 4.49's `ClapFeatureExtractor` gives (its
    /// `audio_utils`, with `laion/larger_clap_music_and_speech`'s settings).
    #[test]
    fn features_match_the_reference_extractor() {
        let ten_seconds = log_mel(&sine(1000.0, 0.5, WINDOW_SAMPLES));
        assert_eq!(ten_seconds.len(), FRAMES * MELS);
        let mean =
            ten_seconds.iter().map(|&v| f64::from(v)).sum::<f64>() / ten_seconds.len() as f64;
        assert!((mean - -66.187_78).abs() < 1e-3, "mean {mean}");
        for (frame, mel, want) in [
            (0, 0, 0.976_067_7),
            (0, 40, -20.880_55),
            (500, 10, -38.495_514),
            (500, 20, -22.446_993),
            (500, 63, -100.0),
            (1000, 30, -9.639_013),
        ] {
            let got = at(&ten_seconds, frame, mel);
            assert!(
                (got - want).abs() < 2e-3,
                "[{frame}][{mel}] {got} vs {want}"
            );
        }

        // Three seconds, repeated three times and then silent.
        let short = log_mel(&sine(440.0, 0.25, 3 * SAMPLE_RATE as usize));
        let mean = short.iter().map(|&v| f64::from(v)).sum::<f64>() / short.len() as f64;
        assert!((mean - -75.245_735).abs() < 1e-3, "mean {mean}");
        for (frame, mel, want) in [
            (0, 0, 2.607_399_4),
            (0, 40, -34.566_21),
            (500, 10, -27.212_79),
            (500, 20, -62.950_687),
            (500, 63, -100.0),
            (1000, 30, -100.0),
        ] {
            let got = at(&short, frame, mel);
            assert!(
                (got - want).abs() < 2e-3,
                "[{frame}][{mel}] {got} vs {want}"
            );
        }
    }

    #[test]
    fn the_fft_is_a_dft() {
        let frame: Vec<f64> = (0..FFT)
            .map(|n| ((n * 37 % 101) as f64 - 50.0) / 50.0)
            .collect();
        let (mut re, mut im) = ([0.0; FFT], [0.0; FFT]);
        let mut power = vec![0.0; BINS];
        power_spectrum(&frame, &mut re, &mut im, &mut power);
        for bin in [0, 1, 7, 256, 511, 512] {
            let (mut r, mut i) = (0.0, 0.0);
            for (n, x) in frame.iter().enumerate() {
                let angle = -std::f64::consts::TAU * (bin * n) as f64 / FFT as f64;
                r += x * angle.cos();
                i += x * angle.sin();
            }
            let want = r * r + i * i;
            assert!(
                (power[bin] - want).abs() <= 1e-9 * want.max(1.0),
                "bin {bin}"
            );
        }
    }

    #[test]
    fn a_long_clip_is_cut_and_silence_floors() {
        let long = sine(1000.0, 0.5, WINDOW_SAMPLES + 12_345);
        assert_eq!(log_mel(&long), log_mel(&long[..WINDOW_SAMPLES]));
        assert!(log_mel(&[]).iter().all(|&v| v == -100.0));
    }

    /// Answers each window with its first feature on one axis, recording
    /// the batches it's asked.
    struct Echo(Mutex<Vec<usize>>);

    #[async_trait]
    impl Runner for Echo {
        async fn run(
            &self,
            _model: &Path,
            mut inputs: Vec<(String, Tensor)>,
        ) -> Result<HashMap<String, Tensor>, VisionError> {
            let (name, input) = inputs.remove(0);
            assert_eq!(name, "input_features");
            let rows = input.shape[0];
            assert_eq!(input.shape, [rows, 1, FRAMES, MELS]);
            self.0.lock().unwrap().push(rows);
            let TensorData::F32(features) = input.data else {
                unreachable!()
            };
            let mut out = Vec::new();
            for row in features.as_chunks::<{ FRAMES * MELS }>().0 {
                out.extend([row[0], 0.0, 3.0]);
            }
            Ok(HashMap::from([(
                "audio_embeds".to_string(),
                Tensor {
                    shape: vec![rows, 3],
                    data: TensorData::F32(out),
                },
            )]))
        }
    }

    #[tokio::test]
    async fn windows_run_a_capped_batch_at_a_time_and_come_back_unit_length() {
        let runner = Echo(Mutex::default());
        let windows: Vec<Vec<f32>> = (0..6)
            .map(|n| {
                let mut window = vec![0.0; FRAMES * MELS];
                window[0] = 4.0 * n as f32;
                window
            })
            .collect();
        let vectors = embed(&runner, Path::new("model.onnx"), &windows)
            .await
            .unwrap();
        assert_eq!(*runner.0.lock().unwrap(), [BATCH, 2]);
        assert_eq!(vectors.len(), 6);
        assert_eq!(vectors[0], [0.0, 0.0, 1.0]);
        assert!((vectors[1][0] - 0.8).abs() < 1e-6 && (vectors[1][2] - 0.6).abs() < 1e-6);
    }
}
