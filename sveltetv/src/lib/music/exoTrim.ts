// SPDX-License-Identifier: AGPL-3.0-only
//
// How many samples ExoPlayer should cut from each end of a track so its real
// audio meets the next track's in a gapless run, from the delivery's word.
// The host sets them as the track's encoder delay and padding, which Media3's
// trimming acts on; null leaves what Media3 read from the file itself.

import type { Samples } from "$music/gapless";

/** `padding` -1 keeps the padding Media3 read, plus `paddingMore`. */
export interface Trim { delay: number; padding: number; paddingMore?: number }

/**
 * The MP3 decoder's own delay, which the server counts in a track's delay
 * (and Media3 assumes) but Android's decoder (`c2.android.mp3.decoder`)
 * doesn't put out: decoded untrimmed on the emulator, a split tone's real
 * audio starts right after the LAME header's 576 and runs to its padding.
 * Media3's own trim left 529 quiet samples at each join and cut the last 529
 * of each track, so the window moves 529 earlier at both ends.
 */
export const MP3_DECODER_DELAY = 529;

/**
 * The delay and padding ExoPlayer trims for `delivery`. The server counts
 * from the first packet: Opus pre-skip, AAC priming, an MP3's delay and its
 * decoder's 529. Where Media3's decoder or extractor already drops part of
 * that, only the rest is asked for. Measured by joining a continuous tone
 * across tracks and reading what ExoPlayer output (hosts/android/AGENTS.md).
 */
export function exoTrim(delivery: Pick<Samples, "container" | "codec" | "encoderDelaySamples" | "paddingSamples">): Trim | null {
  // -1 leaves what Media3 read from the file: a padding the server doesn't know.
  const padding = delivery.paddingSamples == null ? -1 : Math.max(0, delivery.paddingSamples);
  const delay = Math.max(0, delivery.encoderDelaySamples);
  switch (delivery.container) {
    // Lossless files hold only their real samples.
    case "FLAC":
    case "WAV":
      return null;
    case "MP3":
      return padding < 0
        ? { delay: Math.max(0, delay - MP3_DECODER_DELAY), padding: -1, paddingMore: MP3_DECODER_DELAY }
        : { delay: Math.max(0, delay - MP3_DECODER_DELAY), padding: padding + MP3_DECODER_DELAY };
    // The Opus decoder drops the pre-skip the header names; Media3 only cuts what's asked.
    case "OGG":
      return delivery.codec === "OPUS" ? { delay: 0, padding } : { delay, padding };
    default:
      return { delay, padding };
  }
}
