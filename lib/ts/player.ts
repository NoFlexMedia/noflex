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
