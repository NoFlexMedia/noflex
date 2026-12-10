// SPDX-License-Identifier: AGPL-3.0-only
//
// A gapless run: one MediaSource on one deck's element, playing consecutive
// tracks back to back. Each track's bytes are appended as they arrive at its
// placement on the run's clock (`gapless.ts`), so the decoder never stops
// between tracks and the append window cuts each to its real samples. A lossy
// fMP4 goes through `fmp4.ts` on its way in, so its decoder emits every
// sample and the window alone does the cutting.
//
// A SourceBuffer holds little (Chrome keeps about 12 MB of audio), so bytes go
// in only some way ahead of the playhead, what's played is evicted behind it,
// and a full buffer waits for the music to move on.

import { wholeFrames } from "./fmp4";
import { joins, lateSamples, mimeType, place, rewritten, settle, type Placement, type Samples } from "./gapless";
import { canChangeType, engine, isManaged, mediaSourceClass } from "./support";

/** Where a track's bytes come from: a fetch, or bytes fetched ahead. */
export type Bytes = (signal: AbortSignal) => Promise<ReadableStream<Uint8Array>>;

export interface Segment {
  /** The queue item it plays. */
  key: number;
  samples: Samples;
  placement: Placement;
  bytes: Bytes;
  /** All its bytes are in. */
  loaded: boolean;
}

/** How far ahead of the playhead bytes go in. */
const AHEAD_S = 45;
/** How much already played stays, for a small seek back. */
const BEHIND_S = 10;

const idle = (buffer: SourceBuffer): Promise<void> => (buffer.updating ? new Promise((resolve) => buffer.addEventListener("updateend", () => resolve(), { once: true })) : Promise.resolve());

export class MseRun {
  readonly element: HTMLAudioElement;
  readonly segments: Segment[] = [];
  #source: MediaSource;
  #url = "";
  #buffer: SourceBuffer | null = null;
  #type = "";
  #opened: Promise<void>;
  #abort = new AbortController();
  #feeding = false;
  #finished = false;
  #disposed = false;
  #onError: (error: unknown) => void;
  /** Wakes a feeder waiting for the playhead to move. */
  #wake: (() => void) | null = null;

