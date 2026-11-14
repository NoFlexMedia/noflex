// SPDX-License-Identifier: AGPL-3.0-only
//
// Shared runs between two sparse landmark fingerprints (Panako triplets):
// identical hashes vote for a diagonal, and each diagonal's agreeing
// landmarks, binned by the second, are scored like a dense fingerprint's
// frames. Unrelated audio shares almost no landmarks, so a second with even
// one agreeing landmark is evidence.

use std::collections::HashMap;

use crate::align::SharedRun;

/// One landmark: its hash and its anchor's frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Landmark {
    pub hash: u32,
    pub frame: u32,
}

/// How [`shared_landmark_runs`] decides that two fingerprints share audio.
#[derive(Debug, Clone, Copy)]
pub struct LandmarkConfig {
    /// Frames a second.
    pub frames_per_sec: f64,
    /// Agreeing landmarks within this many frames of a diagonal count for it:
    /// two encodes rarely put a peak in the same frame.
    pub diagonal_tolerance: u32,
    /// Empty seconds a run bridges, as quiet passages carry few peaks.
    pub bridge_secs: u32,
    /// The shortest run worth reporting.
    pub min_secs: f64,
    /// Diagonals verified per pair, best voted first.
    pub max_diagonals: usize,
}

const MAX_POSTINGS: usize = 32;

/// Runs of audio `a` and `b` share, longest first, at most one per stretch
/// of `a`. Both must be sorted by frame.
pub fn shared_landmark_runs(
    a: &[Landmark],
    b: &[Landmark],
    config: &LandmarkConfig,
) -> Vec<SharedRun> {
    let mut postings: HashMap<u32, Vec<u32>> = HashMap::new();
    for l in b {
        postings.entry(l.hash).or_default().push(l.frame);
    }
    let pairs: Vec<(u32, i64)> = a
        .iter()
        .flat_map(|l| {
            postings
                .get(&l.hash)
                .filter(|frames| frames.len() <= MAX_POSTINGS)
                .into_iter()
                .flatten()
                .map(move |&fb| (l.frame, i64::from(fb) - i64::from(l.frame)))
        })
        .collect();

    let tolerance = i64::from(config.diagonal_tolerance);
    let mut votes: HashMap<i64, u32> = HashMap::new();
    for &(_, d) in &pairs {
        *votes.entry(d).or_default() += 1;
    }
    let mut ranked: Vec<(i64, u32)> = votes
        .keys()
        .map(|&d| {
            (
                d,
                (-tolerance..=tolerance)
                    .map(|k| votes.get(&(d + k)).copied().unwrap_or(0))
                    .sum(),
            )
        })
        .filter(|&(_, v)| v >= 8)
        .collect();
    ranked.sort_by(|x, y| y.1.cmp(&x.1).then(x.0.cmp(&y.0)));
    let mut diagonals: Vec<i64> = Vec::new();
    for (d, _) in ranked {
        if diagonals.len() == config.max_diagonals {
            break;
        }
        if diagonals
            .iter()
            .all(|c| c.abs_diff(d) > config.diagonal_tolerance as u64 * 2)
        {
            diagonals.push(d);
        }
    }

    let mut runs: Vec<SharedRun> = diagonals
        .into_iter()
        .flat_map(|d| {
            let mut frames: Vec<u32> = pairs
                .iter()
                .filter(|&&(_, pd)| pd.abs_diff(d) <= config.diagonal_tolerance as u64)
                .map(|&(fa, _)| fa)
                .collect();
            frames.sort_unstable();
            frames.dedup();
            runs_on_diagonal(&frames, d, config)
        })
        .collect();
    runs.sort_by_key(|r| std::cmp::Reverse(r.len()));
    let mut kept: Vec<SharedRun> = Vec::new();
    for run in runs {
        if !kept
            .iter()
            .any(|k| run.a_start < k.a_end && k.a_start < run.a_end)
        {
            kept.push(run);
        }
    }
    kept
}

/// X-drop over one-second bins: a bin with an agreeing landmark scores up,
/// an empty one down. Edges are the first and last agreeing landmark.
fn runs_on_diagonal(frames: &[u32], diagonal: i64, config: &LandmarkConfig) -> Vec<SharedRun> {
    let Some(&last) = frames.last() else {
        return Vec::new();
    };
    let fps = config.frames_per_sec;
    let bins = (f64::from(last) / fps) as usize + 1;
    let mut counts = vec![0_u32; bins];
    for &f in frames {
        counts[(f64::from(f) / fps) as usize] += 1;
    }
    let score = |c: u32| match c {
        0 => -1_i32,
        1 => 1,
        _ => 2,
    };
    let x_drop = config.bridge_secs as i32;

    let mut runs = Vec::new();
    let mut k = 0;
    while k < bins {
        let start = k;
        let (mut total, mut best, mut best_end) = (0_i32, 0_i32, start);
        while k < bins {
            total += score(counts[k]);
            k += 1;
            if total > best {
                best = total;
                best_end = k;
            }
            if total <= 0 || best - total > x_drop {
                break;
            }
        }
        if best > 0 {
            let in_run = |f: &&u32| {
                let bin = (f64::from(**f) / fps) as usize;
                (start..best_end).contains(&bin)
            };
            let first = frames.iter().find(in_run).copied();
            let last = frames.iter().rev().find(in_run).copied();
            if let (Some(first), Some(last)) = (first, last)
                && f64::from(last - first) / fps >= config.min_secs
            {
                runs.push(SharedRun {
                    a_start: first as usize,
                    a_end: last as usize + 1,
                    b_start: (i64::from(first) + diagonal).max(0) as usize,
                    b_end: (i64::from(last) + 1 + diagonal).max(0) as usize,
                    mean_errors: 0.0,
                });
            }
            k = best_end;
        }
    }
    runs
}
