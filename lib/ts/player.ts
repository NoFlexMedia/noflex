// SPDX-License-Identifier: AGPL-3.0-only
//
// What every player agrees on about a session: how its route is named, how
// far a linear transcode can be seeked into, where the viewer can jump, what a
// run of skips adds up to, and what the viewer's `playbackPreferences` hold.

import { timecode } from "./format";
import type { StreamingQuality } from "./quality";
import type { SegmentSkip } from "./segments";
import type { TrackPreferences } from "./tracks";

/**
 * The viewer's `playbackPreferences`, as every client reads them. A client
 * that doesn't ask for `skip` offers every skip, as `DEFAULT_SKIP` does.
 */
export interface PlaybackPreferences extends TrackPreferences { quality: StreamingQuality; autoplayNext: boolean; skip?: SegmentSkip; audiobookSpeed?: number; dialogueBoost?: boolean }

/** What the server answers for a viewer who has set nothing. */
export const DEFAULT_PLAYBACK_PREFERENCES: PlaybackPreferences = { quality: "AUTO", autoplayNext: true, audioLanguages: [], subtitles: false, subtitleLanguages: [], audiobookSpeed: 1, dialogueBoost: false };

/** A session's `decision.plan` as viewers read it. */
export const PLAN_LABELS: Record<string, string> = { DIRECT_PLAY: "Direct play", REMUX: "Direct stream (remux)", TRANSCODE_AUDIO: "Transcoding audio", TRANSCODE_VIDEO: "Transcoding video", TRANSCODE: "Transcoding" };

/**
 * Seconds past what a linear transcode (copied video) has produced that a seek
 * still waits for, rather than opening a new session there.
 */
export const TRANSCODE_REACH = 30;

const SCENES = 12;
const SHORTEST_SCENE_MS = 30_000;

export interface Stop { positionMs: number; title?: string | null }

/**
 * Where the player can jump: the file's chapters, or where it has none, evenly
 * spaced scenes wherever trickplay can show what's there.
 */
export function chapterStops(chapters: Stop[] | null | undefined, hasTrickplay: boolean, runtimeMs: number | null | undefined): Stop[] {
  if (chapters?.length) return chapters;
  if (!hasTrickplay || !runtimeMs) return [];
  const spacing = Math.max(SHORTEST_SCENE_MS, runtimeMs / SCENES);
  const stops: Stop[] = [];
  for (let at = 0; at < runtimeMs - spacing / 2; at += spacing) stops.push({ positionMs: Math.round(at), title: null });
  return stops.length > 1 ? stops : [];
}

/**
 * How long the seek bubble holds a run of skips after the last one. A skip
 * within it adds to the run; after it, the bubble settles and the next skip
 * starts a run of its own.
 */
export const SKIP_RUN_MS = 1200;

/** A run of skips: the seconds asked for so far, and when the last came (ms). */
export interface SkipRun { total: number; at: number }

/**
 * Folds a skip of `seconds` at `now` into `run`. Every step pressed counts,
 * even one a seek clamps at either end, so the total is what the viewer asked for.
 */
export function skipRun(run: SkipRun | null, seconds: number, now: number): SkipRun {
  return run && now - run.at < SKIP_RUN_MS ? { total: run.total + seconds, at: now } : { total: seconds, at: now };
}

/** A run's total as the bubble shows it: "+10", "−1:30" (U+2212), "0". */
export function skipLabel(total: number): string {
  if (!total) return "0";
  const size = Math.abs(total);
  return (total > 0 ? "+" : "−") + (size >= 60 ? timecode(size * 1000) : String(size));
}

/** The seek bubble's current phase and label, empty when idle. */
export interface SeekBubbleState { phase: "idle" | "holding" | "settling"; label: string }

/** Counts skips and publishes the hold and settle phases using the renderer's settle duration. */
export function createSeekBubble(update: (state: SeekBubbleState) => void, settleMs: () => number): { add(seconds: number): void; reset(): void } {
  let run: SkipRun | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function reset() {
    clearTimeout(timer);
    timer = undefined;
    run = null;
    update({ phase: "idle", label: "" });
  }

  return {
    add(seconds) {
      clearTimeout(timer);
      run = skipRun(run, seconds, performance.now());
      const label = skipLabel(run.total);
      timer = setTimeout(() => {
        run = null;
        const duration = settleMs();
        if (duration > 0) {
          timer = setTimeout(reset, duration);
          update({ phase: "settling", label });
        } else reset();
      }, SKIP_RUN_MS);
      update({ phase: "holding", label });
    },
    reset,
  };
}

/**
 * How far a held seek key moves the scrub head: a step every tick, growing
 * the longer it's held. Short holds stay fine enough to land a minute or two
 * away; only a long one races through a film. `[heldMs, seconds]`: from
 * `heldMs` on, each tick moves `seconds`.
 */
