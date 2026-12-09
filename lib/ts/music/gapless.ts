// SPDX-License-Identifier: AGPL-3.0-only
//
// Where each track's real samples sit on a gapless run's clock. A run is one
// MediaSource playing consecutive tracks back to back: each is appended at the
// run's running end with `timestampOffset`, and the append window cuts its
// encoder delay and padding, so one track's last real sample meets the next
// one's first. Pure, so the node tests hold the arithmetic.

/** What `AudioDelivery` says of a track's samples. */
export interface Samples {
  container: string;
  codec: string;
  sampleRate: number;
  channels: number;
  encoderDelaySamples: number;
  paddingSamples: number | null;
  durationSamples: number | null;
}

/** A track's place on a run's clock, in seconds. */
export interface Placement {
  /** `SourceBuffer.timestampOffset` for the track's appends. */
  timestampOffset: number;
  appendWindowStart: number;
  /** Infinity until the track's length is known. */
  appendWindowEnd: number;
  /** Its first real sample. */
  start: number;
  /** Just past its last real sample; Infinity until its length is known. */
  end: number;
}

/**
 * Whether the container itself drops the encoder delay. An fMP4's edit list
 * starts its media time past the priming, and an Opus header's pre-skip is
 * the decoder's to drop, so MSE parsers hand over real samples only; an MP3's
 * LAME header and bare AAC frames carry nothing a parser acts on.
 */
export function containerTrimsDelay(container: string): boolean {
  return container === "FMP4";
}

/**
 * Samples a browser's MSE path plays of a track before its first real one,
 * beyond what `encoderDelaySamples` (as the container leaves it) accounts
 * for, when the track is appended after another in the same SourceBuffer;
 * negative where it drops more. Measured by joining a continuous 10 Hz tone
 * across tracks. Chrome 158: an appended MP3 (`audio/mpeg`) starts 529
 * samples in (its decoder's lag, which the delay counts, is already gone),
 * and Opus in fMP4 loses its pre-skip twice, to the edit list and the
 * decoder; AAC's edit list and FLAC are exact. Firefox 161 joins FLAC
 * exactly but the lossy codecs by amounts that don't follow from their
 * delays (an MP3 in fMP4 lands 25 ms late, and trimming its delay lands it
 * 25 ms early), so there, as anywhere else, the server's word stands.
 */
export function lateSamples(engine: string, container: string, codec: string, encoderDelaySamples: number): number {
  if (engine === "chromium") {
    if (container === "MP3") return -529;
    if (container === "FMP4" && codec === "OPUS") return -encoderDelaySamples;
  }
  return 0;
}

/** The containers a SourceBuffer takes. Whole-file FLAC, Ogg and M4A aren't appendable. */
export const APPENDABLE = new Set(["FMP4", "MP3", "ADTS"]);

/** The MIME type a delivery is appended or played as; null for a pair nothing names. */
export function mimeType(container: string, codec: string): string | null {
  // MP3 in MP4 is `mp3` to Firefox, the one browser that appends it there.
  const mp4 = { FLAC: "fLaC", OPUS: "opus", AAC: "mp4a.40.2", MP3: "mp3", ALAC: "alac" }[codec];
  switch (container) {
    case "FMP4":
    case "M4A": return mp4 ? `audio/mp4; codecs="${mp4}"` : null;
    case "MP3": return "audio/mpeg";
    case "ADTS": return "audio/aac";
    case "FLAC": return "audio/flac";
    case "OGG": return codec === "FLAC" ? 'audio/ogg; codecs="flac"' : `audio/ogg; codecs="${codec.toLowerCase()}"`;
    case "MATROSKA": return `audio/webm; codecs="${codec.toLowerCase()}"`;
    case "WAV": return "audio/wav";
    default: return null;
  }
}

/**
 * Place a track whose first real sample plays at `at` on the run's clock.
 * Without `durationSamples` the length is `knownS` (the measured length, say)
 * or open until the track's bytes are all in (`settle`). `late` corrects
 * the delivery's delay for what the browser does (`lateSamples`).
 */
export function place(track: Samples, at: number, knownS: number | null = null, late = 0): Placement {
  const rate = track.sampleRate > 0 ? track.sampleRate : 48_000;
  const delay = ((containerTrimsDelay(track.container) ? 0 : track.encoderDelaySamples) + late) / rate;
  const length = track.durationSamples != null && track.durationSamples > 0 ? track.durationSamples / rate : knownS != null && knownS > 0 ? knownS : Infinity;
  return { timestampOffset: at - delay, appendWindowStart: at, appendWindowEnd: at + length, start: at, end: at + length };
}

/**
 * Where an open-ended track ends once its bytes are all appended and the
 * buffer reaches `bufferedEnd`: less the padding where the container left it
 * in. A known end stays as it was.
 */
export function settle(placement: Placement, track: Samples, bufferedEnd: number): Placement {
  if (Number.isFinite(placement.end)) return placement;
  const rate = track.sampleRate > 0 ? track.sampleRate : 48_000;
  const padding = containerTrimsDelay(track.container) ? 0 : (track.paddingSamples ?? 0) / rate;
  const end = Math.max(placement.start, bufferedEnd - padding);
  return { ...placement, end, appendWindowEnd: end };
}

/**
 * Whether `next` can follow `previous` in the same SourceBuffer: the same
 * type, or another where the browser can switch a buffer's type in place.
 * Sample rate and channels may change between init segments.
 */
export function joins(previous: Samples, next: Samples, canChangeType: boolean): boolean {
  if (!APPENDABLE.has(next.container)) return false;
  return mimeType(previous.container, previous.codec) === mimeType(next.container, next.codec) || canChangeType;
}

/** Which placement holds run time `t`, by index; -1 before the first, the last past the end. */
export function locate(placements: readonly Placement[], t: number): number {
  for (let index = placements.length - 1; index >= 0; index--) {
    if (t >= placements[index]!.start - 1e-6) return index;
  }
  return -1;
}
