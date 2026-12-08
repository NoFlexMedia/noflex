// SPDX-License-Identifier: AGPL-3.0-only
//
// Detecting an edition's recap, intro and credits. Everything here is pure:
// callers decode the media and store the results.

pub mod align;
pub mod audio;
pub mod chapters;
pub mod consensus;
pub mod detect;
pub mod remote;
pub mod video;

use noflex_core::Segment;

/// What an edition shows: for each kind, every segment from the most trusted
/// source that found one ([`noflex_core::SegmentSource`]'s order), in order
/// of start. A segment from 0 to 0 says its source found none of its kind,
/// which hides what less trusted sources found.
pub fn shown(found: impl IntoIterator<Item = Segment>) -> Vec<Segment> {
    let mut found: Vec<Segment> = found.into_iter().collect();
    let trusted = |kind| {
        found
            .iter()
            .filter(|s| s.kind == kind)
            .map(|s| s.source)
            .min()
    };
    let best: Vec<_> = found
        .iter()
        .map(|s| trusted(s.kind) == Some(s.source))
        .collect();
    let mut best = best.into_iter();
    found.retain(|s| best.next().unwrap_or(false) && s.end_ms > 0);
    found.sort_by_key(|s| (s.start_ms, s.kind));
    found
}

#[cfg(test)]
mod tests {
    use noflex_core::{SegmentKind, SegmentSource};

    use super::*;

    #[test]
    fn each_kind_shows_its_most_trusted_source() {
        let segment = |kind, source, start_ms| Segment {
            kind,
            source,
            start_ms,
            end_ms: start_ms + 30_000,
        };
        let shown = shown([
            segment(SegmentKind::Credits, SegmentSource::Video, 1_250_000),
            segment(SegmentKind::Intro, SegmentSource::Audio, 61_000),
            segment(SegmentKind::Credits, SegmentSource::Audio, 1_260_000),
            segment(SegmentKind::Intro, SegmentSource::Manual, 60_000),
            segment(SegmentKind::Credits, SegmentSource::Audio, 1_200_000),
            segment(SegmentKind::Intro, SegmentSource::Chapter, 62_000),
            segment(SegmentKind::Recap, SegmentSource::Audio, 0),
            Segment {
                end_ms: 0,
                ..segment(SegmentKind::Recap, SegmentSource::Manual, 0)
            },
        ]);
        // Credits split by a mid-credits scene show as both their parts;
        // an administrator saying there's no recap hides the one found.
        assert_eq!(
            shown,
            [
                segment(SegmentKind::Intro, SegmentSource::Manual, 60_000),
                segment(SegmentKind::Credits, SegmentSource::Audio, 1_200_000),
                segment(SegmentKind::Credits, SegmentSource::Audio, 1_260_000),
            ]
        );
    }
}

#[cfg(test)]
mod testing {
    /// A deterministic stand-in for a fingerprint of unrelated audio.
    pub(crate) fn noise(seed: u64, len: usize) -> Vec<u32> {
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

    /// A second encode of `frames`: half the frames come through bit-exact,
    /// the rest with one to five bits flipped. Two such copies share about a
    /// quarter of their frames exactly, and differ by about three bits a frame,
    /// as two episodes' Chromaprints of one theme do.
    pub(crate) fn degrade(frames: &[u32], seed: u64) -> Vec<u32> {
        let draws = noise(seed, frames.len());
        frames
            .iter()
            .zip(draws)
            .map(|(&frame, draw)| {
                if draw & 1 == 0 {
                    return frame;
                }
                let flips = 1 + (draw >> 1) % 5;
                (0..flips).fold(frame, |f, k| f ^ (1 << ((draw >> (4 + 5 * k)) % 32)))
            })
            .collect()
    }
}
