// SPDX-License-Identifier: AGPL-3.0-only
//
// Decks in a browser engine (webOS, Tizen, a browser), as the web plays music
// (`web/src/lib/music/engine.svelte.ts`): two `<audio>` elements through the
// shared Web Audio graph (`$music/output`). Tracks that join play as one
// MediaSource run (`$music/run`), placed sample-exactly from the delivery's
// delay and padding; a sweet fade starts the next track on the other deck on
// the AudioContext's clock, on equal-power curves (`$music/fades`). Without
// Media Source Extensions every track is a whole file on alternate decks,
// started as the last one ends: near-gapless, not sample-exact.

import type { Equalizer } from "$music/eq";
import { equalPower, handover as layOut, type TransitionPlan } from "$music/fades";
import { APPENDABLE, locate } from "$music/gapless";
import { Output, type Chain } from "$music/output";
import { MseRun } from "$music/run";
import { mediaSourceClass } from "$music/support";
import type { DeckEvent, Decks, DeckTrack, Delivery, NowPlaying } from "./decks.js";

interface Deck {
  chain: Chain;
  /** A gapless run, or null for a whole file (`file`). */
  run: MseRun | null;
  file: number | null;
  /** Where the deck's tracks start on its element's clock. */
  starts: Map<number, number>;
  /** Their lengths, s, where known. */
  lengths: Map<number, number>;
}

const bytesOf = (url: string) => async (signal: AbortSignal): Promise<ReadableStream<Uint8Array>> => {
  const response = await fetch(url, { signal });
  if (!response.ok || !response.body) throw new Error(`The track couldn’t be fetched (${response.status}).`);
  return response.body;
};

export class HtmlDecks implements Decks {
  #output: Output | null = null;
  #decks: [Deck, Deck] | null = null;
  #live: 0 | 1 = 0;
  #listener: (event: DeckEvent) => void = () => {};
  #current: number | null = null;
  #wanted = false;
  /** A deck change under way, whose pauses aren't the listener's. */
  #switching = false;
  /** A handover scheduled and not begun: its timer, the deck it fades out, and what begins it. */
  #pending: { timer: ReturnType<typeof setTimeout>; from: Deck; begin: () => void } | null = null;
  /** A handover begun: when the outgoing deck stops. */
  #finishing: ReturnType<typeof setTimeout> | null = null;
  #generation = 0;
  readonly #mse = !!mediaSourceClass();
  #sessionClaimed = false;
  #sessionShown = "";

