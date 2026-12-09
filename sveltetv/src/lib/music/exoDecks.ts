// SPDX-License-Identifier: AGPL-3.0-only
//
// Decks on Android: two of Media3's ExoPlayer in the host (hosts/android,
// MusicPlayer.java), driven through `NoFlexHost.music*` and heard through
// `window.noflexMusic`. A gapless run is one player's playlist, each track
// trimmed to its real samples as the delivery says (`exoTrim`); a sweet fade
// starts the next track on the other player and crosses their volumes on the
// server's plan. Leveling, the equalizer and the limiter are the host's own
// audio processor, so a gain above 0 dB is possible; the volume is the
// listener's alone. The host also keeps a Media3 MediaSession, so the
// remote's media keys and Google TV's now playing reach the queue.

import type { AudioFormatSupport } from "$music/delivery";
import { bandSetup, preampOf, type Equalizer } from "$music/eq";
import type { TransitionPlan } from "$music/fades";
import { CEILING_DB } from "$music/leveling";
import type { DeckEvent, Decks, DeckTrack, Delivery, NowPlaying } from "./decks.js";
import { exoTrim } from "./exoTrim.js";

/** What ExoPlayer plays as a whole file, preferred first: lossless stays lossless, lossy goes as Opus. */
export const EXO_FORMATS: AudioFormatSupport[] = [
  { container: "FLAC", codecs: ["FLAC"] },
  { container: "OGG", codecs: ["OPUS", "VORBIS", "FLAC"] },
  { container: "MP3", codecs: ["MP3"] },
  { container: "M4A", codecs: ["AAC"] },
  { container: "WAV", codecs: ["PCM"] },
];

const native = (): any => (globalThis as any).NoFlexHost;

interface HostMessage {
  type: "time" | "playing" | "paused" | "waiting" | "advanced" | "ended" | "fading" | "error" | "command";
  key?: number;
  position?: number;
  duration?: number;
  on?: boolean;
  message?: string;
  action?: "play" | "pause" | "next" | "previous" | "stop" | "seek";
  outputRate?: number;
}

/** A track as the host takes it. */
function hostTrack(track: DeckTrack) {
  const trim = exoTrim(track.delivery);
  return {
    key: track.key,
    url: track.url,
    container: track.delivery.container,
    codec: track.delivery.codec,
    sampleRate: track.delivery.sampleRate,
    trimDelay: trim?.delay ?? -1,
    trimPadding: trim?.padding ?? -1,
    trimPaddingMore: trim?.paddingMore ?? 0,
    gainDb: track.gainDb,
    limiter: track.limiter,
  };
}

export class ExoDecks implements Decks {
  #listener: (event: DeckEvent) => void = () => {};
  #outputRate: number | null = null;

  constructor() {
    (globalThis as any).noflexMusic = (message: HostMessage) => this.#receive(message);
    native().musicLimiterCeiling?.(CEILING_DB);
  }

  get outputRate(): number | null { return this.#outputRate; }

  on(listener: (event: DeckEvent) => void): void { this.#listener = listener; }

  #receive(message: HostMessage): void {
    if (message.outputRate) this.#outputRate = message.outputRate;
    switch (message.type) {
      case "time":
        this.#listener({ type: "time", key: message.key ?? -1, positionMs: message.position ?? 0, durationMs: message.duration ?? 0 });
        break;
      case "advanced": this.#listener({ type: "advanced", key: message.key ?? -1 }); break;
      case "fading": this.#listener({ type: "fading", on: !!message.on }); break;
      case "error": this.#listener({ type: "error", message: message.message ?? "This track couldn’t be played." }); break;
      case "command": if (message.action) this.#listener({ type: "command", action: message.action, positionMs: message.position }); break;
      default: this.#listener({ type: message.type }); break;
    }
  }

  // Everything plays through ExoPlayer's own extractors, which take every format offered.
  joinable(_delivery: Delivery): boolean { return true; }

  async start(track: DeckTrack, offsetMs: number, play: boolean): Promise<void> {
    native().musicStart(JSON.stringify({ ...hostTrack(track), offsetMs: Math.round(offsetMs), play }));
  }

  append(next: DeckTrack): boolean {
    return !!native().musicAppend(JSON.stringify(hostTrack(next)));
  }

  async handover(next: DeckTrack, plan: TransitionPlan, _positionMs: number): Promise<void> {
    native().musicHandover(JSON.stringify({ ...hostTrack(next), plan }));
  }

  cancelAfter(key: number): void { native().musicCancelAfter(key); }

  async play(): Promise<boolean> { native().musicPlay(); return true; }
  pause(): void { native().musicPause(); }
  seek(ms: number): boolean { native().musicSeek(Math.round(ms)); return true; }
  setVolume(volume: number): void { native().musicVolume(volume); }

  setEqualizer(eq: Equalizer): void {
    native().musicEqualizer(JSON.stringify({ preampDb: preampOf(eq), bands: bandSetup(eq).map((band) => ({ frequency: band.frequency, q: band.Q, gainDb: band.gain })) }));
  }

  setLevel(key: number, gainDb: number, limiter: boolean): void { native().musicLevel(key, gainDb, limiter); }
  stop(): void { native().musicStop(); }
  nowPlaying(state: NowPlaying | null): void { native().musicNowPlaying(state ? JSON.stringify(state) : null); }
}
