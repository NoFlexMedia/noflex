// SPDX-License-Identifier: AGPL-3.0-only
//
// EBU R128 loudness after ITU-R BS.1770-4 and EBU Tech 3342, measured a
// step at a time: every value the result needs is kept in a checkpoint of
// fixed size, whatever the track's length. Audio is split into 100 ms
// segments of K-weighted power; four make a gating block, thirty a
// short-term window. Blocks and short-term values go into 0.1 LU
// histograms, as libebur128's histogram mode keeps them, so integrated
// loudness and loudness range come out within 0.05 LU of an exact gate.
// The edges keep momentary loudness, a block's, every segment: a 3 s
// short-term value trails the audio by half its window, which put a fade
// 1.5 s after it began.

use std::f64::consts::PI;

/// The rate audio is measured at. A step can't learn the source's rate, and
/// the host resamples to whatever it asks for; 48 kHz is BS.1770's own, at
/// which four times oversampling finds true peaks as the standard intends.
pub(crate) const RATE: u32 = 48_000;
/// The level silence measures, in LUFS, dBTP or dBFS.
pub(crate) const SILENCE: f32 = -120.0;
/// Histogram bins: 0.1 LU from -70 to +5 LUFS.
pub(crate) const BINS: usize = 750;
/// 100 ms segments in each edge envelope: 30 s.
pub(crate) const EDGE: usize = 300;

/// BS.1770's absolute gate, and the histograms' floor.
const FLOOR: f64 = -70.0;
const SEGMENT_FRAMES: u32 = RATE / 10;
const BLOCK: usize = 4;
const SHORT_TERM: usize = 30;
/// Levels a segment's loudness is checked against for the edges: whole LU
/// from -70 to +5 LUFS, so the silence threshold can be picked once the
/// integrated loudness is known.
const LADDER: usize = 76;
/// Quieter than this under the integrated loudness is silence for a
/// crossfade: a -8 LUFS master's tail under -38 LUFS is lost under the next
/// track, and a -60 dBFS absolute floor would call tape hiss music.
const SILENT_UNDER_LU: f64 = 30.0;
const NONE: u32 = u32::MAX;
/// Oversampling taps per phase; history holds as many input samples.
const TAPS: usize = 12;
/// Wider than [`f32::MAX`]'s square, so a loud sample can't make it infinite.
const POWER_LIMIT: f64 = 1e30;
/// The largest checkpoint: a track of at least 30 s.
const CHECKPOINT_BYTES: usize = 8_250;

/// One second-order section, run in transposed direct form II.
#[derive(Debug, Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
}

