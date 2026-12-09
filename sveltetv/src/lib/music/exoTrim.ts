// SPDX-License-Identifier: AGPL-3.0-only
//
// How many samples ExoPlayer should cut from each end of a track so its real
// audio meets the next track's in a gapless run, from the delivery's word.
// The host sets them as the track's encoder delay and padding, which Media3's
// trimming acts on; null leaves what Media3 read from the file itself.

import type { Samples } from "$music/gapless";

export interface Trim { delay: number; padding: number }

/**
 * The delay and padding ExoPlayer trims for `delivery`. The server counts
 * from the first packet: Opus pre-skip, AAC priming, an MP3's delay and its
 * decoder's 529. Where Media3's decoder or extractor already drops part of
 * that, only the rest is asked for. Measured by joining a continuous tone
 * across tracks and reading what ExoPlayer output (hosts/android/AGENTS.md).
 */
export function exoTrim(delivery: Pick<Samples, "container" | "codec" | "encoderDelaySamples" | "paddingSamples">): Trim | null {
  const padding = Math.max(0, delivery.paddingSamples ?? 0);
  const delay = Math.max(0, delivery.encoderDelaySamples);
  switch (delivery.container) {
    // Lossless files hold only their real samples.
    case "FLAC":
    case "WAV":
      return null;
    default:
      return { delay, padding };
  }
}
