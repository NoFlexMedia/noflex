// SPDX-License-Identifier: AGPL-3.0-only
//
// What an episode shares with its neighbours. A title sequence recurs in most
// of a season; a recap matches only the episode it recaps, and a song or a
// stock sound effect only the odd one. So the stretch of the episode the most
// neighbours share is its recurring segment, and its edges are where those
// neighbours, taken together, say it starts and ends.

use crate::align::SharedRun;

/// The stretch of a target episode its references agree it shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Agreement {
    /// First frame, inclusive.
    pub start: usize,
    /// Last frame, exclusive.
    pub end: usize,
    /// References whose runs cover it.
    pub support: usize,
    /// References compared.
    pub compared: usize,
}

/// The stretch the most references share with the target, from each
/// reference's runs in the target's frames (`runs[r]` for reference `r`).
///
/// One reference is enough while there are fewer than three; past that, a
/// stretch needs two, which keeps a recap of the previous episode out. Ties go
/// to the longer stretch. Edges are the median of the supporting runs' edges,
/// so one reference sharing a few more seconds can't stretch it. `None`
/// when no stretch of at least `min_frames` has enough support.
pub fn agree(runs: &[Vec<SharedRun>], min_frames: usize) -> Option<Agreement> {
    let compared = runs.len();
    let needed = if compared >= 3 { 2 } else { 1 };
    let horizon = runs.iter().flatten().map(|r| r.a_end).max()?;

    // Coverage counts each reference once, however many of its runs overlap.
    let mut delta = vec![0_i32; horizon + 1];
    for reference in runs {
        let mut covered: Vec<(usize, usize)> =
            reference.iter().map(|r| (r.a_start, r.a_end)).collect();
        covered.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (s, e) in covered {
            match merged.last_mut() {
                Some(last) if s <= last.1 => last.1 = last.1.max(e),
                _ => merged.push((s, e)),
            }
        }
        for (s, e) in merged {
            delta[s] += 1;
            delta[e] -= 1;
        }
    }

    let mut best: Option<(usize, usize, usize)> = None;
    let mut open: Option<(usize, usize)> = None;
    let mut level = 0_i32;
    for (frame, d) in delta.iter().enumerate() {
        level += d;
        let count = level.max(0) as usize;
        match (&mut open, count >= needed) {
            (None, true) => open = Some((frame, count)),
            (Some((_, peak)), true) => *peak = (*peak).max(count),
            (Some((start, peak)), false) => {
                let candidate = (*start, frame, *peak);
                let better = best.is_none_or(|(bs, be, bp)| {
                    (candidate.2, candidate.1 - candidate.0) > (bp, be - bs)
                });
                if candidate.1 - candidate.0 >= min_frames && better {
                    best = Some(candidate);
                }
                open = None;
            }
            (None, false) => {}
        }
    }
    let (start, end, _) = best?;

    let supporting: Vec<&SharedRun> = runs
        .iter()
        .filter_map(|reference| {
            reference
                .iter()
                .filter(|r| r.a_start < end && start < r.a_end)
                .max_by_key(|r| r.a_end.min(end) - r.a_start.max(start))
        })
        .collect();
    let median = |mut values: Vec<usize>| {
        values.sort_unstable();
        values[values.len() / 2]
    };
    Some(Agreement {
        start: median(supporting.iter().map(|r| r.a_start).collect()),
        end: median(supporting.iter().map(|r| r.a_end).collect()),
        support: supporting.len(),
        compared,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a_start: usize, a_end: usize) -> SharedRun {
        SharedRun {
            a_start,
            a_end,
            b_start: a_start,
            b_end: a_end,
            mean_errors: 2.0,
        }
    }

    #[test]
    fn the_most_shared_stretch_wins_over_a_longer_recap() {
        // Every neighbour shares the intro at 300–700; only one shares a
        // longer recap at 0–250.
        let runs = vec![
            vec![run(0, 250), run(300, 700)],
            vec![run(302, 698)],
            vec![run(298, 705)],
            vec![run(301, 699)],
        ];
        assert_eq!(
            agree(&runs, 100),
            Some(Agreement {
                start: 301,
                end: 700,
                support: 4,
                compared: 4,
            })
        );
    }

    #[test]
    fn one_reference_is_enough_only_while_there_are_few() {
        assert!(agree(&[vec![run(0, 400)], vec![]], 100).is_some());
        assert!(agree(&[vec![run(0, 400)], vec![], vec![]], 100).is_none());
        assert!(agree(&[vec![run(0, 50)]], 100).is_none());
        assert!(agree(&[vec![], vec![]], 100).is_none());
    }
}
