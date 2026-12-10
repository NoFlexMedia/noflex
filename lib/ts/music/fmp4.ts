// SPDX-License-Identifier: AGPL-3.0-only
//
// A lossy track's fragmented MP4, rewritten as it streams so the browser
// decodes every sample the encoder wrote and the append window alone decides
// what's heard. As the server writes them, an edit list moves the priming out
// of sight, an Opus header's pre-skip has the decoder drop it again, and the
// last sample's duration stops at the real end while its decoder still emits a
// whole frame. Browsers honour the first two differently and play the third's
// padding whatever the append window says (Chrome 158 and Firefox 161 both ran
// an AAC track on by its 688 samples of padding), so a join was never exact.
// Here the edit list and pre-skip are zeroed and every sample lasts a whole
// frame, its decode times recounted, and `gapless.ts` places the track by the
// delivery's own delay and length.

const CONTAINERS = new Set(["moov", "trak", "mdia", "minf", "stbl", "edts", "moof", "traf", "mvex"]);
/** An audio sample entry's fields before its child boxes (ISO 14496-12 AudioSampleEntry). */
const AUDIO_ENTRY_HEADER = 8 + 8 + 20;

const fourcc = (bytes: Uint8Array, at: number): string => String.fromCharCode(bytes[at]!, bytes[at + 1]!, bytes[at + 2]!, bytes[at + 3]!);

// 64-bit fields as two words, never BigInt: the webOS and Tizen bundles are ES5,
// which has no BigInt literal, and a sample count stays exact in a double.
const WORD = 2 ** 32;
const get64 = (view: DataView, at: number): number => view.getUint32(at) * WORD + view.getUint32(at + 4);
function set64(view: DataView, at: number, value: number): void {
  view.setUint32(at, Math.floor(value / WORD));
  view.setUint32(at + 4, value % WORD);
}

/**
 * Rewrites a lossy fMP4's `moov` and `moof` boxes in place, in order: the
 * first sample's duration is taken as the frame every sample decodes to.
 */
export class WholeFrames {
  /** Samples a frame, once the first is seen. */
  frame = 0;
  #decodeTime = 0;

  /** Rewrite one whole top-level box; anything but `moov` and `moof` is left as it is. */
  rewrite(box: Uint8Array): void {
    const type = fourcc(box, 4);
    if (type === "moov" || type === "moof") this.#walk(box, new DataView(box.buffer, box.byteOffset, box.byteLength), 8, box.byteLength);
  }

  #walk(bytes: Uint8Array, view: DataView, start: number, end: number): void {
    for (let at = start; at + 8 <= end;) {
      const size = view.getUint32(at);
      if (size < 8 || at + size > end) return;
      const type = fourcc(bytes, at + 4);
      const body = at + 8;
      if (CONTAINERS.has(type)) this.#walk(bytes, view, body, at + size);
      // Into the first sample entry, where the codec's own boxes are.
      else if (type === "stsd") this.#walk(bytes, view, body + 8 + AUDIO_ENTRY_HEADER, at + size);
      else if (type === "elst") this.#elst(view, body);
      // OpusSpecificBox: Version, OutputChannelCount, then PreSkip.
      else if (type === "dOps") view.setUint16(body + 2, 0);
      else if (type === "tfhd") this.#tfhd(view, body);
      else if (type === "tfdt") this.#tfdt(view, body);
      else if (type === "trun") this.#trun(view, body);
      at += size;
    }
  }

  /** Every edit starts at media time 0, for the whole track. */
  #elst(view: DataView, body: number): void {
    const version = view.getUint8(body);
    const count = view.getUint32(body + 4);
    for (let index = 0; index < count; index++) {
      const entry = body + 8 + index * (version ? 20 : 12);
      if (version) {
        set64(view, entry, 0);
        set64(view, entry + 8, 0);
      } else {
        view.setUint32(entry, 0);
        view.setInt32(entry + 4, 0);
      }
    }
  }

  #tfhd(view: DataView, body: number): void {
    const flags = view.getUint32(body) & 0xffffff;
    let at = body + 8;
    if (flags & 0x1) at += 8;
    if (flags & 0x2) at += 4;
    if (!(flags & 0x8)) return;
    if (!this.frame) this.frame = view.getUint32(at);
    view.setUint32(at, this.frame);
  }

  #tfdt(view: DataView, body: number): void {
    if (view.getUint8(body)) set64(view, body + 4, this.#decodeTime);
    else view.setUint32(body + 4, this.#decodeTime % WORD);
  }

  #trun(view: DataView, body: number): void {
    const flags = view.getUint32(body) & 0xffffff;
    const count = view.getUint32(body + 4);
    let at = body + 8;
    if (flags & 0x1) at += 4;
    if (flags & 0x4) at += 4;
    if (flags & 0x100) {
      for (let index = 0; index < count; index++) {
        if (!this.frame) this.frame = view.getUint32(at);
        view.setUint32(at, this.frame);
        at += 4;
        if (flags & 0x200) at += 4;
        if (flags & 0x400) at += 4;
        if (flags & 0x800) at += 4;
      }
    }
    this.#decodeTime += count * this.frame;
  }
}

/** `input` with each `moov` and `moof` rewritten by `WholeFrames`; media data streams through untouched. */
export function wholeFrames(input: ReadableStream<Uint8Array>): ReadableStream<Uint8Array> {
  const reader = input.getReader();
  const frames = new WholeFrames();
  let held = new Uint8Array(0);
  /** Bytes of the current box still to pass straight through (an `mdat`), or Infinity for the rest of the stream. */
  let through = 0;
  const hold = (chunk: Uint8Array): void => {
    const joined = new Uint8Array(held.byteLength + chunk.byteLength);
    joined.set(held);
    joined.set(chunk, held.byteLength);
    held = joined;
  };
  return new ReadableStream<Uint8Array>({
    async pull(controller) {
      for (;;) {
        if (through > 0 && held.byteLength) {
          const take = Math.min(through, held.byteLength);
          controller.enqueue(held.subarray(0, take));
          held = held.subarray(take);
          through -= take;
          return;
        }
        if (through === 0 && held.byteLength >= 8) {
          const view = new DataView(held.buffer, held.byteOffset, held.byteLength);
          const small = view.getUint32(0);
          const type = fourcc(held, 4);
          if (small === 1 && held.byteLength < 16) { /* a 64-bit size still coming */ } else {
            const size = small === 1 ? get64(view, 8) : small === 0 ? Infinity : small;
            if (type !== "moov" && type !== "moof") { through = size; continue; }
            if (held.byteLength >= size) {
              const box = held.slice(0, size);
              held = held.subarray(size);
              frames.rewrite(box);
              controller.enqueue(box);
              return;
            }
          }
        }
        const { done, value } = await reader.read();
        if (done) {
          if (held.byteLength) controller.enqueue(held);
          held = new Uint8Array(0);
          controller.close();
          return;
        }
        if (value?.byteLength) {
          // Media data needn't wait to be joined to what's held.
          if (through > 0 && !held.byteLength) {
            const take = Math.min(through, value.byteLength);
            controller.enqueue(take === value.byteLength ? value : value.subarray(0, take));
            through -= take;
            if (take < value.byteLength) hold(value.subarray(take));
            return;
          }
          hold(value);
        }
      }
    },
    cancel(reason) {
      return reader.cancel(reason);
    },
  });
}
