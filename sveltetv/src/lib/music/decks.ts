// SPDX-License-Identifier: AGPL-3.0-only
//
// What plays the sound. The engine (`engine.svelte.ts`) works through the
// queue, lines tracks up and decides how each hands over; a `Decks` carries
// that out on two decks: tracks that join gaplessly play back to back on one,
// and a sweet fade (or a track that can't join) starts on the other. Android
// plays through the host's ExoPlayer (`exoDecks.ts`); webOS, Tizen and a
// browser through a MediaSource run and Web Audio (`htmlDecks.ts`).

import { formatsFor, type AudioFormatSupport, type Delivered } from "$music/delivery";
import type { Equalizer } from "$music/eq";
import type { TransitionPlan } from "$music/fades";
import type { Samples } from "$music/gapless";
import { probeSupport } from "$music/support";

export const useExo = __TARGET__ === "android" && !!(globalThis as any).NoFlexHost?.musicStart;

const EXO_FORMATS: AudioFormatSupport[] = [
  { container: "FLAC", codecs: ["FLAC"] },
  { container: "OGG", codecs: ["OPUS", "VORBIS", "FLAC"] },
  { container: "MP3", codecs: ["MP3"] },
  { container: "M4A", codecs: ["AAC"] },
  { container: "WAV", codecs: ["PCM"] },
];

/** What a session asks for, available to Settings without starting the decks. */
export const musicFormats = (): AudioFormatSupport[] => useExo ? EXO_FORMATS : formatsFor(probeSupport());

export type Delivery = Delivered & Samples;

/** A track ready for a deck: where its sound is, what it is, and its leveling. */
export interface DeckTrack {
  /** Its queue item. */
  key: number;
  url: string;
  delivery: Delivery;
  /** Its length as the library knows it, s, for a delivery that doesn't say. */
  knownS: number | null;
  /** The leveling gain, dB. */
  gainDb: number;
  /** Whether a raised peak needs the limiter. */
  limiter: boolean;
}

export type DeckEvent =
  /** Where the live deck is, in its track. */
  | { type: "time"; key: number; positionMs: number; durationMs: number }
  | { type: "playing" }
  | { type: "paused" }
  | { type: "waiting" }
  /** The live deck moved on to `key`: a gapless join, or a handover begun. */
  | { type: "advanced"; key: number }
  /** The last track lined up played to its end. */
  | { type: "ended" }
  | { type: "fading"; on: boolean }
  | { type: "error"; message: string }
  /** The system's controls (the remote's media keys, Google TV's now playing). */
  | { type: "command"; action: "play" | "pause" | "next" | "previous" | "stop" | "seek"; positionMs?: number };

/** What the system's now-playing shows. */
export interface NowPlaying {
  title: string;
  artist: string;
  album: string;
  art: string | null;
  durationMs: number;
  positionMs: number;
  playing: boolean;
  hasNext: boolean;
  hasPrevious: boolean;
}

export interface Decks {
  /** What the output mixes at, where it says. */
  readonly outputRate: number | null;
  /** Whether a gapless run can take this delivery here. */
  joinable(delivery: Delivery): boolean;
  /** Play `track` alone from `offsetMs`, dropping everything else. */
  start(track: DeckTrack, offsetMs: number, play: boolean): Promise<void>;
  /** Join `next` gaplessly after what the live deck plays; false when it can't. */
  append(next: DeckTrack): boolean;
  /**
   * Start `next` on the other deck as `plan` says, the live track `positionMs`
   * into its own time; a PLAIN plan starts it as the live track ends.
   */
  handover(next: DeckTrack, plan: TransitionPlan, positionMs: number): Promise<void>;
  /** Drop whatever is lined up after `key`, appended or handed over. */
  cancelAfter(key: number): void;
  play(): Promise<boolean>;
  pause(): void;
  /** Move within the live track; false when the track must start again there. */
  seek(ms: number): boolean;
  setVolume(volume: number): void;
  setEqualizer(eq: Equalizer): void;
  /** The live track's leveling, from now. */
  setLevel(key: number, gainDb: number, limiter: boolean): void;
  /** Stop and empty both decks. */
  stop(): void;
  /** What the system's now-playing shows; null clears it. */
  nowPlaying?(state: NowPlaying | null): void;
  /** What's heard, for drawing its spectrum, where it's cheap to measure; release each with `releaseSpectrum`. */
  spectrum?(): AnalyserNode | null;
  releaseSpectrum?(): void;
  on(listener: (event: DeckEvent) => void): void;
}
