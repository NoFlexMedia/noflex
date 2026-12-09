// SPDX-License-Identifier: AGPL-3.0-only
//
// Where each track's real samples sit on a gapless run's clock. A run is one
// MediaSource playing consecutive tracks back to back: each is appended at the
// run's running end with `timestampOffset`, its samples starting early by its
// encoder delay, and the append window cuts that delay and the padding, so
// one track's last real sample meets the next one's first. Pure, so the node
// tests hold the arithmetic.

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
 * Samples a browser's MSE path plays of a track before its first real one,
 * beyond the delivery's `encoderDelaySamples`; negative where it drops more.
 * A lossy fMP4 is rewritten as it's appended (`fmp4.ts`) so its decoder
 * emits every sample and the delay counts them all; this is what's left.
 * Measured by joining a continuous 10 Hz + 441 Hz tone across tracks of
 * uneven lengths and fitting its phase either side of each join, in what the
 * deck renders: Chrome 158 joins FLAC, Opus and AAC in fMP4 exactly, and a
 * bare MP3 (`audio/mpeg`) once its decoder's lag, which the delay counts and
 * Chrome has already dropped, is taken off: 529 samples, for the first track
 * of a run as for the rest. Firefox 161 joins FLAC exactly and Opus, AAC and
 * MP3 (in fMP4) within a sample either way, varying by join and not by where
 * in a sample the append window falls. Safari is unmeasured.
 */
export function lateSamples(engine: string, container: string): number {
  if (engine === "chromium" && container === "MP3") return -529;
  return 0;
}

/** Whether a delivery's fMP4 is rewritten as it's appended, so its decoder emits whole frames (`fmp4.ts`). Lossless frames are exact as written. */
export const rewritten = (track: Pick<Samples, "container" | "codec">): boolean => track.container === "FMP4" && track.codec !== "FLAC" && track.codec !== "ALAC";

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
  const delay = (track.encoderDelaySamples + late) / rate;
  const length = track.durationSamples != null && track.durationSamples > 0 ? track.durationSamples / rate : knownS != null && knownS > 0 ? knownS : Infinity;
  return { timestampOffset: at - delay, appendWindowStart: at, appendWindowEnd: at + length, start: at, end: at + length };
}

/**
 * Where an open-ended track ends once its bytes are all appended and the
 * buffer reaches `bufferedEnd`: less its padding, which every container
 * leaves in once it's appended. A known end stays as it was.
 */
export function settle(placement: Placement, track: Samples, bufferedEnd: number): Placement {
  if (Number.isFinite(placement.end)) return placement;
  const rate = track.sampleRate > 0 ? track.sampleRate : 48_000;
  const padding = (track.paddingSamples ?? 0) / rate;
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
