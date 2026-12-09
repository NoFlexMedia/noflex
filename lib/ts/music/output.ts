// SPDX-License-Identifier: AGPL-3.0-only
//
// The Web Audio graph music plays through. Two decks, each an `<audio>`
// element's source through its own fade and leveling gains, meet on a bus,
// then the equalizer's preamp and ten peaking filters, a limiter that only
// engages when a raised peak needs it, and the volume:
//
//   deck A ─ fade ─ level ─┐
//                          ├─ bus ─ preamp ─ 31 Hz … 16 kHz ─ limiter ─ trim ─ volume ─ out
//   deck B ─ fade ─ level ─┘                                            └─ spectrum, while drawn
//
// Everything on it moves on the context's clock, so fades and leveling steps
// land where they're scheduled rather than when a timer fires.

import { bandSetup, preampOf, type Equalizer } from "./eq";
import { CEILING_DB, dbToGain } from "./leveling";

/** One deck's way into the graph. */
export interface Chain {
  element: HTMLAudioElement;
  fade: GainNode;
  level: GainNode;
}

/** Limiting at the ceiling: hard knee, steep ratio, quick to catch a peak. */
const LIMIT = { threshold: CEILING_DB, knee: 0, ratio: 20, attack: 0.001, release: 0.12 };
/** Steps of gain slide over this long, so nothing clicks. */
const GLIDE_S = 0.03;

/**
 * The gain the Web Audio spec's compressor adds back on its own (its makeup
 * gain, from how much it squeezes a full-scale signal), in dB, so the trim
 * after it can take it away again and engaging the limiter never makes
 * anything louder.
 */
export function makeupDb(threshold: number, ratio: number): number {
  const fullScale = threshold + (0 - threshold) / ratio;
  return -0.6 * fullScale;
}

export class Output {
  readonly context: AudioContext;
  readonly decks: [Chain, Chain];
  #bus: GainNode;
  #preamp: GainNode;
  #bands: BiquadFilterNode[];
  #limiter: DynamicsCompressorNode;
  #trim: GainNode;
  #volume: GainNode;
  #limiting = false;
  #spectrum: AnalyserNode | null = null;
  #watchers = 0;

  constructor() {
    // "playback" trades latency nobody hears in music for fewer wakeups.
    this.context = new AudioContext({ latencyHint: "playback" });
    const context = this.context;
    this.#bus = context.createGain();
    this.#preamp = context.createGain();
    this.#bands = bandSetup({ enabled: false, preampDb: 0, gains: [] }).map((band) => {
      const filter = context.createBiquadFilter();
      filter.type = band.type;
      filter.frequency.value = band.frequency;
      filter.Q.value = band.Q;
      filter.gain.value = 0;
      return filter;
    });
    this.#limiter = context.createDynamicsCompressor();
    this.#trim = context.createGain();
    this.#volume = context.createGain();
    this.#bypassLimiter();
    let node: AudioNode = this.#bus;
    for (const next of [this.#preamp, ...this.#bands, this.#limiter, this.#trim, this.#volume]) {
      node.connect(next);
      node = next;
    }
    node.connect(context.destination);
    this.decks = [this.#chain(), this.#chain()];
  }

  #chain(): Chain {
    const element = new Audio();
    element.preload = "auto";
    // Safari's ManagedMediaSource plays only with AirPlay's own path turned off.
    element.disableRemotePlayback = true;
    element.crossOrigin = "anonymous";
    const source = this.context.createMediaElementSource(element);
    const fade = this.context.createGain();
    const level = this.context.createGain();
    source.connect(fade).connect(level).connect(this.#bus);
    return { element, fade, level };
  }

  /** The rate the browser mixes everything at, which every track is resampled to. */
  get sampleRate(): number { return this.context.sampleRate; }
  get now(): number { return this.context.currentTime; }

  /** Start the clock; it waits for a tap until the page has been used. */
  resume(): Promise<void> {
    return this.context.state === "running" ? Promise.resolve() : this.context.resume().catch(() => {});
  }

  get running(): boolean { return this.context.state === "running"; }

  setEqualizer(eq: Equalizer): void {
    const now = this.context.currentTime;
    bandSetup(eq).forEach((band, index) => this.#bands[index]!.gain.setTargetAtTime(band.gain, now, GLIDE_S));
    this.#preamp.gain.setTargetAtTime(dbToGain(preampOf(eq)), now, GLIDE_S);
  }

  /** Hold peaks under the ceiling, or pass everything through untouched. */
  setLimiter(on: boolean): void {
    if (on === this.#limiting) return;
    this.#limiting = on;
    if (!on) { this.#bypassLimiter(); return; }
    const limiter = this.#limiter;
    limiter.threshold.value = LIMIT.threshold;
    limiter.knee.value = LIMIT.knee;
    limiter.ratio.value = LIMIT.ratio;
    limiter.attack.value = LIMIT.attack;
    limiter.release.value = LIMIT.release;
    this.#trim.gain.value = dbToGain(-makeupDb(LIMIT.threshold, LIMIT.ratio));
  }

  get limiting(): boolean { return this.#limiting; }

  #bypassLimiter(): void {
    // Ratio 1 compresses nothing, and with nothing squeezed the spec adds no makeup gain.
    this.#limiter.threshold.value = 0;
    this.#limiter.ratio.value = 1;
    this.#limiter.knee.value = 0;
    this.#trim.gain.value = 1;
  }

  setVolume(volume: number): void {
    // Perceived loudness follows the square, so the slider's middle sounds like the middle.
    const value = Math.min(1, Math.max(0, volume));
    this.#volume.gain.setTargetAtTime(value * value, this.context.currentTime, GLIDE_S);
  }

  /**
   * What's heard, after the equalizer and before the volume, for drawing its
   * spectrum. It's tapped only while someone holds it: each `spectrum()`
   * wants a `releaseSpectrum()` once it's no longer drawn.
   */
  spectrum(): AnalyserNode {
    if (!this.#spectrum) {
      this.#spectrum = this.context.createAnalyser();
      this.#spectrum.fftSize = 4096;
      this.#spectrum.smoothingTimeConstant = 0.78;
      this.#spectrum.minDecibels = -96;
      this.#spectrum.maxDecibels = -12;
    }
    if (this.#watchers++ === 0) this.#trim.connect(this.#spectrum);
    return this.#spectrum;
  }

  releaseSpectrum(): void {
    if (!this.#spectrum || this.#watchers === 0) return;
    if (--this.#watchers === 0) this.#trim.disconnect(this.#spectrum);
  }

  /** A deck's leveling gain, from context time `at` (now when left out). */
  setLevel(chain: Chain, db: number, at?: number): void {
    const param = chain.level.gain;
    const when = Math.max(this.context.currentTime, at ?? 0);
    param.cancelScheduledValues(when);
    param.setTargetAtTime(dbToGain(db), when, at ? 0.005 : GLIDE_S);
  }
}