  constructor(element: HTMLAudioElement, onError: (error: unknown) => void) {
    this.element = element;
    this.#onError = onError;
    const Source = mediaSourceClass();
    if (!Source) throw new Error("This browser has no Media Source Extensions");
    this.#source = new Source();
    this.#opened = new Promise((resolve) => this.#source.addEventListener("sourceopen", () => resolve(), { once: true }));
    if (isManaged()) {
      // Safari's managed source is attached as an object, and may drop what it likes.
      (element as unknown as { srcObject: unknown }).srcObject = this.#source;
      this.#source.addEventListener("bufferedchange" as never, () => this.#nudge());
    } else {
      this.#url = URL.createObjectURL(this.#source);
      element.src = this.#url;
    }
    element.addEventListener("timeupdate", this.#nudge);
    element.addEventListener("seeking", this.#nudge);
  }

  #nudge = (): void => {
    const wake = this.#wake;
    this.#wake = null;
    wake?.();
  };

  /** Where the run's last track ends: where the next one goes. */
  get end(): number {
    const last = this.segments.at(-1);
    return last ? last.placement.end : 0;
  }

  /** Whether `samples` can follow what's queued in this buffer. */
  takes(samples: Samples): boolean {
    const last = this.segments.at(-1);
    return !last || joins(last.samples, samples, canChangeType());
  }

  /**
   * Queue a track after the others: at `at` on the run's clock (the run's end
   * by default), starting `skip` seconds into it. `knownS` stands in for its
   * length where the delivery doesn't say.
   */
  append(key: number, samples: Samples, bytes: Bytes, options: { knownS?: number | null; skip?: number } = {}): Segment {
    const at = this.segments.length ? this.end : 0;
    const placement = place(samples, at, options.knownS ?? null, lateSamples(engine(), samples.container));
    const skip = Math.max(0, options.skip ?? 0);
    const segment: Segment = { key, samples, bytes, loaded: false, placement: skip ? { ...placement, appendWindowStart: placement.start + skip } : placement };
    this.segments.push(segment);
    // An ended source opens again for what's appended after its end.
    this.#finished = false;
    void this.#feed();
    return segment;
  }

  /** Nothing more will be appended: once it's all in, the element plays to the end and stops. */
  finish(): void {
    this.#finished = true;
    void this.#feed();
  }

  /** Whether `time` on the run's clock is buffered, so a seek there is immediate. */
  buffered(time: number): boolean {
    const ranges = this.element.buffered;
    for (let index = 0; index < ranges.length; index++) {
      if (time >= ranges.start(index) && time < ranges.end(index) - 0.05) return true;
    }
    return false;
  }

  /** Forget the tracks after `key` (the queue changed under them); what's buffered of them goes. */
  async truncateAfter(key: number): Promise<void> {
    const index = this.segments.findIndex((segment) => segment.key === key);
    if (index < 0 || index === this.segments.length - 1) return;
    const dropped = this.segments.splice(index + 1);
    this.#finished = false;
    const kept = this.segments[index]!;
    // A track still loading past the cut stops; the feeder starts over with what's kept.
    if (dropped.some((segment) => !segment.loaded) && this.#feeding) {
      this.#abort.abort();
      this.#abort = new AbortController();
    }
    const buffer = this.#buffer;
    if (!buffer || this.#source.readyState !== "open" || !Number.isFinite(kept.placement.end)) return;
    await idle(buffer);
    try {
      if (buffer.buffered.length && buffer.buffered.end(buffer.buffered.length - 1) > kept.placement.end) {
        buffer.remove(kept.placement.end, Infinity);
        await idle(buffer);
      }
    } catch { /* the run is going away */ }
    void this.#feed();
  }

  dispose(): void {
    this.#disposed = true;
    this.#abort.abort();
    this.element.removeEventListener("timeupdate", this.#nudge);
    this.element.removeEventListener("seeking", this.#nudge);
    this.#nudge();
    this.element.pause();
    this.element.removeAttribute("src");
    (this.element as unknown as { srcObject: unknown }).srcObject = null;
    this.element.load();
    if (this.#url) URL.revokeObjectURL(this.#url);
  }

  /** Append every queued track's bytes in order, one at a time. */
  async #feed(): Promise<void> {
    if (this.#feeding || this.#disposed) return;
    this.#feeding = true;
    try {
      await this.#opened;
      for (;;) {
        if (this.#disposed) return;
        const next = this.segments.find((segment) => !segment.loaded);
        if (!next) break;
        const signal = this.#abort.signal;
        try {
          await this.#load(next, signal);
        } catch (error) {
          if (signal.aborted && !this.#disposed) continue;
          throw error;
        }
      }
      if (this.#finished && !this.#disposed && this.#source.readyState === "open") {
        const buffer = this.#buffer;
        if (buffer) await idle(buffer);
        if (this.#source.readyState === "open" && this.segments.every((segment) => segment.loaded) && this.#finished) this.#source.endOfStream();
      }
    } catch (error) {
      if (!this.#disposed) this.#onError(error);
    } finally {
      this.#feeding = false;
    }
  }

  async #load(segment: Segment, signal: AbortSignal): Promise<void> {
    const type = mimeType(segment.samples.container, segment.samples.codec);
    if (!type) throw new Error(`No MIME type for ${segment.samples.container}/${segment.samples.codec}`);
    let buffer = this.#buffer;
    if (!buffer) {
      buffer = this.#buffer = this.#source.addSourceBuffer(type);
      // A bare MP3 stream has no timestamps of its own, so its buffer is in "sequence"
      // mode for good and refuses "segments" (Chrome 158 throws); `timestampOffset`
      // still places each track's first frame there.
      if (buffer.mode !== "segments") {
        try { buffer.mode = "segments"; } catch { /* generated timestamps: sequence it stays */ }
      }
      this.#type = type;
    } else {
      await idle(buffer);
      // Between whole files the parser waits for the next init segment; abort only resets it.
      // A run that had ended (the queue ran out, then grew again) can't be aborted or given a
      // longer duration; changing its type resets the parser as well and opens it again.
      if (this.#source.readyState === "ended") {
        buffer.changeType(type);
        this.#type = type;
      } else {
        buffer.abort();
      }
      if (type !== this.#type) {
        buffer.changeType(type);
        this.#type = type;
      }
    }
    const placement = segment.placement;
    // With no duration a MediaSource has nothing seekable, and a seek ahead of
    // what's buffered (starting a track partway) is silently dropped.
    if (Number.isFinite(placement.end) && !(this.#source.duration >= placement.end)) this.#source.duration = placement.end;
    // Windows move forward: widen the end first, so start never passes it.
    buffer.appendWindowEnd = placement.appendWindowEnd;
    buffer.appendWindowStart = placement.appendWindowStart;
    buffer.timestampOffset = placement.timestampOffset;
    const bytes = await segment.bytes(signal);
    const reader = (rewritten(segment.samples) ? wholeFrames(bytes) : bytes).getReader();
    signal.addEventListener("abort", () => { reader.cancel().catch(() => {}); }, { once: true });
    for (;;) {
      const { done, value } = await reader.read();
      if (signal.aborted) throw new DOMException("cut", "AbortError");
      if (done) break;
      if (value?.byteLength) await this.#push(buffer, value, signal);
    }
    await idle(buffer);
    if (!Number.isFinite(segment.placement.end) && buffer.buffered.length) {
      segment.placement = settle(segment.placement, segment.samples, buffer.buffered.end(buffer.buffered.length - 1));
    }
    segment.loaded = true;
  }

  /** Append one chunk, waiting for room ahead of the playhead and evicting what's played. */
  async #push(buffer: SourceBuffer, chunk: Uint8Array, signal: AbortSignal): Promise<void> {
    for (;;) {
      if (signal.aborted) throw new DOMException("cut", "AbortError");
      await idle(buffer);
      const ahead = buffer.buffered.length ? buffer.buffered.end(buffer.buffered.length - 1) - this.element.currentTime : 0;
      if (ahead > AHEAD_S) { await this.#moved(); continue; }
      try {
        buffer.appendBuffer(chunk as BufferSource);
        await idle(buffer);
        return;
      } catch (error) {
        if (!(error instanceof DOMException) || error.name !== "QuotaExceededError") throw error;
        if (!(await this.#evict(buffer))) await this.#moved();
      }
    }
  }

  /** Drop what's well behind the playhead; whether anything went. */
  async #evict(buffer: SourceBuffer): Promise<boolean> {
    const until = this.element.currentTime - BEHIND_S;
    if (!buffer.buffered.length || buffer.buffered.start(0) >= until) return false;
    buffer.remove(0, until);
    await idle(buffer);
    return true;
  }

  /** Until the playhead moves (or the run is cut or disposed). */
  #moved(): Promise<void> {
    return new Promise((resolve) => {
      this.#wake = resolve;
      setTimeout(resolve, 1000);
    });
  }
}