  get outputRate(): number | null { return this.#output?.sampleRate ?? null; }

  on(listener: (event: DeckEvent) => void): void { this.#listener = listener; }

  joinable(delivery: Delivery): boolean { return this.#mse && APPENDABLE.has(delivery.container); }

  #ensure(): Output {
    if (this.#output) return this.#output;
    const output = new Output();
    this.#output = output;
    this.#decks = output.decks.map((chain): Deck => ({ chain, run: null, file: null, starts: new Map(), lengths: new Map() })) as [Deck, Deck];
    for (const deck of this.#decks) this.#wire(deck);
    return output;
  }

  #deck(): Deck { return this.#decks![this.#live]; }
  #spare(): Deck { return this.#decks![this.#live === 0 ? 1 : 0]; }

  #wire(target: Deck): void {
    const element = target.chain.element;
    const isLive = () => this.#decks?.[this.#live] === target;
    element.addEventListener("timeupdate", () => { if (isLive()) this.#tick(); });
    element.addEventListener("playing", () => { if (isLive()) this.#listener({ type: "playing" }); });
    element.addEventListener("waiting", () => { if (isLive() && this.#wanted) this.#listener({ type: "waiting" }); });
    element.addEventListener("pause", () => {
      // Paused by the system: follow it.
      if (isLive() && !element.ended && this.#wanted && !this.#switching) { this.#wanted = false; this.#listener({ type: "paused" }); }
    });
    element.addEventListener("ended", () => { if (isLive()) this.#ended(); });
    element.addEventListener("error", () => {
      if (isLive() && element.error) this.#listener({ type: "error", message: element.error.message || "The track couldn’t be played." });
    });
  }

  #clear(target: Deck): void {
    target.run?.dispose();
    target.run = null;
    target.file = null;
    target.starts.clear();
    target.lengths.clear();
    const element = target.chain.element;
    element.pause();
    if (element.getAttribute("src")) {
      element.removeAttribute("src");
      element.load();
    }
    target.chain.fade.gain.cancelScheduledValues(0);
    target.chain.fade.gain.value = 1;
  }

  #where(target: Deck): { key: number; offset: number; length: number } | null {
    const time = target.chain.element.currentTime;
    if (target.run) {
      const segments = target.run.segments;
      const index = locate(segments.map((segment) => segment.placement), time);
      const segment = segments[Math.max(0, index)];
      if (!segment) return null;
      const length = Number.isFinite(segment.placement.end) ? segment.placement.end - segment.placement.start : target.lengths.get(segment.key) ?? NaN;
      return { key: segment.key, offset: time - segment.placement.start, length };
    }
    if (target.file == null) return null;
    const duration = target.chain.element.duration;
    return { key: target.file, offset: time, length: Number.isFinite(duration) ? duration : target.lengths.get(target.file) ?? NaN };
  }

  #tick(): void {
    const at = this.#where(this.#deck());
    if (!at) return;
    if (at.key !== this.#current) {
      this.#current = at.key;
      this.#listener({ type: "advanced", key: at.key });
    }
    this.#listener({ type: "time", key: at.key, positionMs: Math.max(0, at.offset * 1000), durationMs: Number.isFinite(at.length) ? at.length * 1000 : 0 });
  }

  #cancelPending(): void {
    const pending = this.#pending;
    if (!pending) return;
    clearTimeout(pending.timer);
    const gain = pending.from.chain.fade.gain;
    gain.cancelScheduledValues(0);
    gain.value = 1;
    this.#pending = null;
    this.#switching = true;
    this.#clear(this.#spare());
    this.#switching = false;
  }

  #cancelHandover(): void {
    this.#cancelPending();
    if (this.#finishing) clearTimeout(this.#finishing);
    this.#finishing = null;
    this.#listener({ type: "fading", on: false });
  }

  #load(target: Deck, track: DeckTrack, skipS: number): void {
    const element = target.chain.element;
    target.lengths.set(track.key, track.knownS ?? NaN);
    if (this.joinable(track.delivery)) {
      const run = new MseRun(element, (error) => {
        if (target.run === run && this.#decks?.[this.#live] === target) this.#listener({ type: "error", message: error instanceof Error ? error.message : String(error) });
      });
      target.run = run;
      run.append(track.key, track.delivery, bytesOf(track.url), { knownS: track.knownS, skip: skipS });
    } else {
      target.file = track.key;
      element.src = track.url;
    }
    target.starts.set(track.key, 0);
  }

  async start(track: DeckTrack, offsetMs: number, play: boolean): Promise<void> {
    const output = this.#ensure();
    const generation = ++this.#generation;
    this.#cancelHandover();
    this.#switching = true;
    for (const each of this.#decks!) this.#clear(each);
    this.#switching = false;
    this.#current = track.key;
    this.#wanted = play;
    const target = this.#deck();
    this.#load(target, track, offsetMs / 1000);
    if (offsetMs) startAtOnceLoaded(target.chain.element, offsetMs / 1000);
    output.setLevel(target.chain, track.gainDb);
    output.setLimiter(track.limiter);
    // Not awaited: an element's play() settles only once sound starts, and a stalled
    // stream would hold up whoever started it; its events say how it goes.
    if (play && generation === this.#generation) void this.play();
  }

  append(next: DeckTrack): boolean {
    const live = this.#deck();
    const run = live.run;
    if (!run || !this.joinable(next.delivery) || !run.takes(next.delivery)) return false;
    const segment = run.append(next.key, next.delivery, bytesOf(next.url), { knownS: next.knownS });
    live.starts.set(next.key, segment.placement.start);
    live.lengths.set(next.key, next.knownS ?? NaN);
    // Its level takes over exactly at the join.
    const output = this.#output!;
    const into = segment.placement.start - live.chain.element.currentTime;
    output.setLevel(live.chain, next.gainDb, output.now + Math.max(0, into));
    if (next.limiter) output.setLimiter(true);
    return true;
  }

  async handover(next: DeckTrack, plan: TransitionPlan, positionMs: number): Promise<void> {
    const output = this.#ensure();
    const from = this.#deck();
    const to = this.#spare();
    const generation = this.#generation;
    this.#clear(to);
    this.#load(to, next, 0);
    const element = to.chain.element;
    if (plan.incomingStartMs) startAtOnceLoaded(element, plan.incomingStartMs / 1000);
    output.setLevel(to.chain, next.gainDb);
    const steps = layOut(plan, output.now, positionMs / 1000);
    const sweet = plan.mode === "SWEET";
    const fade = to.chain.fade.gain;
    fade.cancelScheduledValues(0);
    fade.value = steps.fadeIn ? 0 : 1;
    const msUntil = (at: number) => Math.max(0, (at - output.now) * 1000);
    if (steps.fadeOut) {
      const gain = from.chain.fade.gain;
      gain.cancelScheduledValues(steps.fadeOut.at);
      gain.setValueCurveAtTime(equalPower("out", steps.fadeOut.from), steps.fadeOut.at, steps.fadeOut.duration);
    }
    const begin = (): void => {
      if (generation !== this.#generation || this.#pending?.begin !== begin) return;
      clearTimeout(this.#pending.timer);
      this.#pending = null;
      if (Math.abs(element.currentTime - steps.incomingFrom) > 0.25) element.currentTime = steps.incomingFrom;
      if (steps.fadeIn) {
        const now = output.now;
        fade.cancelScheduledValues(now);
        fade.setValueCurveAtTime(equalPower("in", steps.fadeIn.from), now, steps.fadeIn.duration);
      }
      if (sweet) this.#listener({ type: "fading", on: true });
      if (next.limiter) output.setLimiter(true);
      this.#switching = true;
      this.#live = this.#live === 0 ? 1 : 0;
      this.#switching = false;
      if (this.#wanted) void this.play();
      this.#current = next.key;
      this.#listener({ type: "advanced", key: next.key });
      this.#finishing = setTimeout(() => {
        this.#finishing = null;
        if (generation !== this.#generation) return;
        this.#switching = true;
        this.#clear(from);
        this.#switching = false;
        this.#listener({ type: "fading", on: false });
      }, msUntil(steps.outgoingStopAt) + 50);
    };
    this.#pending = { timer: setTimeout(begin, msUntil(steps.incomingAt)), from, begin };
  }

  /** The live deck played to its end: a handover still waiting begins now rather than leave a gap. */
  #ended(): void {
    if (this.#pending) { this.#pending.begin(); return; }
    this.#wanted = false;
    this.#listener({ type: "ended" });
  }

  cancelAfter(key: number): void {
    const run = this.#decks ? this.#deck().run : null;
    const index = run ? run.segments.findIndex((segment) => segment.key === key) : -1;
    if (run && index >= 0 && index < run.segments.length - 1) void run.truncateAfter(key);
    this.#cancelPending();
  }

  async play(): Promise<boolean> {
    const output = this.#ensure();
    this.#wanted = true;
    await output.resume();
    try {
      await this.#deck().chain.element.play();
      // A crossfade paused halfway carries on together.
      if (this.#finishing) void this.#spare().chain.element.play().catch(() => {});
      return true;
    } catch {
      return false;
    }
  }

  pause(): void {
    this.#wanted = false;
    if (!this.#decks) return;
    for (const each of this.#decks) each.chain.element.pause();
    // A handover timed for a clock that stopped would begin early.
    this.#cancelPending();
    this.#listener({ type: "paused" });
  }

  seek(ms: number): boolean {
    if (!this.#decks || this.#current == null) return false;
    const live = this.#deck();
    this.#cancelPending();
    const time = (live.starts.get(this.#current) ?? 0) + ms / 1000;
    if (live.run && !live.run.buffered(time)) return false;
    live.chain.element.currentTime = time;
    return true;
  }

  setVolume(volume: number): void { this.#output?.setVolume(volume); }
  setEqualizer(eq: Equalizer): void { this.#output?.setEqualizer(eq); }
  spectrum(): AnalyserNode | null { return this.#output?.spectrum() ?? null; }
  releaseSpectrum(): void { this.#output?.releaseSpectrum(); }

  /**
   * The Media Session, where the engine has one (webOS's and Tizen's are
   * Chromium): what the system shows of the music, and its controls sent back
   * as commands. The remote's media keys reach the page as keys either way.
   */
  nowPlaying(state: NowPlaying | null): void {
    const session = typeof navigator === "undefined" ? undefined : navigator.mediaSession;
    if (!session) return;
    if (!this.#sessionClaimed) {
      this.#sessionClaimed = true;
      const send = (action: Extract<DeckEvent, { type: "command" }>["action"], positionMs?: number) => this.#listener({ type: "command", action, positionMs });
      const handlers: [MediaSessionAction, MediaSessionActionHandler][] = [
        ["play", () => send("play")],
        ["pause", () => send("pause")],
        ["stop", () => send("stop")],
        ["nexttrack", () => send("next")],
        ["previoustrack", () => send("previous")],
        ["seekto", (details) => send("seek", (details.seekTime ?? 0) * 1000)],
      ];
      for (const [action, handler] of handlers) {
        try { session.setActionHandler(action, handler); } catch { /* not offered here */ }
      }
    }
    try {
      if (!state) {
        session.metadata = null;
        session.playbackState = "none";
        return;
      }
      const shown = [state.title, state.artist, state.album, state.art].join("|");
      if (shown !== this.#sessionShown && typeof MediaMetadata !== "undefined") {
        this.#sessionShown = shown;
        session.metadata = new MediaMetadata({ title: state.title, artist: state.artist, album: state.album, artwork: state.art ? [{ src: state.art, sizes: "512x512" }] : [] });
      }
      session.playbackState = state.playing ? "playing" : "paused";
      const duration = state.durationMs / 1000;
      if (duration > 0) session.setPositionState?.({ duration, position: Math.min(duration, Math.max(0, state.positionMs / 1000)), playbackRate: 1 });
    } catch { /* an older engine's stricter checks */ }
  }

  setLevel(_key: number, gainDb: number, limiter: boolean): void {
    if (!this.#output || !this.#decks) return;
    this.#output.setLevel(this.#deck().chain, gainDb);
    this.#output.setLimiter(limiter);
  }

  stop(): void {
    this.#generation++;
    this.#wanted = false;
    this.#cancelHandover();
    this.#current = null;
    if (!this.#decks) return;
    this.#switching = true;
    for (const each of this.#decks) this.#clear(each);
    this.#switching = false;
  }
}

/**
 * Chrome forgets a position set on a MediaSource before its metadata is in,
 * and again one set while `loadedmetadata` is dispatched, so it's set just after.
 */
function startAtOnceLoaded(element: HTMLAudioElement, seconds: number): void {
  if (element.readyState >= HTMLMediaElement.HAVE_METADATA) { element.currentTime = seconds; return; }
  element.addEventListener("loadedmetadata", () => setTimeout(() => { element.currentTime = seconds; }), { once: true });
}
