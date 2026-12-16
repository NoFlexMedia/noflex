// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import { exoTrim } from "./exoTrim.js";
import { currentLine } from "./lyrics.js";
import { parseSettings, DEFAULTS } from "./settings.svelte.js";
import { moveEntry, redoMove, redoRemove, reordered } from "./playlistOrder.js";
import { snapshotOf } from "./queue.js";
import { scrubStep, waveformBars } from "./waveform.js";

describe("lyrics", () => {
  const lines = [{ startMs: 1000, text: "a" }, { startMs: 4000, text: "b" }, { startMs: null, text: "" }, { startMs: 9000, text: "c" }];
  it("are on the last line that has started", () => {
    expect(currentLine(lines, 0)).toBe(-1);
    expect(currentLine(lines, 1000)).toBe(0);
    expect(currentLine(lines, 8999)).toBe(1);
    expect(currentLine(lines, 20_000)).toBe(3);
  });
});

describe("music settings", () => {
  it("fall back to their defaults when missing or damaged", () => {
    expect(parseSettings(null)).toEqual(DEFAULTS);
    expect(parseSettings("{not json")).toEqual(DEFAULTS);
  });
  it("keep Overkill across reloads and fall back to Original for unknown choices", () => {
    expect(parseSettings(JSON.stringify({ quality: "OVERKILL" })).quality).toBe("OVERKILL");
    expect(parseSettings(JSON.stringify({ quality: "unknown" })).quality).toBe("ORIGINAL");
  });
  it("keep values in range", () => {
    const parsed = parseSettings(JSON.stringify({ quality: "LOW", maxOverlapMs: 99_000, leveling: "loud", volume: 2, sweetFades: false }));
    expect(parsed).toMatchObject({ quality: "LOW", maxOverlapMs: 12_000, leveling: "auto", volume: 1, sweetFades: false });
  });
});

describe("a play queue", () => {
  it("is kept in play order whatever order the items come in", () => {
    const snapshot = snapshotOf({ id: "q", title: "Album", shuffle: false, repeat: "OFF", autoplay: true, radio: false, dj: null, version: 3, length: 2, currentItemId: 7, positionMs: 1200,
      items: [{ itemId: 9, index: 1, origin: "SOURCE", track: { id: "b" } }, { itemId: 7, index: 0, origin: "SOURCE", track: { id: "a" } }] });
    expect(snapshot.items.map((item) => item.itemId)).toEqual([7, 9]);
    expect(snapshot.info).toMatchObject({ id: "q", version: 3, autoplay: true });
    expect(snapshot.currentItemId).toBe(7);
  });
});

describe("ExoPlayer's trimming", () => {
  it("leaves lossless files as they are", () => {
    expect(exoTrim({ container: "FLAC", codec: "FLAC", encoderDelaySamples: 0, paddingSamples: 0 })).toBeNull();
  });
  // Each measured on the emulator by joining a tone split across three tracks.
  it("takes AAC's priming and padding as the delivery says", () => {
    expect(exoTrim({ container: "M4A", codec: "AAC", encoderDelaySamples: 1024, paddingSamples: 688 })).toEqual({ delay: 1024, padding: 688 });
  });
  it("leaves Opus' pre-skip to the decoder, which drops it already", () => {
    expect(exoTrim({ container: "OGG", codec: "OPUS", encoderDelaySamples: 312, paddingSamples: 648 })).toEqual({ delay: 0, padding: 648 });
  });
  it("moves an MP3's window by the decoder delay Android's decoder doesn't have", () => {
    expect(exoTrim({ container: "MP3", codec: "MP3", encoderDelaySamples: 1105, paddingSamples: null })).toEqual({ delay: 576, padding: -1, paddingMore: 529 });
    expect(exoTrim({ container: "MP3", codec: "MP3", encoderDelaySamples: 1105, paddingSamples: 479 })).toEqual({ delay: 576, padding: 1008 });
  });
});

describe("the shared music code", () => {
  // The webOS and Tizen bundles are one ES5 script, checked by an ES5 parser:
  // a BigInt literal anywhere fails the build, and BigInt itself is missing on older sets.
  it("never uses BigInt", async () => {
    const { readdirSync, readFileSync } = await import("node:fs");
    const dir = new URL("../../../../lib/ts/music/", import.meta.url);
    for (const name of readdirSync(dir).filter((file) => file.endsWith(".ts"))) {
      const source = readFileSync(new URL(name, dir), "utf8").replace(/\/\/.*$/gm, "");
      expect(source, name).not.toMatch(/\bBigInt\b|\b\d[\d_]*n\b/);
    }
  });
});

describe("the seek bar's waveform", () => {
  const wave = { peaks: [255, 128, 0, 64], rms: [200, 255, 0, 32] };
  it("mirrors each bin's peak and body, the body never past the peak and silence a hairline", () => {
    const bars = waveformBars(wave, 400, 72);
    expect(bars.map((bar) => Math.round(bar.peak))).toEqual([72, 36, 2, 18]);
    expect(bars.map((bar) => Math.round(bar.body))).toEqual([56, 36, 2, 9]);
  });
  it("leaves a gap between bars where there's room, and packs them where there isn't", () => {
    const roomy = waveformBars(wave, 400, 72);
    expect(roomy[1]!.x).toBeGreaterThan(roomy[0]!.x + roomy[0]!.width);
    const tight = waveformBars({ peaks: Array(200).fill(1), rms: Array(200).fill(1) }, 600, 72);
    expect(tight[1]!.x).toBeCloseTo(tight[0]!.x + tight[0]!.width);
  });
  it("scrubs further the longer a key is held", () => {
    expect([0, 5, 6, 15, 16, 40].map(scrubStep)).toEqual([5_000, 5_000, 10_000, 10_000, 20_000, 20_000]);
  });
});

describe("a playlist's order", () => {
  const entry = (id: string) => ({ id, kind: "WORK" as const });
  it("carries a row one place, and no further than either end", () => {
    const order = ["a", "b", "c"].map(entry);
    expect(moveEntry(order, "a", 1).map((each) => each.id)).toEqual(["b", "a", "c"]);
    expect(moveEntry(order, "a", -1).map((each) => each.id)).toEqual(["a", "b", "c"]);
    expect(moveEntry(order, "c", 1).map((each) => each.id)).toEqual(["a", "b", "c"]);
  });
  it("sends every entry back: what's shown in its new order, the rest after it, a removed one gone", () => {
    const all = ["a", "b", "c", "d", "e"].map(entry);
    expect(reordered(all, ["c", "a", "b"]).map((each) => each.id)).toEqual(["c", "a", "b", "d", "e"]);
    expect(reordered(all, ["a", "c"], ["b"]).map((each) => each.id)).toEqual(["a", "c", "d", "e"]);
  });
  it("makes a refused move or removal again on what someone else left", () => {
    // Someone else added "x" and took "b" out since this TV read the list.
    const fresh = ["a", "x", "c", "d"].map(entry);
    const ids = (list: { id: string }[] | null) => list?.map((each) => each.id) ?? null;
    expect(ids(redoMove(fresh, "d", "a"))).toEqual(["a", "d", "x", "c"]);
    expect(ids(redoMove(fresh, "c", null))).toEqual(["c", "a", "x", "d"]);
    expect(ids(redoMove(fresh, "d", "b"))).toEqual(["a", "x", "c", "d"]);
    expect(redoMove(fresh, "b", "a")).toBeNull();
    expect(ids(redoRemove(fresh, "c"))).toEqual(["a", "x", "d"]);
    expect(redoRemove(fresh, "b")).toBeNull();
  });
});