impl Biquad {
    fn run(&self, state: &mut [f64; 2], x: f64) -> f64 {
        let y = self.b[0] * x + state[0];
        state[0] = self.b[1] * x - self.a[0] * y + state[1];
        state[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// BS.1770's K-weighting for `rate`: the head's high shelf, then the RLB
/// high-pass. The standard tabulates coefficients for 48 kHz only; these
/// come from the analog prototype as libebur128 derives them, and match the
/// table there.
fn k_weighting(rate: f64) -> [Biquad; 2] {
    let shelf = {
        let f0 = 1_681.974_450_955_533;
        let gain = 3.999_843_853_973_347;
        let q = 0.707_175_236_955_419_6;
        let k = (PI * f0 / rate).tan();
        let vh = 10f64.powf(gain / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        Biquad {
            b: [
                (vh + vb * k / q + k * k) / a0,
                2.0 * (k * k - vh) / a0,
                (vh - vb * k / q + k * k) / a0,
            ],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        }
    };
    let high_pass = {
        let f0 = 38.135_470_876_024_44;
        let q = 0.500_327_037_323_877_3;
        let k = (PI * f0 / rate).tan();
        let a0 = 1.0 + k / q + k * k;
        Biquad {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        }
    };
    [shelf, high_pass]
}

/// The three in-between phases of a four times oversampling interpolator:
/// a 49-tap Kaiser-windowed sinc, whose fourth phase is the input itself.
/// Each phase sums to one, so a held level reads as itself.
fn oversampling_phases() -> [[f64; TAPS]; 3] {
    const CENTRE: f64 = 24.0;
    const BETA: f64 = 5.0;
    let mut phases = [[0.0; TAPS]; 3];
    for (p, phase) in phases.iter_mut().enumerate() {
        for (k, tap) in phase.iter_mut().enumerate() {
            let n = (p + 1 + 4 * k) as f64;
            let x = (n - CENTRE) / 4.0;
            let sinc = (PI * x).sin() / (PI * x);
            let r = (n - CENTRE) / CENTRE;
            *tap = sinc * bessel_i0(BETA * (1.0 - r * r).max(0.0).sqrt()) / bessel_i0(BETA);
        }
        let sum: f64 = phase.iter().sum();
        phase.iter_mut().for_each(|tap| *tap /= sum);
    }
    phases
}

/// The modified Bessel function of the first kind, order zero.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..32 {
        term *= (x / (2.0 * k as f64)).powi(2);
        sum += term;
    }
    sum
}

/// Loudness of summed channel power, LUFS; negative infinity for none.
fn lufs(power: f64) -> f64 {
    if power > 1e-20 {
        -0.691 + 10.0 * power.log10()
    } else {
        f64::NEG_INFINITY
    }
}

fn reported(level: f64) -> f32 {
    level.max(f64::from(SILENCE)) as f32
}

fn decibels(amplitude: f64) -> f32 {
    reported(if amplitude > 1e-6 {
        20.0 * amplitude.log10()
    } else {
        f64::NEG_INFINITY
    })
}

/// The histogram bin `level` counts in, if it passes the absolute gate.
fn bin(level: f64) -> Option<usize> {
    (level >= FLOOR).then(|| (((level - FLOOR) * 10.0) as usize).min(BINS - 1))
}

/// The first bin wholly at or above `gate`.
fn first_bin_from(gate: f64) -> usize {
    if gate <= FLOOR {
        0
    } else {
        (((gate - FLOOR) * 10.0).ceil() as usize).min(BINS)
    }
}

fn bin_level(bin: usize) -> f64 {
    FLOOR + (bin as f64 + 0.5) / 10.0
}

fn bin_power(bin: usize) -> f64 {
    10f64.powf((bin_level(bin) + 0.691) / 10.0)
}

/// Mean power of the blocks counted from bin `from` on, and how many.
fn mean_power(histogram: &[u32], from: usize) -> (f64, u64) {
    let (power, count) = histogram
        .iter()
        .enumerate()
        .skip(from)
        .fold((0.0, 0u64), |(power, count), (bin, &n)| {
            (power + f64::from(n) * bin_power(bin), count + u64::from(n))
        });
    (
        if count == 0 {
            0.0
        } else {
            power / count as f64
        },
        count,
    )
}

/// Gated integrated loudness of a block histogram, LUFS, or `None` when no
/// block passes the absolute gate. Adding tracks' histograms first gives an
/// album's.
pub(crate) fn integrated(histogram: &[u32]) -> Option<f64> {
    let (power, count) = mean_power(histogram, 0);
    if count == 0 {
        return None;
    }
    let (power, count) = mean_power(histogram, first_bin_from(lufs(power) - 10.0));
    (count > 0).then(|| lufs(power))
}

/// Loudness range of a short-term histogram, LU: from the 10th to the 95th
/// percentile of the values within 20 LU of their mean.
fn range(histogram: &[u32]) -> f64 {
    let (power, count) = mean_power(histogram, 0);
    if count == 0 {
        return 0.0;
    }
    let from = first_bin_from(lufs(power) - 20.0);
    let kept: u64 = histogram.iter().skip(from).map(|&n| u64::from(n)).sum();
    if kept == 0 {
        return 0.0;
    }
    let at = |percentile: f64| {
        let rank = ((kept - 1) as f64 * percentile).round() as u64;
        let mut seen = 0;
        for (bin, &n) in histogram.iter().enumerate().skip(from) {
            seen += u64::from(n);
            if seen > rank {
                return bin_level(bin);
            }
        }
        bin_level(BINS - 1)
    };
    at(0.95) - at(0.10)
}

/// Hundredths of a LU, silence at -12,000.
fn centi(level: f64) -> i16 {
    (f64::from(reported(level)) * 100.0)
        .round()
        .clamp(-12_000.0, f64::from(i16::MAX)) as i16
}

/// What a finished measurement reports; see the WIT `loudness` record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Measurement {
    pub integrated_lufs: f32,
    pub true_peak_dbtp: f32,
    pub sample_peak_dbfs: f32,
    pub range_lu: f32,
    pub duration_ms: u64,
    pub blocks: u32,
    pub histogram: Vec<u32>,
    pub lead_silence_ms: u32,
    pub trail_silence_ms: u32,
    pub intro: Vec<i16>,
    pub outro: Vec<i16>,
}

/// A measurement under way over interleaved stereo at [`RATE`].
pub(crate) struct Meter {
    weighting: [Biquad; 2],
    phases: [[f64; TAPS]; 3],
    frames: u64,
    /// By channel, then filter stage.
    filter: [[[f64; 2]; 2]; 2],
    /// By channel, newest first.
    history: [[f32; TAPS]; 2],
    sample_peak: f32,
    true_peak: f64,
    /// Summed K-weighted squares of the segment under way.
    partial: f64,
    partial_frames: u32,
    /// The last [`SHORT_TERM`] segments' power, by segment index.
    recent: [f64; SHORT_TERM],
    segments: u32,
    blocks: u32,
    block_histogram: [u32; BINS],
    short_histogram: [u32; BINS],
    /// The first [`EDGE`] momentary values.
    intro: Vec<i16>,
    /// The last [`EDGE`] momentary values, by segment index.
    outro: [i16; EDGE],
    /// The first segment at least as loud as each [`LADDER`] level.
    lead: [u32; LADDER],
    /// One past the last segment at least as loud as each level.
    trail: [u32; LADDER],
}

impl Meter {
    fn new() -> Self {
        Self {
            weighting: k_weighting(f64::from(RATE)),
            phases: oversampling_phases(),
            frames: 0,
            filter: [[[0.0; 2]; 2]; 2],
            history: [[0.0; TAPS]; 2],
            sample_peak: 0.0,
            true_peak: 0.0,
            partial: 0.0,
            partial_frames: 0,
            recent: [0.0; SHORT_TERM],
            segments: 0,
            blocks: 0,
            block_histogram: [0; BINS],
            short_histogram: [0; BINS],
            intro: Vec::with_capacity(EDGE),
            outro: [0; EDGE],
            lead: [NONE; LADDER],
            trail: [0; LADDER],
        }
    }

