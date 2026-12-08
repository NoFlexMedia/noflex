// SPDX-License-Identifier: AGPL-3.0-only

/**
 * How the storage saver makes a video's copy, in words: what Account →
 * Photos offers and Administration → Photos allows. The Flutter app's
 * `video_encoding.dart` says the same.
 */

export type VideoEncoding = "AV1_HARDWARE" | "AV1_SOFTWARE" | "H264_HARDWARE" | "H264_SOFTWARE" | "ORIGINAL";
export type VideoEffort = "QUICK" | "BALANCED" | "THOROUGH";

export type EncodingInfo = {
  /** What it is, short: "AV1 · graphics card". */
  title: string;
  /** One line on why to pick it. `hardware` names the GPU it runs on. */
  hint: (hardware?: string | null) => string;
  /** Space saved and speed, out of 4; null for keeping originals. */
  saves: number | null;
  speed: number | null;
};

export const ENCODINGS: Record<VideoEncoding, EncodingInfo> = {
  AV1_HARDWARE: {
    title: "AV1 · graphics card",
    hint: (hardware) => `Small copies, made quickly${hardware ? ` on ${hardware}` : ""}.`,
    saves: 3,
    speed: 4,
  },
  AV1_SOFTWARE: {
    title: "AV1 · processor",
    hint: () => "The smallest copies. Slow: a long 4K video can take hours.",
    saves: 4,
    speed: 1,
  },
  H264_HARDWARE: {
    title: "H.264 · graphics card",
    hint: (hardware) => `Plays on anything, made quickly${hardware ? ` on ${hardware}` : ""}. Shrinks only large files from older cameras.`,
    saves: 1,
    speed: 4,
  },
  H264_SOFTWARE: {
    title: "H.264 · processor",
    hint: () => "Plays on anything, with the processor’s smaller copies. Shrinks only large files from older cameras.",
    saves: 2,
    speed: 2,
  },
  ORIGINAL: {
    title: "Keep originals",
    hint: () => "Videos stay exactly as uploaded and take their full size.",
    saves: null,
    speed: null,
  },
};

export const EFFORTS: { value: VideoEffort; label: string }[] = [
  { value: "QUICK", label: "Quick" },
  { value: "BALANCED", label: "Balanced" },
  { value: "THOROUGH", label: "Thorough" },
];

/** What an effort costs and saves, against Balanced. */
export function effortHint(encoding: VideoEncoding, effort: VideoEffort): string {
  const av1 = encoding === "AV1_SOFTWARE";
  if (effort === "QUICK") return av1 ? "About twice as fast; copies about a tenth larger." : "About twice as fast; copies a little larger.";
  if (effort === "THOROUGH") return av1 ? "Copies about 7% smaller, for half again the time." : "Copies a little smaller, for about three times the time.";
  return "The usual trade-off between time and size.";
}

/** The efforts up to `most`, in order. */
export function effortsUpTo(most: VideoEffort) {
  return EFFORTS.slice(0, EFFORTS.findIndex((e) => e.value === most) + 1);
}

/** Which videos get a copy at all under `encoding`; null when none do. */
export function whichVideos(encoding: VideoEncoding): string | null {
  if (encoding === "ORIGINAL") return null;
  if (encoding.startsWith("AV1"))
    return "HEVC, which many browsers can’t play, and older formats are converted whenever the copy is smaller. H.264 and VP9 are copied only when that saves a third, which most phone videos don’t.";
  return "Only older formats (MJPEG, MPEG-2, DV) and generously recorded H.264 are re-encoded. HEVC, VP9, AV1 and HDR videos keep their originals, which an H.264 copy would make larger or flatten.";
}
