// SPDX-License-Identifier: AGPL-3.0-only
//
// Finding the stretches two dense audio fingerprints share. Identification
// matchers answer "where does this clip sit in that recording"; an intro is a
// stretch of unknown length at unknown positions in both, so this votes for
// diagonals with exact sub-fingerprint hits, then scores each diagonal frame by
// frame and keeps its maximal-scoring runs.

use std::collections::HashMap;

/// A stretch of audio two fingerprints share, in frames of each.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SharedRun {
    /// First frame in `a`, inclusive.
    pub a_start: usize,
    /// Last frame in `a`, exclusive.
    pub a_end: usize,
    /// Where `a_start` falls in `b`.
    pub b_start: usize,
    /// Where `a_end` falls in `b`. A run joined across a re-timed stretch
    /// needn't be as long in `b` as in `a`.
    pub b_end: usize,
    /// Mean bit errors per frame across the run, out of 32.
    pub mean_errors: f32,
}

impl SharedRun {
    pub fn len(&self) -> usize {
        self.a_end - self.a_start
    }

    pub fn is_empty(&self) -> bool {
        self.a_end == self.a_start
    }

    fn diagonal(&self) -> i64 {
        self.b_start as i64 - self.a_start as i64
    }
}

/// Joins runs that continue one another in both fingerprints: at most
/// `max_gap` frames apart in `a`, on diagonals at most `max_skew` frames
/// apart. An intro whose narration was re-timed between episodes, or cut
/// around an episode's own footage, matches as such a chain.
pub fn chain(mut runs: Vec<SharedRun>, max_gap: usize, max_skew: usize) -> Vec<SharedRun> {
    runs.sort_by_key(|r| r.a_start);
    let mut chained: Vec<SharedRun> = Vec::new();
    for run in runs {
        if let Some(last) = chained.last_mut()
            && run.a_start <= last.a_end + max_gap
            && run.diagonal().abs_diff(last.diagonal()) as usize <= max_skew
            && run.b_start + max_skew >= last.b_end
        {
            let (n_last, n_run) = (last.len() as f32, run.len() as f32);
            last.mean_errors =
                (last.mean_errors * n_last + run.mean_errors * n_run) / (n_last + n_run);
            last.a_end = last.a_end.max(run.a_end);
            last.b_end = last.b_end.max(run.b_end);
            continue;
        }
        chained.push(run);
    }
    chained
}

/// How [`shared_runs`] decides that frames match, in a fingerprint's own
/// frame rate.
#[derive(Debug, Clone, Copy)]
pub struct AlignConfig {
    /// Bit errors (of 32) below which an aligned frame counts toward a run.
    /// Unrelated audio averages 16.
    pub max_errors: u32,
    /// How far a run's score may fall below its best before it ends, in
    /// frames of unrelated audio: the longest gap of mismatch a run bridges.
    pub bridge_frames: usize,
    /// The shortest run worth reporting.
    pub min_frames: usize,
    /// Diagonals verified per pair, best voted first.
    pub max_diagonals: usize,
    /// Diagonals closer than this to a better one are the same alignment.
    pub diagonal_spread: usize,
}

/// Frames repeated more often than this in `b` say nothing about alignment:
/// silence, a held tone, a beat loop.
const MAX_POSTINGS: usize = 48;

/// Runs of audio `a` and `b` share, longest first, at most one per stretch
/// of `a`.
///
/// Diagonals (`b` index minus `a` index) are proposed by bit-exact frame
/// hits and verified frame by frame, so a shared stretch needs at least a
/// few bit-exact frames to be found. Two encodes of one master have many.
pub fn shared_runs(a: &[u32], b: &[u32], config: &AlignConfig) -> Vec<SharedRun> {
    let mut runs: Vec<SharedRun> = candidate_diagonals(a, b, config)
        .into_iter()
        .flat_map(|diagonal| runs_on_diagonal(a, b, diagonal, config))
        .collect();
    // Keep the best run over each stretch of `a`: a near-miss diagonal finds
    // the same stretch again, worse.
    runs.sort_by(|x, y| {
        y.len()
            .cmp(&x.len())
            .then(x.mean_errors.total_cmp(&y.mean_errors))
    });
    let mut kept: Vec<SharedRun> = Vec::new();
    for run in runs {
        let overlaps = kept
            .iter()
            .any(|k| run.a_start < k.a_end && k.a_start < run.a_end);
        if !overlaps {
            kept.push(run);
        }
    }
    kept
}

fn informative(frame: u32) -> bool {
    let ones = frame.count_ones();
    (3..=29).contains(&ones)
}