    /// Frames measured so far.
    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    /// Measure interleaved little-endian `f32` stereo frames; a trailing
    /// partial frame is ignored, as the host never sends one.
    pub(crate) fn add(&mut self, pcm: &[u8]) {
        for frame in pcm.as_chunks::<8>().0 {
            let mut power = 0.0;
            for (channel, bytes) in frame.as_chunks::<4>().0.iter().enumerate() {
                let sample = f32::from_le_bytes(*bytes);
                // A decoder's NaN would poison every sum after it.
                let sample = if sample.is_finite() { sample } else { 0.0 };
                self.sample_peak = self.sample_peak.max(sample.abs());
                let history = &mut self.history[channel];
                history.copy_within(..TAPS - 1, 1);
                history[0] = sample;
                for phase in &self.phases {
                    let y: f64 = phase
                        .iter()
                        .zip(history.iter())
                        .map(|(tap, &x)| tap * f64::from(x))
                        .sum();
                    self.true_peak = self.true_peak.max(y.abs());
                }
                let [shelf, high_pass] = &self.weighting;
                let [first, second] = &mut self.filter[channel];
                let z = high_pass.run(second, shelf.run(first, f64::from(sample)));
                power += z * z;
            }
            self.partial = (self.partial + power).min(POWER_LIMIT);
            self.partial_frames += 1;
            self.frames += 1;
            if self.partial_frames == SEGMENT_FRAMES {
                self.close_segment();
            }
        }
    }

