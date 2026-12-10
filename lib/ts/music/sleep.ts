// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's sleep timer: a few minutes' choices or the end of the playing track,
// the last stretch faded out, then a pause. Books keep their own (longer
// presets, chapters, +5 min) in `listening.ts`; a running timer reads as its
// `countdownLabel`.

/** The minutes music's timer offers, beside Off and End of track. */
export const MUSIC_SLEEP_MINUTES: readonly number[] = [15, 30, 45, 60];
/** Music fades over a shorter stretch than a book: a track's own ending is rarely longer. */
export const MUSIC_SLEEP_FADE_MS = 10_000;
/** How often a running timer looks at the clock: often enough for the fade to step smoothly. */
export const MUSIC_SLEEP_TICK_MS = 250;

/** A timer runs out at `endsAt` (held back while paused), or as queue item `itemId` ends. */
export type MusicSleep = { kind: "minutes"; minutes: number; endsAt: number } | { kind: "track"; itemId: number };
export type MusicSleepChoice = { minutes: number } | "track";

/** The volume, 0 to 1, with `leftMs` to go: full until the fade, then down to silence. */
export const musicSleepVolume = (leftMs: number): number => Math.min(1, Math.max(0, leftMs / MUSIC_SLEEP_FADE_MS));

/** "15 min", "1 h". */
export const sleepChoiceLabel = (minutes: number): string => (minutes % 60 === 0 ? `${minutes / 60} h` : `${minutes} min`);

/** What the engine tells the timer, and what the timer has it do. */
export interface SleepHost {
  /** Whether music is playing here now. */
  playing(): boolean;
  /** The queue item playing and how long it has left, ms; null with nothing playing. */
  track(): { itemId: number; leftMs: number } | null;
  /** Scale the volume by `gain` (0 to 1) without touching the listener's own setting. */
  fade(gain: number): void;
  /** Time's up: pause, and say so. */
  expire(): void;
  /** The timer started, moved or stopped. */
  changed(sleep: MusicSleep | null): void;
}

/**
 * One running sleep timer. A minutes timer stands still while nothing plays,
 * so a pause never eats into it; an end-of-track timer follows the item it
 * was set on, and runs out at once if the queue has moved past it.
 */
export class SleepTimer {
  #host: SleepHost;
  #now: () => number;
  #timer: ReturnType<typeof setInterval> | null = null;
  #last = 0;
  sleep: MusicSleep | null = null;

  constructor(host: SleepHost, now: () => number = Date.now) {
    this.#host = host;
    this.#now = now;
  }

  /** Start a timer (replacing any), or stop it with null. */
  set(choice: MusicSleepChoice | null): void {
    this.#stop();
    const now = this.#now();
    if (choice === "track") {
      const track = this.#host.track();
      this.sleep = track ? { kind: "track", itemId: track.itemId } : null;
    } else if (choice) {
      this.sleep = { kind: "minutes", minutes: choice.minutes, endsAt: now + choice.minutes * 60_000 };
    } else {
      this.sleep = null;
    }
    this.#host.fade(1);
    this.#host.changed(this.sleep);
    if (!this.sleep) return;
    this.#last = now;
    this.#timer = setInterval(() => this.tick(), MUSIC_SLEEP_TICK_MS);
  }

  /** How long until the timer runs out, ms; null without one. */
  leftMs(): number | null {
    const sleep = this.sleep;
    if (!sleep) return null;
    if (sleep.kind === "minutes") return Math.max(0, sleep.endsAt - this.#now());
    const track = this.#host.track();
    return track?.itemId === sleep.itemId ? Math.max(0, track.leftMs) : 0;
  }

  /** Look at the clock: hold a paused timer, fade, or run out. Called on an interval while one runs. */
  tick(): void {
    const sleep = this.sleep;
    if (!sleep) return;
    const now = this.#now();
    const since = now - this.#last;
    this.#last = now;
    if (!this.#host.playing()) {
      if (sleep.kind === "minutes") {
        this.sleep = { ...sleep, endsAt: sleep.endsAt + since };
        this.#host.changed(this.sleep);
      }
      return;
    }
    const left = this.leftMs() ?? 0;
    // A track's end is caught a tick early, so the next track never starts under the pause.
    if (left > (sleep.kind === "track" ? MUSIC_SLEEP_TICK_MS : 0)) { this.#host.fade(musicSleepVolume(left)); return; }
    this.#stop();
    this.sleep = null;
    this.#host.expire();
    this.#host.fade(1);
    this.#host.changed(null);
  }

  #stop(): void {
    if (this.#timer) clearInterval(this.#timer);
    this.#timer = null;
  }
}