/// Diagonals ranked by exact-hit votes, each the best within
/// `diagonal_spread` of it.
fn candidate_diagonals(a: &[u32], b: &[u32], config: &AlignConfig) -> Vec<i64> {
    let mut postings: HashMap<u32, Vec<u32>> = HashMap::new();
    for (j, &frame) in b.iter().enumerate() {
        if informative(frame) {
            postings.entry(frame).or_default().push(j as u32);
        }
    }
    let mut votes: HashMap<i64, u32> = HashMap::new();
    for (i, frame) in a.iter().enumerate() {
        let Some(positions) = postings.get(frame) else {
            continue;
        };
        if positions.len() > MAX_POSTINGS {
            continue;
        }
        for &j in positions {
            *votes.entry(i64::from(j) - i as i64).or_default() += 1;
        }
    }
    // A diagonal's support includes its neighbours', as two encodes rarely
    // put frame boundaries at the same sample.
    let mut ranked: Vec<(i64, u32)> = votes
        .iter()
        .map(|(&d, &v)| {
            let near = votes.get(&(d - 1)).copied().unwrap_or(0)
                + votes.get(&(d + 1)).copied().unwrap_or(0);
            (d, v * 2 + near)
        })
        .filter(|&(_, score)| score >= 6)
        .collect();
    ranked.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let mut chosen: Vec<i64> = Vec::new();
    for (diagonal, _) in ranked {
        if chosen.len() == config.max_diagonals {
            break;
        }
        if chosen
            .iter()
            .all(|c| c.abs_diff(diagonal) as usize > config.diagonal_spread)
        {
            chosen.push(diagonal);
        }
    }
    chosen
}

/// Maximal-scoring runs along one diagonal, by X-drop: each frame scores
/// `max_errors - errors`, and a run ends at its best point once the score
/// falls `bridge_frames` worth of unrelated audio below it. Edges land on the
/// last matching frame without any smoothing window to blur them.
fn runs_on_diagonal(a: &[u32], b: &[u32], diagonal: i64, config: &AlignConfig) -> Vec<SharedRun> {
    let a_from = (-diagonal).max(0) as usize;
    let b_from = diagonal.max(0) as usize;
    let len = a
        .len()
        .saturating_sub(a_from)
        .min(b.len().saturating_sub(b_from));
    let errors = |k: usize| (a[a_from + k] ^ b[b_from + k]).count_ones();
    let unrelated = 16_i64 - i64::from(config.max_errors);
    let x_drop = unrelated.max(1) * config.bridge_frames as i64;

    let mut runs = Vec::new();
    let mut k = 0;
    while k < len {
        let start = k;
        let (mut score, mut best, mut best_end) = (0_i64, 0_i64, start);
        while k < len {
            score += i64::from(config.max_errors) - i64::from(errors(k));
            k += 1;
            if score > best {
                best = score;
                best_end = k;
            }
            if score <= 0 || best - score > x_drop {
                break;
            }
        }
        if best > 0 && best_end - start >= config.min_frames {
            let total: u32 = (start..best_end).map(errors).sum();
            runs.push(SharedRun {
                a_start: a_from + start,
                a_end: a_from + best_end,
                b_start: b_from + start,
                b_end: b_from + best_end,
                mean_errors: total as f32 / (best_end - start) as f32,
            });
        }
        // Frames past the best point were scored against this run; they may
        // open the next one.
        if best > 0 {
            k = best_end;
        }
    }
    runs
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A deterministic stand-in for a fingerprint of unrelated audio.
    fn noise(seed: u64, len: usize) -> Vec<u32> {
        let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u32
            })
            .collect()
    }

    /// Flips `bits` pseudo-random bits per frame, as a second encode would.
    fn degrade(frames: &[u32], bits: u32, seed: u64) -> Vec<u32> {
        let masks = noise(seed, frames.len() * bits as usize);
        frames
            .iter()
            .enumerate()
            .map(|(i, &f)| {
                (0..bits as usize).fold(f, |f, k| f ^ (1 << (masks[i * bits as usize + k] % 32)))
            })
            .collect()
    }

    const CONFIG: AlignConfig = AlignConfig {
        max_errors: 10,
        bridge_frames: 40,
        min_frames: 200,
        max_diagonals: 8,
        diagonal_spread: 40,
    };

    #[test]
    fn finds_a_shared_stretch_at_different_offsets() {
        let intro = noise(1, 3_000);
        let a = [noise(2, 1_000), intro.clone(), noise(3, 4_000)].concat();
        let b = [noise(4, 2_500), degrade(&intro, 4, 9), noise(5, 4_000)].concat();
        let runs = shared_runs(&a, &b, &CONFIG);
        assert_eq!(runs.len(), 1, "{runs:?}");
        let run = runs[0];
        // Bit-exact edges up to the odd unrelated frame that happens to agree.
        assert!(run.a_start.abs_diff(1_000) <= 2, "{run:?}");
        assert!(run.a_end.abs_diff(4_000) <= 2, "{run:?}");
        assert_eq!(run.b_start as i64 - run.a_start as i64, 1_500);
    }

    #[test]
    fn bridges_a_short_gap_but_not_a_long_one() {
        let intro = noise(1, 3_000);
        let mut b_intro = intro.clone();
        b_intro[1_000..1_020].copy_from_slice(&noise(7, 20));
        let a = [noise(2, 500), intro.clone(), noise(3, 500)].concat();
        let b = [noise(4, 500), b_intro, noise(5, 500)].concat();
        assert_eq!(shared_runs(&a, &b, &CONFIG).len(), 1);

        let mut split = intro.clone();
        split[1_000..1_400].copy_from_slice(&noise(8, 400));
        let b = [noise(4, 500), split, noise(5, 500)].concat();
        assert_eq!(shared_runs(&a, &b, &CONFIG).len(), 2);
    }

    #[test]
    fn unrelated_audio_and_silence_share_nothing() {
        assert!(shared_runs(&noise(1, 5_000), &noise(2, 5_000), &CONFIG).is_empty());
        let silence = vec![0_u32; 5_000];
        assert!(shared_runs(&silence, &silence, &CONFIG).is_empty());
    }
}