    fn close_segment(&mut self) {
        let power = self.partial / f64::from(SEGMENT_FRAMES);
        let index = self.segments;
        self.recent[index as usize % SHORT_TERM] = power;
        self.segments += 1;
        self.partial = 0.0;
        self.partial_frames = 0;
        mark_edges(&mut self.lead, &mut self.trail, index, lufs(power));
        let segments = self.segments as usize;
        if segments >= BLOCK {
            self.blocks += 1;
            if let Some(bin) = bin(lufs(self.mean_of_last(BLOCK))) {
                self.block_histogram[bin] += 1;
            }
        }
        let short_term = lufs(self.mean_of_last(segments.min(SHORT_TERM)));
        if segments >= SHORT_TERM
            && let Some(bin) = bin(short_term)
        {
            self.short_histogram[bin] += 1;
        }
        let value = centi(lufs(self.mean_of_last(segments.min(BLOCK))));
        if self.intro.len() < EDGE {
            self.intro.push(value);
        }
        self.outro[(segments - 1) % EDGE] = value;
        // A filter ringing down through silence reaches subnormals, which
        // are slow on most hosts.
        for state in self.filter.iter_mut().flatten().flatten() {
            if state.abs() < 1e-30 {
                *state = 0.0;
            }
        }
    }

    fn mean_of_last(&self, count: usize) -> f64 {
        let end = self.segments as usize;
        (end - count..end)
            .map(|i| self.recent[i % SHORT_TERM])
            .sum::<f64>()
            / count as f64
    }

    /// The result, or `None` if no audio was measured.
    pub(crate) fn finish(&self) -> Option<Measurement> {
        if self.frames == 0 {
            return None;
        }
        let duration_ms = self.frames * 1000 / u64::from(RATE);
        let integrated = integrated(&self.block_histogram);
        // The segment cut short by the end of the track still counts as
        // sound or silence.
        let (mut lead, mut trail) = (self.lead, self.trail);
        if self.partial_frames > 0 {
            let power = self.partial / f64::from(self.partial_frames);
            mark_edges(&mut lead, &mut trail, self.segments, lufs(power));
        }
        let threshold = integrated.map_or(FLOOR, |level| (level - SILENT_UNDER_LU).max(FLOOR));
        let level = (((threshold - FLOOR).ceil()) as usize).min(LADDER - 1);
        let at = |segment: u32| (u64::from(segment) * 100).min(duration_ms);
        let (lead_ms, trail_ms) = if lead[level] == NONE {
            (duration_ms, duration_ms)
        } else {
            (at(lead[level]), duration_ms - at(trail[level]))
        };
        let shown = (self.segments as usize).min(EDGE);
        let outro = (self.segments as usize - shown..self.segments as usize)
            .map(|i| self.outro[i % EDGE])
            .collect();
        Some(Measurement {
            integrated_lufs: reported(integrated.unwrap_or(f64::NEG_INFINITY)),
            true_peak_dbtp: decibels(self.true_peak.max(f64::from(self.sample_peak))),
            sample_peak_dbfs: decibels(f64::from(self.sample_peak)),
            range_lu: range(&self.short_histogram) as f32,
            duration_ms,
            blocks: self.blocks,
            histogram: self.block_histogram.to_vec(),
            lead_silence_ms: u32::try_from(lead_ms).unwrap_or(u32::MAX),
            trail_silence_ms: u32::try_from(trail_ms).unwrap_or(u32::MAX),
            intro: self.intro.clone(),
            outro,
        })
    }

