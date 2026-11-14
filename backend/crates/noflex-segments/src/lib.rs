// SPDX-License-Identifier: AGPL-3.0-only
//
// Detecting an edition's recap, intro and credits. Everything here is pure:
// callers decode the media and store the results.

pub mod align;
pub mod audio;
pub mod consensus;
pub mod detect;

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
