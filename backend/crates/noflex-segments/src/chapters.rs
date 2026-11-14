// SPDX-License-Identifier: AGPL-3.0-only
//
// Segments a file's chapter titles name ("Previously On", "Opening", "OP",
// "End Credits", "Next Time"). Read whenever an edition's segments are, so
// they follow its chapters without being stored.

use noflex_core::{Segment, SegmentKind, SegmentSource};

/// How long a titled chapter is taken to run when it's the last one, so no
/// next chapter bounds it. Credits run to the end instead.
const FALLBACK_LEN_MS: i64 = 90_000;

/// Matched anywhere in the lowercased title, in this order, so "Opening
/// Credits" is an intro. A cold open or a prologue is the episode itself, so
/// neither is here.
const KEYWORDS: &[(SegmentKind, &[&str])] = &[
    (SegmentKind::Recap, &["previously", "recap"]),
    (
        SegmentKind::Intro,
        &["intro", "opening", "title sequence", "main title"],
    ),
    (
        SegmentKind::Preview,
        &["preview", "next episode", "next time", "next week"],
    ),
    (SegmentKind::Credits, &["credits", "ending", "outro"]),
];

/// The anime conventions "OP" and "ED" ("OP 2", "ED1"), matched as whole
/// words, as substrings hit "stop" and "edit".
const ABBREVIATIONS: &[(SegmentKind, &str)] =
    &[(SegmentKind::Intro, "op"), (SegmentKind::Credits, "ed")];

/// One segment per kind some chapter's title names: the first such chapter,
/// running to the next chapter. A trailing one runs 90 s, or to the end for
/// credits, within `runtime_ms` when that's known. `chapters` are
/// `(start_ms, title)` in order; empty or out-of-runtime segments are dropped.
pub fn from_chapters<'a>(
    chapters: impl IntoIterator<Item = (i64, Option<&'a str>)>,
    runtime_ms: Option<i64>,
) -> Vec<Segment> {
    let chapters: Vec<(i64, Option<String>)> = chapters
        .into_iter()
        .map(|(start, title)| (start, title.map(str::to_lowercase)))
        .collect();
    let mut segments: Vec<Segment> = Vec::new();
    for (i, (start_ms, title)) in chapters.iter().enumerate() {
        let Some(kind) = title.as_deref().and_then(kind_named) else {
            continue;
        };
        if segments.iter().any(|s| s.kind == kind) {
            continue;
        }
        let end_ms = match (chapters.get(i + 1), runtime_ms) {
            (Some((next, _)), _) => *next,
            (None, Some(runtime)) if kind == SegmentKind::Credits => runtime,
            (None, runtime) => {
                let guess = start_ms.saturating_add(FALLBACK_LEN_MS);
                runtime.map_or(guess, |runtime| guess.min(runtime))
            }
        };
        let within = runtime_ms.is_none_or(|runtime| end_ms <= runtime);
        if end_ms > *start_ms && within {
            segments.push(Segment {
                kind,
                source: SegmentSource::Chapter,
                start_ms: *start_ms,
                end_ms,
            });
        }
    }
    segments
}

fn kind_named(lower: &str) -> Option<SegmentKind> {
    KEYWORDS
        .iter()
        .find(|(_, words)| words.iter().any(|w| lower.contains(w)))
        .map(|(kind, _)| *kind)
        .or_else(|| {
            let words: Vec<&str> = lower
                .split(|c: char| !c.is_alphanumeric())
                .map(|w| w.trim_end_matches(|c: char| c.is_ascii_digit()))
                .collect();
            ABBREVIATIONS
                .iter()
                .find(|(_, abbreviation)| words.contains(abbreviation))
                .map(|(kind, _)| *kind)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn segments(chapters: &[(i64, &str)], runtime: Option<i64>) -> Vec<(SegmentKind, i64, i64)> {
        from_chapters(chapters.iter().map(|&(s, t)| (s, Some(t))), runtime)
            .into_iter()
            .map(|s| (s.kind, s.start_ms, s.end_ms))
            .collect()
    }

    #[test]
    fn titled_chapters_run_to_the_next_one() {
        let chapters = [
            (0, "Previously On"),
            (40_000, "Opening Credits"),
            (125_000, "Episode"),
            (1_300_000, "End Credits"),
            (1_360_000, "Next Time"),
        ];
        assert_eq!(
            segments(&chapters, Some(1_400_000)),
            [
                (SegmentKind::Recap, 0, 40_000),
                (SegmentKind::Intro, 40_000, 125_000),
                (SegmentKind::Credits, 1_300_000, 1_360_000),
                (SegmentKind::Preview, 1_360_000, 1_400_000),
            ]
        );
    }

    #[test]
    fn anime_abbreviations_match_as_words_only() {
        let chapters = [
            (0, "Avant"),
            (90_000, "OP"),
            (180_000, "Part A"),
            (1_300_000, "ED1"),
            (1_390_000, "Stop"),
        ];
        assert_eq!(
            segments(&chapters, Some(1_420_000)),
            [
                (SegmentKind::Intro, 90_000, 180_000),
                (SegmentKind::Credits, 1_300_000, 1_390_000)
            ]
        );
        assert!(segments(&[(0, "Tropical Operation"), (90_000, "Edit")], None).is_empty());
    }

    #[test]
    fn a_cold_open_or_prologue_is_the_episode() {
        assert!(
            segments(
                &[(0, "Cold Open"), (90_000, "Prologue"), (200_000, "Act One")],
                None
            )
            .is_empty()
        );
    }

    #[test]
    fn trailing_chapters_run_ninety_seconds_or_credits_to_the_end() {
        assert_eq!(
            segments(&[(10_000, "Chapter 1"), (100_000, "Intro")], Some(600_000)),
            [(SegmentKind::Intro, 100_000, 190_000)]
        );
        assert_eq!(
            segments(&[(0, "Chapter 1"), (540_000, "Credits")], Some(600_000)),
            [(SegmentKind::Credits, 540_000, 600_000)]
        );
        assert_eq!(
            segments(&[(0, "Chapter 1"), (2_000_000, "Credits")], Some(1_300_000)),
            []
        );
    }
}
