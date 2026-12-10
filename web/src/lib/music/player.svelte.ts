// SPDX-License-Identifier: AGPL-3.0-only
//
// The music player, as pages see it: what's playing and what's queued, and
// every way to start, steer and fill the queue. Pages import only this; the
// engine behind it (sessions, the gapless runs, fades, leveling, the queue's
// server copy) is `engine.svelte.ts`.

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

/**
 * One track in the queue (`PlayQueueEntry`); `track` is a `MusicTrackRow`, null
 * once it can't be seen. `hidden`: the listener hid it, so moving on passes over it.
 */
export interface QueueItem { itemId: number; index: number; origin: QueueOrigin; hidden?: boolean; track: any }

export interface QueueInfo {
  id: string | null;
  title: string;
  source: unknown;
  shuffle: boolean;
  repeat: RepeatMode;
  autoplay: boolean;
  radio: boolean;
  dj: GuestDj | null;
  version: number;
  length: number;
}

export interface StartOptions {
  /** The track to begin with, when it's in the source; shuffled, it plays first. */
  startWorkId?: string;
  startIndex?: number;
  shuffle?: boolean;
  /** What `music.preparing` names while it's lined up, for a busy control: the start track or the source's id unless said. */
  key?: string;
}

export const MUSIC_KINDS = ["TRACK", "ALBUM", "ARTIST"];
/** Whether a work plays through the music player rather than the video player. */
export const isMusic = (work: any): boolean => MUSIC_KINDS.includes(work?.kind);

export {
  music,
  playMusic,
  playWork,
  playLocal,
  enqueue,
  startRadio,
  resumeQueue,
  playItem,
  toggle,
  resume,
  pause,
  next,
  previous,
  seek,
  setVolume,
  spectrum,
  releaseSpectrum,
  setShuffle,
  cycleRepeat,
  setAutoplay,
  setDj,
  removeItems,
  moveItem,
  clearUpcoming,
  clearSource,
  setSleep,
  stopMusic,
  applySettings,
  moveTo,
  bringHere,
  followRemote,
  deviceState,
  loadQueue,
  markHidden,
} from "./engine.svelte.js";
