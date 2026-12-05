// SPDX-License-Identifier: AGPL-3.0-only
//
// What every player agrees on about a session: how its route is named, how
// far a linear transcode can be seeked into, where the viewer can jump, and
// what the viewer's `playbackPreferences` hold.

import type { StreamingQuality } from "./quality";
import type { TrackPreferences } from "./tracks";

/** The viewer's `playbackPreferences`, as every client reads them. */
export interface PlaybackPreferences extends TrackPreferences { quality: StreamingQuality; autoplayNext: boolean }

/** What the server answers for a viewer who has set nothing. */
export const DEFAULT_PLAYBACK_PREFERENCES: PlaybackPreferences = { quality: "AUTO", autoplayNext: true, audioLanguages: [], subtitles: false, subtitleLanguages: [] };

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
