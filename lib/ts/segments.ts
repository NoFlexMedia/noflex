// SPDX-License-Identifier: AGPL-3.0-only
//
// What a player offers while an edition's recap, intro, credits or preview
// plays: to skip it, or to go on to what's next. Every client asks this, so
// they agree on when Up Next waits for a post-credits scene.
// `flutter/lib/features/player/segments.dart` ports it.

export type SegmentKind = "RECAP" | "INTRO" | "CREDITS" | "PREVIEW";

export interface Segment {
  kind: SegmentKind;
  startMs: number;
  endMs: number;
}

export type Offer =
  | { kind: "skip"; segment: Segment; label: string }
  /** The credits or a preview run to the end: play what's next. */
  | { kind: "next"; segment: Segment };

/** A segment's last moments aren't worth a button. */
export const SKIP_LEAD_MS = 1500;
/** A segment ending this close to the end runs to it: past it is black or a logo. */
const TAIL_MS = 3000;

const LABELS: Record<SegmentKind, string> = {
  RECAP: "Skip recap",
  INTRO: "Skip intro",
  CREDITS: "Skip credits",
  PREVIEW: "Skip preview",
};

/** Recaps and intros are skipped by themselves where a viewer asks; credits and previews never are. */
export function autoSkips(kind: SegmentKind): boolean {
  return kind === "RECAP" || kind === "INTRO";
}

/**
 * What to offer `atMs` into an edition `durationMs` long. Credits, or a
 * preview after them, that run to the end lead to the next episode, or to
 * nothing without one; credits a scene follows offer to skip to the scene.
 */
export function offerAt(segments: readonly Segment[] | null | undefined, atMs: number, durationMs: number, hasNext: boolean): Offer | null {
  const segment = segments?.find((s) => atMs >= s.startMs && atMs < s.endMs - SKIP_LEAD_MS)
    ?? segments?.find((s) => atMs >= s.startMs && atMs < s.endMs && runsToEnd(s, durationMs));
  if (!segment) return null;
  if ((segment.kind === "CREDITS" || segment.kind === "PREVIEW") && runsToEnd(segment, durationMs)) {
    return hasNext ? { kind: "next", segment } : null;
  }
  return { kind: "skip", segment, label: LABELS[segment.kind] };
}

function runsToEnd(segment: Segment, durationMs: number): boolean {
  return durationMs > 0 && segment.endMs >= durationMs - TAIL_MS;
}

/** What a viewer has a player do as each kind of segment starts (`PlaybackPreferences.skip`). */
export type SkipMode = "ASK" | "AUTO" | "NEVER";
export type SegmentSkip = Record<"recap" | "intro" | "credits" | "preview", SkipMode>;

/** What the server answers for a viewer who has set nothing. */
export const DEFAULT_SKIP: SegmentSkip = { recap: "ASK", intro: "ASK", credits: "ASK", preview: "ASK" };

const SKIP_KEY: Record<SegmentKind, keyof SegmentSkip> = { RECAP: "recap", INTRO: "intro", CREDITS: "credits", PREVIEW: "preview" };

/**
 * What to do with a skip offer under the viewer's modes: `"auto"` skips it
 * now, `"ask"` shows its button, null shows nothing. AUTO skips a segment
 * once per playthrough: a player remembers what it skipped (by its start)
 * and asks again for one seeked back into, which `skipped` says. Up Next
 * offers (credits running to the end) aren't skips, so they pass as `"ask"`.
 */
export function skipAction(offer: Offer | null, skip: SegmentSkip | null | undefined, skipped?: (segment: Segment) => boolean): "auto" | "ask" | null {
  if (!offer) return null;
  if (offer.kind === "next") return "ask";
  const mode = (skip ?? DEFAULT_SKIP)[SKIP_KEY[offer.segment.kind]];
  if (mode === "NEVER") return null;
  if (mode === "AUTO" && !skipped?.(offer.segment)) return "auto";
  return "ask";
}
