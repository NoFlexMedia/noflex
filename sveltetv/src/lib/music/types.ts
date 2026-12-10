// SPDX-License-Identifier: AGPL-3.0-only
//
// What the music player works with, as the web's player names it
// (`web/src/lib/music/player.svelte.ts`): queues, what they're made from,
// and the radios and guest DJs that fill them.

import type { ResultOf } from "$lib/graphql/document.js";
import type { PLAY_QUEUE } from "$lib/graphql/documents.js";

export type QueueOrigin = "SOURCE" | "ADDED" | "AUTOPLAY" | "DJ";
export type RepeatMode = "OFF" | "ALL" | "ONE";
export type GuestDj = "FRIENDLY" | "DEEP_CUTS" | "ECLECTIC" | "TIME_MACHINE";
export type RadioKind = "LIBRARY" | "ARTIST" | "TRACK" | "ALBUM" | "MOOD" | "STYLE" | "GENRE" | "DECADE" | "LABEL" | "TIME_TRAVEL" | "MIX" | "DEEP_CUTS" | "RANDOM_ALBUM";

export interface RadioInput { kind: RadioKind; seed?: string | null; value?: string | null; seeds?: string[] | null }

/** What a queue is made from, or what's added to one: `PlayQueueSourceInput`. */
export type MusicSource =
  | { album: string }
  | { artist: string }
  | { playlist: string }
  | { works: string[] }
  | { radio: RadioInput }
  | { adventure: { from: string; to: string; steps?: number } }
  | { sage: string };

type QueueData = NonNullable<ResultOf<typeof PLAY_QUEUE>["playQueue"]>;
/** A track as a queue row draws it (`MusicTrackRow`). */
export type QueueTrack = NonNullable<QueueData["items"][number]["track"]>;

/**
 * One track in the queue (`PlayQueueEntry`); `track` is null once it can't be
 * seen. `hidden`: the listener hid it, so moving on passes over it.
 */
export interface QueueItem { itemId: number; index: number; origin: QueueOrigin; hidden?: boolean; track: QueueTrack | null }

export interface QueueInfo {
  id: string;
  title: string;
  shuffle: boolean;
  repeat: RepeatMode;
  autoplay: boolean;
  radio: boolean;
  dj: GuestDj | null;
  version: number;
  length: number;
}

export interface QueueSnapshot {
  info: QueueInfo;
  /** In play order. */
  items: QueueItem[];
  currentItemId: number | null;
  positionMs: number;
}

export interface StartOptions {
  /** The track to begin with, when it's in the source; shuffled, it plays first. */
  startWorkId?: string;
  shuffle?: boolean;
  /** What `music.preparing` names while it's lined up: the start track or the source's id unless said. */
  key?: string;
}

export const MUSIC_KINDS = ["TRACK", "ALBUM", "ARTIST"];
/** Whether a work plays through the music player rather than the video player. */
export const isMusic = (work: { kind?: string } | null | undefined): boolean => MUSIC_KINDS.indexOf(work?.kind ?? "") >= 0;

export const GUEST_DJS: readonly { value: GuestDj; label: string; detail: string }[] = [
  { value: "FRIENDLY", label: "Friendly", detail: "Crowd-pleasers like what’s playing" },
  { value: "DEEP_CUTS", label: "Deep cuts", detail: "Album tracks and B-sides of the same artists" },
  { value: "ECLECTIC", label: "Eclectic", detail: "Anything from the library, for a change of direction" },
  { value: "TIME_MACHINE", label: "Time machine", detail: "Music from the same few years" },
];
