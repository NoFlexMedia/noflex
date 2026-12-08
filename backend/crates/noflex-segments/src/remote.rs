// SPDX-License-Identifier: AGPL-3.0-only
//
// Checking a marker provider's answer against the edition it's for. A
// provider times a release, not this file: its ranges may be open-ended,
// overrun the runtime, overlap, or belong to another cut.

use noflex_core::{Segment, SegmentKind, SegmentSource};

/// How far a provider's release may run from the edition's before its
/// credits and previews, timed from the end, fall in the wrong place.
/// Intros and recaps, timed from the start, survive another cut's ending.
pub const RELEASE_TOLERANCE_MS: i64 = 5 * 60 * 1_000;
/// A range shorter than this isn't a marker but a slip.
const MIN_LENGTH_MS: i64 = 1_000;
/// A credits or preview end this far past the runtime is clamped to it, as
/// releases differ by a few seconds of logos; further past, it's another cut.
const OVERRUN_MS: i64 = 30_000;

/// One range as a provider answered it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteRange {
    pub kind: SegmentKind,
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
}

/// What can be kept of a provider's answer for an edition `runtime_ms`
/// long, as [`SegmentSource::Remote`] segments: open starts of recaps and
/// intros run from 0, open ends of credits and previews to the runtime,
/// invalid, reversed, overrunning and overlapping ranges are dropped, and
/// credits and previews go when the provider's release (`matched_ms`)
/// differs by more than [`RELEASE_TOLERANCE_MS`]. Each kind in `absent`
/// that nothing was kept for becomes a 0–0 segment, saying the edition has
/// none of it.
pub fn accept(
    ranges: &[RemoteRange],
    absent: &[SegmentKind],
    runtime_ms: i64,
    matched_ms: Option<i64>,
) -> Vec<Segment> {
    let other_cut = matched_ms.is_some_and(|m| (m - runtime_ms).abs() > RELEASE_TOLERANCE_MS);
    let mut kept: Vec<Segment> = Vec::new();
    for range in ranges {
        let from_end = matches!(range.kind, SegmentKind::Credits | SegmentKind::Preview);
        if from_end && other_cut {
            continue;
        }
        let start = match (range.start_ms, from_end) {
            (Some(start), _) => start,
            (None, false) => 0,
            (None, true) => continue,
        };
        let end = match (range.end_ms, from_end) {
            (Some(end), true) if end > runtime_ms && end - runtime_ms <= OVERRUN_MS => runtime_ms,
            (Some(end), _) => end,
            (None, true) => runtime_ms,
            (None, false) => continue,
        };
        if start < 0 || end > runtime_ms || end - start < MIN_LENGTH_MS {
            continue;
        }
        // A preview at the very start is a mislabelled recap or a bad vote.
        if range.kind == SegmentKind::Preview && start == 0 {
            continue;
        }
        let candidate = Segment {
            kind: range.kind,
            source: SegmentSource::Remote,
            start_ms: start,
            end_ms: end,
        };
        let overlaps = kept.iter().any(|s| {
            s.kind == candidate.kind
                && s.start_ms < candidate.end_ms
                && candidate.start_ms < s.end_ms
        });
        if !overlaps {
            kept.push(candidate);
        }
    }
    for &kind in absent {
        let from_end = matches!(kind, SegmentKind::Credits | SegmentKind::Preview);
        if !kept.iter().any(|s| s.kind == kind) && !(from_end && other_cut) {
            kept.push(Segment {
                kind,
                source: SegmentSource::Remote,
                start_ms: 0,
                end_ms: 0,
            });
        }
    }
    kept.sort_by_key(|s| (s.start_ms, s.kind));
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUNTIME: i64 = 1_394_000;

    fn range(kind: SegmentKind, start_ms: Option<i64>, end_ms: Option<i64>) -> RemoteRange {
        RemoteRange {
            kind,
            start_ms,
            end_ms,
        }
    }

    #[test]
    fn open_ranges_run_to_the_edge_they_are_timed_from() {
        let kept = accept(
            &[
                range(SegmentKind::Intro, None, Some(23_346)),
                range(SegmentKind::Credits, Some(1_332_115), None),
            ],
            &[],
            RUNTIME,
            Some(1_394_000),
        );
        assert_eq!(kept[0].start_ms, 0);
        assert_eq!(kept[0].end_ms, 23_346);
        assert_eq!((kept[1].start_ms, kept[1].end_ms), (1_332_115, RUNTIME));
        assert!(kept.iter().all(|s| s.source == SegmentSource::Remote));
    }

    #[test]
    fn another_cut_keeps_only_what_is_timed_from_the_start() {
        let kept = accept(
            &[
                range(SegmentKind::Intro, Some(60_000), Some(90_000)),
                range(SegmentKind::Credits, Some(1_300_000), None),
            ],
            &[SegmentKind::Preview],
            RUNTIME,
            Some(RUNTIME + 20 * 60_000),
        );
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].kind, SegmentKind::Intro);
    }

    #[test]
    fn invalid_overrunning_and_overlapping_ranges_go() {
        let kept = accept(
            &[
                range(SegmentKind::Intro, Some(90_000), Some(60_000)),
                range(SegmentKind::Intro, Some(60_000), Some(60_500)),
                range(SegmentKind::Recap, Some(0), Some(40_000)),
                range(SegmentKind::Recap, Some(20_000), Some(50_000)),
                range(
                    SegmentKind::Credits,
                    Some(1_390_000),
                    Some(RUNTIME + 10_000),
                ),
                range(SegmentKind::Preview, Some(0), Some(30_000)),
                range(SegmentKind::Intro, Some(0), Some(RUNTIME + 120_000)),
                range(SegmentKind::Intro, None, None),
            ],
            &[],
            RUNTIME,
            None,
        );
        let kinds: Vec<_> = kept
            .iter()
            .map(|s| (s.kind, s.start_ms, s.end_ms))
            .collect();
        assert_eq!(
            kinds,
            [
                (SegmentKind::Recap, 0, 40_000),
                (SegmentKind::Credits, 1_390_000, RUNTIME),
            ]
        );
    }

    #[test]
    fn absent_kinds_say_none_unless_something_was_kept() {
        let kept = accept(
            &[range(SegmentKind::Recap, Some(0), Some(30_000))],
            &[SegmentKind::Recap, SegmentKind::Preview],
            RUNTIME,
            None,
        );
        assert!(kept.contains(&Segment {
            kind: SegmentKind::Preview,
            source: SegmentSource::Remote,
            start_ms: 0,
            end_ms: 0,
        }));
        assert_eq!(
            kept.iter().filter(|s| s.kind == SegmentKind::Recap).count(),
            1
        );
    }
}
