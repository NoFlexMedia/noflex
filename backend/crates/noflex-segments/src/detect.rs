// SPDX-License-Identifier: AGPL-3.0-only
//
// An episode's intro and credits, from the audio it shares with neighbouring
// episodes: the head of each for intros, the tail for credits.

use crate::{audio::AudioPrint, consensus::agree};

/// A recurring segment, in milliseconds into the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detection {
    pub start_ms: i64,
    /// Exclusive.
    pub end_ms: i64,
    /// Neighbours that share it.
    pub support: usize,
    /// Neighbours compared.
    pub compared: usize,
}

/// Shortest recurring stretch taken for an intro or credits. Shorter ones
/// are network idents and stock stings as often as not.
const MIN_SECS: f64 = 12.0;
/// Longest intro believed; past this a shared stretch is something else,
/// like a two-parter's shared footage.
const MAX_INTRO_MS: i64 = 200_000;
/// A segment this close to the file's start or end runs to it: what's beyond
/// is black, silence or a logo, never something to watch.
const EDGE_MS: i64 = 3_000;

/// The intro of the episode whose head window is `head`, from its
/// neighbours' head windows. Both windows start at the file's start.
pub fn intro(head: &AudioPrint, neighbours: &[&AudioPrint]) -> Option<Detection> {
    let found = recurring(head, neighbours, 0)?;
    let start_ms = if found.start_ms <= EDGE_MS {
        0
    } else {
        found.start_ms
    };
    (found.end_ms - start_ms <= MAX_INTRO_MS).then_some(Detection { start_ms, ..found })
}

/// The credits of the episode whose tail window is `tail`, starting
/// `tail_start_ms` into a file `runtime_ms` long, from its neighbours' tail
/// windows. Credits ending near the end run to it; ending earlier, they're
/// followed by a scene or a preview.
pub fn credits(
    tail: &AudioPrint,
    tail_start_ms: i64,
    runtime_ms: i64,
    neighbours: &[&AudioPrint],
) -> Option<Detection> {
    let found = recurring(tail, neighbours, tail_start_ms)?;
    let end_ms = if runtime_ms - found.end_ms <= EDGE_MS {
        runtime_ms
    } else {
        found.end_ms
    };
    Some(Detection { end_ms, ..found })
}

fn recurring(window: &AudioPrint, neighbours: &[&AudioPrint], offset_ms: i64) -> Option<Detection> {
    let runs: Vec<_> = neighbours.iter().map(|n| window.shared(n)).collect();
    let agreed = agree(&runs, AudioPrint::frames_in(MIN_SECS))?;
    Some(Detection {
        start_ms: offset_ms + AudioPrint::frame_ms(agreed.start),
        end_ms: offset_ms + AudioPrint::frame_ms(agreed.end),
        support: agreed.support,
        compared: agreed.compared,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{degrade, noise};

    fn secs(s: f64) -> usize {
        AudioPrint::frames_in(s)
    }

    /// An episode window: `before` of its own audio, the shared `segment`
    /// re-encoded, then `after` of its own.
    fn episode(seed: u64, before: f64, segment: &[u32], after: f64) -> AudioPrint {
        AudioPrint::from_frames(
            [
                noise(seed, secs(before)),
                degrade(segment, seed),
                noise(seed + 100, secs(after)),
            ]
            .concat(),
        )
    }

    #[test]
    fn an_intro_a_moment_in_starts_at_zero_and_one_after_a_cold_open_doesnt() {
        let theme = noise(7, secs(45.0));
        let neighbours: Vec<AudioPrint> = (1..=4).map(|s| episode(s, 2.0, &theme, 600.0)).collect();
        let neighbours: Vec<&AudioPrint> = neighbours.iter().collect();

        let found = intro(&episode(9, 2.0, &theme, 600.0), &neighbours).unwrap();
        assert_eq!(found.start_ms, 0);
        assert!((found.end_ms - 47_000).abs() < 500, "{found:?}");
        assert_eq!((found.support, found.compared), (4, 4));

        let cold_open = intro(&episode(9, 240.0, &theme, 400.0), &neighbours).unwrap();
        assert!((cold_open.start_ms - 240_000).abs() < 500, "{cold_open:?}");
    }

    #[test]
    fn a_shared_stretch_longer_than_any_intro_is_not_one() {
        let recap = noise(7, secs(260.0));
        let neighbours: Vec<AudioPrint> =
            (1..=3).map(|s| episode(s, 10.0, &recap, 300.0)).collect();
        let neighbours: Vec<&AudioPrint> = neighbours.iter().collect();
        assert_eq!(intro(&episode(9, 10.0, &recap, 300.0), &neighbours), None);
    }

    #[test]
    fn credits_near_the_end_run_to_it_and_earlier_ones_dont() {
        let theme = noise(7, secs(40.0));
        let tail = |seed, after| episode(seed, 600.0, &theme, after);
        let neighbours: Vec<AudioPrint> = (1..=3).map(|s| tail(s, 1.0)).collect();
        let neighbours: Vec<&AudioPrint> = neighbours.iter().collect();
        // The window starts 1000 s into a 1641 s file.
        let window_ms = 1_000_000;

        let found = credits(&tail(9, 1.0), window_ms, 1_641_000, &neighbours).unwrap();
        assert!((found.start_ms - 1_600_000).abs() < 500, "{found:?}");
        assert_eq!(found.end_ms, 1_641_000);

        let stinger = credits(&tail(9, 60.0), window_ms, 1_700_000, &neighbours).unwrap();
        assert!((stinger.end_ms - 1_640_000).abs() < 500, "{stinger:?}");
    }
}