export const HELD_SEEK_STAGES: readonly (readonly [number, number])[] = [[0, 10], [1500, 15], [3000, 30], [4500, 60], [6000, 120], [7500, 240]];

/**
 * A held key moves once per tick, however fast the remote repeats: Android TV
 * repeats every 50 ms, others far slower, and stepping per repeat would make
 * the pace the remote's.
 */
export const HELD_SEEK_TICK_MS = 250;

/** At most this many ticks catch up at once, so a stalled frame doesn't leap. */
const HELD_SEEK_CATCH_UP = 2;

/**
 * Tracks one held seek key. Each key-down at `now` (ms) answers the signed
 * seconds to move: `tap` for a fresh press, then the held pace for its
 * repeats (often 0, between ticks). Turning around starts a new hold.
 */
export function createHeldSeek(): (direction: 1 | -1, repeat: boolean, now: number, tap: number) => number {
  let hold: { direction: number; since: number; last: number } | null = null;
  return (direction, repeat, now, tap) => {
    if (!repeat || !hold || hold.direction !== direction) {
      // A repeat with no press before it (a WebView that dropped the first key-down) moves at once.
      hold = { direction, since: now, last: repeat ? now - HELD_SEEK_TICK_MS : now };
      if (!repeat) return direction * tap;
    }
    const ticks = Math.min(HELD_SEEK_CATCH_UP, Math.floor((now - hold.last) / HELD_SEEK_TICK_MS));
    if (ticks <= 0) return 0;
    hold.last = ticks === HELD_SEEK_CATCH_UP ? now : hold.last + ticks * HELD_SEEK_TICK_MS;
    const held = now - hold.since;
    let step = 0;
    for (const [from, seconds] of HELD_SEEK_STAGES) if (held >= from) step = seconds;
    return direction * step * ticks;
  };
}

/** Where a player draws text subtitles. Each device keeps its own. */
export type SubtitlePlace = "below" | "picture" | "screen";

export const SUBTITLE_PLACES: Record<SubtitlePlace, string> = { below: "Below the picture", picture: "On the picture", screen: "Bottom of the screen" };

export function subtitlePlace(value: unknown): SubtitlePlace {
  return value === "picture" || value === "screen" ? value : "below";
}

/** Heights a player measures for `subtitleBottom`, all in its own units. */
export interface SubtitleRoom {
  /** The player's height. */
  screen: number;
  /** The picture's height, centered in it. */
  picture: number;
  /** The subtitle block's height. */
  text: number;
  /** A one-line subtitle's height, and a two-line one's. */
  line: number;
  pair: number;
  /** The least the block may sit above the screen's bottom edge. */
  floor: number;
}

/**
 * How far above the screen's bottom edge a subtitle's bottom sits. One edge
 * holds still from cue to cue, chosen once for the layout rather than per cue,
 * so text never hops as lines come and go. Below the picture hangs subtitles
 * from the picture's lower edge when two lines fit in the bar a wide film
 * leaves. Where they don't, the bottom line holds where a single line sits
 * under the picture, and a second line rises over it, as subtitles have
 * always done.
 */
export function subtitleBottom(place: SubtitlePlace, { screen, picture, text, line, pair, floor }: SubtitleRoom): number {
  const bar = Math.max(0, (screen - picture) / 2);
  if (place === "screen") return floor;
  if (place === "picture") return Math.max(floor, bar + picture * 0.05);
  const under = bar - picture * 0.02;
  if (under - pair >= floor) return Math.max(floor, under - text);
  return Math.max(floor, under - line);
}

/** How far one press of Earlier or Later shifts a subtitle track. */
export const SUBTITLE_STEP_MS = 100;

/** The furthest a subtitle track can be shifted either way, as the server allows. */
export const SUBTITLE_SHIFT_LIMIT_MS = 600_000;

/** `ms` held within the server's limit and on the step's grid. */
export function clampSubtitleShift(ms: number): number {
  const stepped = Math.round(ms / SUBTITLE_STEP_MS) * SUBTITLE_STEP_MS;
  return Math.max(-SUBTITLE_SHIFT_LIMIT_MS, Math.min(SUBTITLE_SHIFT_LIMIT_MS, stepped)) || 0;
}

/** A subtitle shift as the timing row reads it: later is positive. */
export function subtitleTiming(ms: number): string {
  const shift = clampSubtitleShift(ms);
  if (shift === 0) return "In sync";
  const tenths = Math.round(Math.abs(shift) / 100);
  const minutes = Math.floor(tenths / 600);
  const seconds = (tenths % 600) / 10;
  const amount = minutes ? `${minutes}:${seconds.toFixed(1).padStart(4, "0")}` : `${seconds.toFixed(1)} s`;
  return `${amount} ${shift > 0 ? "later" : "earlier"}`;
}