    /// Fixed-layout little-endian state, at most [`CHECKPOINT_BYTES`].
    pub(crate) fn checkpoint(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(CHECKPOINT_BYTES);
        out.extend_from_slice(&self.frames.to_le_bytes());
        for state in self.filter.iter().flatten().flatten() {
            out.extend_from_slice(&state.to_le_bytes());
        }
        for sample in self.history.iter().flatten() {
            out.extend_from_slice(&sample.to_le_bytes());
        }
        out.extend_from_slice(&self.sample_peak.to_le_bytes());
        out.extend_from_slice(&self.true_peak.to_le_bytes());
        out.extend_from_slice(&self.partial.to_le_bytes());
        out.extend_from_slice(&self.partial_frames.to_le_bytes());
        for power in &self.recent {
            out.extend_from_slice(&power.to_le_bytes());
        }
        out.extend_from_slice(&self.segments.to_le_bytes());
        out.extend_from_slice(&self.blocks.to_le_bytes());
        for count in self.block_histogram.iter().chain(&self.short_histogram) {
            out.extend_from_slice(&count.to_le_bytes());
        }
        out.extend_from_slice(&(self.intro.len() as u16).to_le_bytes());
        for value in self.intro.iter().chain(&self.outro) {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for segment in self.lead.iter().chain(&self.trail) {
            out.extend_from_slice(&segment.to_le_bytes());
        }
        out
    }

    /// Resume from [`Self::checkpoint`]'s bytes, or start afresh from none.
    /// `None` for state that isn't one this meter could have written.
    pub(crate) fn resume(bytes: &[u8]) -> Option<Self> {
        let mut meter = Self::new();
        if bytes.is_empty() {
            return Some(meter);
        }
        let mut input = Reader(bytes);
        meter.frames = u64::from_le_bytes(input.take()?);
        for state in meter.filter.iter_mut().flatten().flatten() {
            *state = input.f64()?;
        }
        for sample in meter.history.iter_mut().flatten() {
            *sample = f32::from_le_bytes(input.take()?);
            sample.is_finite().then_some(())?;
        }
        meter.sample_peak = f32::from_le_bytes(input.take()?);
        meter.true_peak = input.f64()?;
        meter.partial = input.f64()?;
        meter.partial_frames = input.u32()?;
        for power in &mut meter.recent {
            *power = input.f64()?;
        }
        meter.segments = input.u32()?;
        meter.blocks = input.u32()?;
        for count in meter
            .block_histogram
            .iter_mut()
            .chain(&mut meter.short_histogram)
        {
            *count = input.u32()?;
        }
        let intro = usize::from(u16::from_le_bytes(input.take()?));
        for _ in 0..intro {
            meter.intro.push(i16::from_le_bytes(input.take()?));
        }
        for value in &mut meter.outro {
            *value = i16::from_le_bytes(input.take()?);
        }
        for segment in meter.lead.iter_mut().chain(&mut meter.trail) {
            *segment = input.u32()?;
        }
        let segments = meter.segments as usize;
        let sum = |histogram: &[u32]| histogram.iter().map(|&n| u64::from(n)).sum::<u64>();
        let consistent = input.0.is_empty()
            && meter.sample_peak.is_finite()
            && meter.sample_peak >= 0.0
            && meter.true_peak >= 0.0
            && (0.0..=POWER_LIMIT).contains(&meter.partial)
            && meter.recent.iter().all(|power| *power >= 0.0)
            && meter.partial_frames < SEGMENT_FRAMES
            && meter.frames
                == u64::from(meter.segments) * u64::from(SEGMENT_FRAMES)
                    + u64::from(meter.partial_frames)
            && meter.blocks as usize == segments.saturating_sub(BLOCK - 1)
            && sum(&meter.block_histogram) <= u64::from(meter.blocks)
            && sum(&meter.short_histogram) <= segments.saturating_sub(SHORT_TERM - 1) as u64
            && intro == segments.min(EDGE)
            && meter
                .lead
                .iter()
                .all(|&first| first == NONE || first < meter.segments)
            && meter.trail.iter().all(|&end| end <= meter.segments);
        consistent.then_some(meter)
    }
}

/// Note that segment `index` reached `level`, for every ladder level it did.
fn mark_edges(lead: &mut [u32; LADDER], trail: &mut [u32; LADDER], index: u32, level: f64) {
    if level < FLOOR {
        return;
    }
    let reached = (((level - FLOOR).floor() as usize) + 1).min(LADDER);
    for rung in 0..reached {
        if lead[rung] == NONE {
            lead[rung] = index;
        }
        trail[rung] = index + 1;
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn f64(&mut self) -> Option<f64> {
        Some(f64::from_le_bytes(self.take()?)).filter(|value| value.is_finite())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Interleaved stereo of `seconds` of a sine at `hz`, its peak `dbfs`,
    /// starting at `phase` radians, in both channels.
    fn sine(hz: f64, dbfs: f64, seconds: f64, phase: f64) -> Vec<u8> {
        let amplitude = 10f64.powf(dbfs / 20.0);
        let frames = (seconds * f64::from(RATE)).round() as usize;
        let mut pcm = Vec::with_capacity(frames * 8);
        for n in 0..frames {
            let sample =
                (amplitude * (2.0 * PI * hz * n as f64 / f64::from(RATE) + phase).sin()) as f32;
            pcm.extend_from_slice(&sample.to_le_bytes());
            pcm.extend_from_slice(&sample.to_le_bytes());
        }
        pcm
    }

    fn silence(seconds: f64) -> Vec<u8> {
        vec![0; (seconds * f64::from(RATE)).round() as usize * 8]
    }

    /// Measure `parts` one after another, resuming from a checkpoint
    /// between each so every test also checks resuming.
    fn measure(parts: &[Vec<u8>]) -> Measurement {
        let mut state = Vec::new();
        for part in parts {
            let mut meter = Meter::resume(&state).unwrap();
            meter.add(part);
            state = meter.checkpoint();
        }
        Meter::resume(&state).unwrap().finish().unwrap()
    }

    fn close(actual: f32, expected: f64, tolerance: f64) {
        assert!(
            (f64::from(actual) - expected).abs() <= tolerance,
            "{actual} is not within {tolerance} of {expected}"
        );
    }

    #[test]
    fn k_weighting_at_48k_matches_bs1770s_table() {
        let [shelf, high_pass] = k_weighting(48_000.0);
        let expected = [
            1.535_124_859_586_97,
            -2.691_696_189_406_38,
            1.198_392_810_852_85,
            -1.690_659_293_182_41,
            0.732_480_774_215_85,
        ];
        let actual = [shelf.b[0], shelf.b[1], shelf.b[2], shelf.a[0], shelf.a[1]];
        for (a, e) in actual.iter().zip(expected) {
            assert!((a - e).abs() < 1e-9, "{a} vs {e}");
        }
        assert!((high_pass.a[0] + 1.990_047_454_833_98).abs() < 1e-9);
        assert!((high_pass.a[1] - 0.990_072_250_366_21).abs() < 1e-9);
    }

    #[test]
    fn a_full_scale_997_hz_sine_in_one_channel_is_minus_3_01_lufs() {
        let amplitude = 1.0f64;
        let frames = 20 * RATE as usize;
        let mut pcm = Vec::with_capacity(frames * 8);
        for n in 0..frames {
            let sample = (amplitude * (2.0 * PI * 997.0 * n as f64 / f64::from(RATE)).sin()) as f32;
            pcm.extend_from_slice(&sample.to_le_bytes());
            pcm.extend_from_slice(&0f32.to_le_bytes());
        }
        close(measure(&[pcm]).integrated_lufs, -3.01, 0.06);
    }

    #[test]
    fn tech_3341_cases_measure_minus_23_lufs() {
        // Tech 3341 tests 1 to 4: a 1 kHz stereo sine at -23, then gating.
        let at = |dbfs, seconds| sine(1000.0, dbfs, seconds, 0.0);
        close(measure(&[at(-23.0, 20.0)]).integrated_lufs, -23.0, 0.1);
        close(measure(&[at(-33.0, 20.0)]).integrated_lufs, -33.0, 0.1);
        let relative = measure(&[at(-36.0, 10.0), at(-23.0, 60.0), at(-36.0, 10.0)]);
        close(relative.integrated_lufs, -23.0, 0.1);
        let absolute = measure(&[
            at(-72.0, 10.0),
            at(-36.0, 10.0),
            at(-23.0, 60.0),
            at(-36.0, 10.0),
            at(-72.0, 10.0),
        ]);
        close(absolute.integrated_lufs, -23.0, 0.1);
    }

    #[test]
    fn tech_3342_cases_measure_their_loudness_range() {
        let at = |dbfs, seconds| sine(1000.0, dbfs, seconds, 0.0);
        close(
            measure(&[at(-20.0, 20.0), at(-30.0, 20.0)]).range_lu,
            10.0,
            1.0,
        );
        close(
            measure(&[at(-20.0, 20.0), at(-15.0, 20.0)]).range_lu,
            5.0,
            1.0,
        );
        close(
            measure(&[at(-40.0, 20.0), at(-20.0, 20.0)]).range_lu,
            20.0,
            1.0,
        );
        let steps = [-50.0, -35.0, -20.0, -35.0, -50.0].map(|dbfs| at(dbfs, 20.0));
        close(measure(&steps).range_lu, 15.0, 1.0);
    }

    #[test]
    fn true_peak_finds_the_peak_between_samples() {
        // A quarter-rate sine 45 degrees off its samples peaks between
        // them, 3 dB over the largest.
        let measured = measure(&[sine(12_000.0, 0.0, 2.0, PI / 4.0)]);
        close(measured.sample_peak_dbfs, -3.01, 0.01);
        close(measured.true_peak_dbtp, 0.0, 0.3);
        let low = measure(&[sine(997.0, -6.0, 2.0, 0.0)]);
        close(low.true_peak_dbtp, -6.0, 0.05);
    }

    #[test]
    fn edges_time_silence_relative_to_the_track() {
        let measured = measure(&[
            silence(1.5),
            sine(1000.0, -20.0, 40.0, 0.0),
            sine(1000.0, -70.0, 2.0, 0.0),
            silence(0.75),
        ]);
        assert_eq!(measured.duration_ms, 44_250);
        assert!(
            (1_500..=1_600).contains(&measured.lead_silence_ms),
            "{measured:?}"
        );
        // The -70 dBFS tail is 50 LU under the track: silence too.
        assert!((2_650..=2_850).contains(&measured.trail_silence_ms));
        assert_eq!(measured.intro.len(), EDGE);
        assert_eq!(measured.outro.len(), EDGE);
        assert_eq!(measured.intro[0], -12_000);
        // Each value is the 400 ms up to its segment's end: the tone starts
        // 1.5 s in, so the window ending 1.6 s in holds a quarter of it, and
        // the one ending 1.9 s in all of it.
        let at = |values: &[i16], i: usize| f32::from(values[i]) / 100.0;
        close(at(&measured.intro, 14), -120.0, 0.0);
        close(at(&measured.intro, 15), -26.02, 0.1);
        close(at(&measured.intro, 18), -20.0, 0.1);
        // The last 3 s: the tone ends 41.5 s in, and the last value is the
        // window ending 44.2 s in, so the one ending 41.6 s in is 26 before it.
        let last = measured.outro.len() - 1;
        close(at(&measured.outro, last - 27), -20.0, 0.1);
        close(at(&measured.outro, last - 26), -21.25, 0.1);
        close(at(&measured.outro, last - 15), -70.0, 0.1);
        close(at(&measured.outro, last), -120.0, 0.0);
        assert_eq!(measured.blocks, 442 - 3);
    }

    #[test]
    fn a_silent_track_is_silence_throughout() {
        let measured = measure(&[silence(2.05)]);
        assert_eq!(measured.integrated_lufs, SILENCE);
        assert_eq!(measured.true_peak_dbtp, SILENCE);
        assert_eq!(measured.range_lu, 0.0);
        assert_eq!(measured.lead_silence_ms, 2_050);
        assert_eq!(measured.trail_silence_ms, 2_050);
        assert!(measured.histogram.iter().all(|&n| n == 0));
        assert!(Meter::resume(&[]).unwrap().finish().is_none());
    }

    #[test]
    fn an_album_of_one_track_measures_as_the_track() {
        let measured = measure(&[
            sine(1000.0, -18.0, 10.0, 0.0),
            sine(200.0, -30.0, 10.0, 0.0),
        ]);
        let doubled: Vec<u32> = measured.histogram.iter().map(|n| n * 2).collect();
        close(
            integrated(&doubled).unwrap() as f32,
            f64::from(measured.integrated_lufs),
            1e-4,
        );
    }

    #[test]
    fn checkpoints_stay_well_under_16_kib_and_reject_tampering() {
        let mut meter = Meter::resume(&[]).unwrap();
        meter.add(&sine(1000.0, -20.0, 45.05, 0.0));
        let state = meter.checkpoint();
        assert_eq!(state.len(), CHECKPOINT_BYTES);
        assert_eq!(Meter::resume(&state).unwrap().frames(), 45_050 * 48);
        assert!(Meter::resume(&state[..state.len() - 1]).is_none());
        let mut frames = state.clone();
        frames[0] ^= 1;
        assert!(Meter::resume(&frames).is_none());
        let mut nan = state;
        nan[8..16].copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(Meter::resume(&nan).is_none());
    }
}
