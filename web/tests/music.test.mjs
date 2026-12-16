// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { joins, lateSamples, locate, mimeType, place, rewritten, settle } from "../../lib/ts/music/gapless.ts";
import { WholeFrames, wholeFrames } from "../../lib/ts/music/fmp4.ts";
import { equalPower, handover } from "../../lib/ts/music/fades.ts";
import { deviceWindow, following, preceding, sections, startingAt, toInsert } from "../../lib/ts/music/order.ts";
import { gainLabel, inAlbumOrder, level, needsLimiter } from "../../lib/ts/music/leveling.ts";
import { BANDS, bandSetup, FLAT, maxBoostDb, normalize, peakingDb, presetOf, PRESETS, response } from "../../lib/ts/music/eq.ts";
import { formatLabel, formatsFor, networkOf, outputLine, QUALITIES, qualityDetail } from "../../lib/ts/music/delivery.ts";

const near = (actual, expected, epsilon = 1e-9) => assert.ok(Math.abs(actual - expected) <= epsilon, `${actual} ≉ ${expected}`);

// ---- gapless ------------------------------------------------------------------------

const opusFmp4 = { container: "FMP4", codec: "OPUS", sampleRate: 48_000, channels: 2, encoderDelaySamples: 312, paddingSamples: 600, durationSamples: 48_000 * 180 };
const mp3 = { container: "MP3", codec: "MP3", sampleRate: 44_100, channels: 2, encoderDelaySamples: 1105, paddingSamples: 1000, durationSamples: 44_100 * 200 };

test("a rewritten fMP4 track starts early by its whole delay, under the append window", () => {
  assert.equal(rewritten(opusFmp4), true);
  assert.equal(rewritten({ container: "FMP4", codec: "FLAC" }), false, "lossless frames are exact as written");
  assert.equal(rewritten(mp3), false, "a bare MP3 has no boxes to rewrite");
  const first = place(opusFmp4, 0);
  near(first.timestampOffset, -312 / 48_000);
  assert.equal(first.appendWindowStart, 0);
  assert.equal(first.end, 180);
  const second = place(opusFmp4, first.end);
  near(second.timestampOffset, 180 - 312 / 48_000);
  assert.equal(second.start, first.end, "the next track's first sample meets the last one's end");
});

test("an MP3's encoder delay is cut by starting its samples early under the append window", () => {
  const placed = place(mp3, 10);
  near(placed.timestampOffset, 10 - 1105 / 44_100);
  assert.equal(placed.appendWindowStart, 10);
  near(placed.appendWindowEnd, 210);
  near(placed.end, 210);
});

test("a track of unknown length stays open until its bytes are in, then loses its padding", () => {
  const open = place({ ...mp3, durationSamples: null }, 5);
  assert.equal(open.end, Infinity);
  assert.equal(open.appendWindowEnd, Infinity);
  const known = place({ ...mp3, durationSamples: null }, 5, 42);
  assert.equal(known.end, 47, "a measured length stands in");
  const settled = settle(open, { ...mp3, durationSamples: null }, 100);
  near(settled.end, 100 - 1000 / 44_100);
  assert.equal(settle(known, mp3, 100), known, "a known end isn't moved");
});

test("tracks share a SourceBuffer only when it takes the next type", () => {
  assert.equal(joins(opusFmp4, { ...opusFmp4, sampleRate: 44_100 }, false), true, "a new rate is a new init segment");
  assert.equal(joins(opusFmp4, mp3, false), false);
  assert.equal(joins(opusFmp4, mp3, true), true, "changeType switches in place");
  assert.equal(joins(opusFmp4, { ...opusFmp4, container: "FLAC", codec: "FLAC" }, true), false, "a whole FLAC file can't be appended");
  assert.equal(mimeType("FMP4", "FLAC"), 'audio/mp4; codecs="fLaC"');
  assert.equal(mimeType("FMP4", "AAC"), 'audio/mp4; codecs="mp4a.40.2"');
  assert.equal(mimeType("MP3", "MP3"), "audio/mpeg");
});

test("Chrome's bare MP3 is placed as measured, everything else at the server's word", () => {
  assert.equal(lateSamples("chromium", "MP3"), -529);
  assert.equal(lateSamples("chromium", "FMP4"), 0);
  assert.equal(lateSamples("gecko", "MP3"), 0);
  assert.equal(lateSamples("gecko", "FMP4"), 0);
  assert.equal(lateSamples("webkit", "FMP4"), 0);
  const placed = place(mp3, 20, null, lateSamples("chromium", "MP3"));
  near(placed.timestampOffset, 20 - 576 / 44_100);
  assert.equal(placed.appendWindowStart, 20);
});

// A minimal lossy fMP4 as the server writes one: an edit list hiding 312
// samples of priming, an Opus header's pre-skip, and fragments whose last
// sample stops short at the real end.
function box(type, ...parts) {
  const body = parts.flatMap((part) => [...part]);
  const out = new Uint8Array(8 + body.length);
  new DataView(out.buffer).setUint32(0, out.length);
  out.set([...type].map((c) => c.charCodeAt(0)), 4);
  out.set(body, 8);
  return out;
}
const u32 = (...values) => values.flatMap((value) => [value >>> 24, (value >>> 16) & 255, (value >>> 8) & 255, value & 255]);
const u16 = (value) => [value >>> 8, value & 255];
const zeros = (count) => new Array(count).fill(0);
const dOps = box("dOps", [0, 2, ...u16(312), ...u32(48_000), 0, 0, 0]);
const entry = box("Opus", zeros(6), u16(1), zeros(8), u16(2), u16(16), zeros(4), u32(48_000 << 16), dOps);
const moov = box("moov", box("trak", box("edts", box("elst", u32(0), u32(1), u32(960_000), u32(312), u32(0x10000))), box("mdia", box("minf", box("stbl", box("stsd", u32(0), u32(1), entry))))));
const moof = (time, durations) => box("moof", box("traf", box("tfhd", u32(0x20000), u32(1)), box("tfdt", u32(0x1000000), u32(0), u32(time)), box("trun", u32(0x300), u32(durations.length), ...durations.map((duration) => u32(duration, 100)))));
const words = (bytes) => { const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength); return Array.from({ length: bytes.byteLength >> 2 }, (_, index) => view.getUint32(index * 4)); };
const find = (bytes, type, after = 0) => { for (let at = after; at < bytes.length - 4; at++) if (String.fromCharCode(...bytes.subarray(at, at + 4)) === type) return at + 4; return -1; };

test("a lossy fMP4 is rewritten so its decoder emits every sample in whole frames", () => {
  const frames = new WholeFrames();
  const init = moov.slice();
  frames.rewrite(init);
  const elst = find(init, "elst");
  assert.deepEqual(words(init.subarray(elst + 8, elst + 16)), [0, 0], "the edit starts at media time 0");
  assert.deepEqual([...init.subarray(find(init, "dOps") + 2, find(init, "dOps") + 4)], [0, 0], "no pre-skip");
  // ffmpeg's rounding leaves 961s and 959s, and the last sample stops at the real end.
  const first = moof(0, [960, 961, 959]);
  const last = moof(2_879, [960, 312]);
  frames.rewrite(first);
  frames.rewrite(last);
  const durations = (bytes) => words(bytes.subarray(find(bytes, "trun") + 8)).filter((_, index) => index % 2 === 0);
  assert.deepEqual(durations(first), [960, 960, 960]);
  assert.deepEqual(durations(last), [960, 960]);
  assert.equal(words(last.subarray(find(last, "tfdt") + 4))[1], 2_880, "decode times count whole frames");
});

test("the rewrite streams: boxes split across chunks come out whole, media data untouched", async () => {
  const mdat = box("mdat", [1, 2, 3, 4, 5, 6, 7, 8, 9]);
  const whole = new Uint8Array([...moov, ...moof(0, [960, 312]), ...mdat]);
  const chunks = [];
  for (let at = 0; at < whole.length; at += 7) chunks.push(whole.slice(at, at + 7));
  const out = [];
  const reader = wholeFrames(new ReadableStream({ start(controller) { for (const chunk of chunks) controller.enqueue(chunk); controller.close(); } })).getReader();
  for (;;) { const { done, value } = await reader.read(); if (done) break; out.push(...value); }
  assert.equal(out.length, whole.length);
  assert.deepEqual(out.slice(-mdat.length), [...mdat]);
  const rewritten = new Uint8Array(out);
  assert.equal(words(rewritten.subarray(find(rewritten, "trun") + 8))[2], 960, "the short last sample is a whole frame");
});

test("a run's clock maps to the track playing", () => {
  const a = place(opusFmp4, 0);
  const b = place(opusFmp4, a.end);
  assert.equal(locate([a, b], 0), 0);
  assert.equal(locate([a, b], 179.99), 0);
  assert.equal(locate([a, b], 180), 1);
  assert.equal(locate([a, b], 500), 1);
  assert.equal(locate([], 3), -1);
});

// ---- sweet fades ----------------------------------------------------------------------

const sweet = { mode: "SWEET", outgoingEndMs: 200_000, fadeOutStartMs: 194_000, incomingStartMs: 1_500, fadeInMs: 3_000, overlapMs: 6_000 };

test("a plan is laid on the context clock from where the outgoing track is", () => {
  const plan = handover(sweet, 10, 190);
  assert.equal(plan.outgoingStopAt, 20);
  assert.equal(plan.incomingAt, 14);
  assert.equal(plan.incomingFrom, 1.5);
  assert.deepEqual(plan.fadeOut, { at: 14, duration: 6, from: 0 });
  assert.deepEqual(plan.fadeIn, { at: 14, duration: 3, from: 0 });
});

test("a handover scheduled late starts now, partway along its curves", () => {
  const plan = handover(sweet, 10, 196);
  assert.equal(plan.outgoingStopAt, 14);
  assert.equal(plan.incomingAt, 10);
  near(plan.incomingFrom, 1.5 + 2, 1e-9);
  near(plan.fadeOut.from, 2 / 6);
  near(plan.fadeOut.duration, 4);
  near(plan.fadeIn.from, 2 / 3);
  near(plan.fadeIn.duration, 1);
  assert.equal(handover(sweet, 10, 199.5).fadeIn, null, "a fade-in already over isn't scheduled");
});

test("a plain plan just cuts over at the outgoing track's end", () => {
  const plain = { mode: "PLAIN", outgoingEndMs: 180_000, fadeOutStartMs: 180_000, incomingStartMs: 0, fadeInMs: 0, overlapMs: 0 };
  const plan = handover(plain, 0, 170);
  assert.equal(plan.incomingAt, 10);
  assert.equal(plan.outgoingStopAt, 10);
  assert.equal(plan.fadeOut, null);
  assert.equal(plan.fadeIn, null);
});

test("equal-power curves hold their summed power through the overlap", () => {
  const rise = equalPower("in");
  const fall = equalPower("out");
  assert.equal(rise[0], 0);
  near(rise.at(-1), 1, 1e-6);
  near(fall[0], 1, 1e-6);
  for (let index = 0; index < rise.length; index++) near(rise[index] ** 2 + fall[index] ** 2, 1, 1e-6);
  const late = equalPower("in", 0.5);
  near(late[0], Math.sin(Math.PI / 4), 1e-6);
});

// ---- leveling ----------------------------------------------------------------------------

const measured = { trackGainDb: -6.2, truePeakDb: -0.3, albumGainDb: -4.5, albumTruePeakDb: 0.1 };

test("leveling takes the measured gain for the mode, else the tags, else nothing", () => {
  assert.deepEqual(level("off", measured, null, true), { gainDb: 0, peakDb: null, by: null });
  assert.equal(level("track", measured, null, true).gainDb, -6.2);
  assert.equal(level("album", measured, null, false).gainDb, -4.5);
  assert.equal(level("auto", measured, null, true).by, "album");
  assert.equal(level("auto", measured, null, false).by, "track");
  assert.equal(level("album", { ...measured, albumGainDb: null }, null, false).by, "track", "an unmeasured album falls back to the track");
  const tagged = level("track", null, { trackGainDb: 2, trackPeak: 0.5 }, false);
  assert.equal(tagged.gainDb, 2);
  near(tagged.peakDb, 2 + 20 * Math.log10(0.5));
  assert.deepEqual(level("track", null, {}, false), { gainDb: 0, peakDb: null, by: null });
});

test("automatic leveling hears an album in order only beside its own tracks, unshuffled", () => {
  assert.equal(inAlbumOrder("a", ["a", "b"], false), true);
  assert.equal(inAlbumOrder("a", ["b", null], false), false);
  assert.equal(inAlbumOrder("a", ["a"], true), false);
  assert.equal(inAlbumOrder(null, [null], false), false);
});

test("the limiter engages only where a raised peak would pass the ceiling", () => {
  assert.equal(needsLimiter({ gainDb: -6, peakDb: -6.3, by: "track" }), false);
  assert.equal(needsLimiter({ gainDb: 3, peakDb: -2, by: "track" }), false, "raised, but still under −1 dBTP");
  assert.equal(needsLimiter({ gainDb: 3, peakDb: -0.5, by: "track" }), true);
  assert.equal(needsLimiter({ gainDb: -6, peakDb: -3, by: "track" }, 4), true, "an equalizer boost counts");
  assert.equal(needsLimiter({ gainDb: 1, peakDb: null, by: "track" }), true, "an unknown peak raised at all");
  assert.equal(needsLimiter({ gainDb: 0, peakDb: null, by: null }), false);
  assert.equal(gainLabel(-4.24), "−4.2 dB");
  assert.equal(gainLabel(1.5), "+1.5 dB");
  assert.equal(gainLabel(0.01), "0 dB");
});

// ---- equalizer ------------------------------------------------------------------------------

test("ten octave bands from 31 Hz to 16 kHz, flat while the equalizer is off", () => {
  assert.equal(BANDS.length, 10);
  const on = { enabled: true, preampDb: -3, gains: [6, 0, 0, 0, 0, 0, 0, 0, 0, -20] };
  const setup = bandSetup(normalize(on));
  assert.deepEqual(setup.map((band) => band.frequency), [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000]);
  near(setup[0].Q, Math.SQRT2);
  assert.equal(setup[0].gain, 6);
  assert.equal(setup[9].gain, -12, "gains are held to ±12 dB");
  assert.ok(bandSetup({ ...normalize(on), enabled: false }).every((band) => band.gain === 0));
  assert.deepEqual(normalize(null), FLAT);
});

test("a peaking band boosts its centre by its gain and leaves far frequencies alone", () => {
  near(peakingDb(1000, Math.SQRT2, 6, 1000, 48_000), 6, 1e-6);
  near(peakingDb(1000, Math.SQRT2, -6, 1000, 48_000), -6, 1e-6);
  assert.ok(Math.abs(peakingDb(1000, Math.SQRT2, 6, 20, 48_000)) < 0.1);
  const curve = response({ enabled: true, preampDb: -2, gains: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0] }, [100, 1000, 10_000]);
  for (const db of curve) near(db, -2, 1e-9);
});

test("presets are recognised by their gains, and the loudest point guards the limiter", () => {
  assert.equal(presetOf(PRESETS[1].gains).id, PRESETS[1].id);
  assert.equal(presetOf([1, 2, 3, 0, 0, 0, 0, 0, 0, 0]), null);
  assert.ok(PRESETS.every((preset) => preset.gains.length === 10));
  assert.equal(maxBoostDb({ ...FLAT, gains: [12, 0, 0, 0, 0, 0, 0, 0, 0, 0] }), 0, "off boosts nothing");
  const boosted = maxBoostDb({ enabled: true, preampDb: -4, gains: [6, 0, 0, 0, 0, 0, 0, 0, 0, 0] });
  assert.ok(boosted > 1 && boosted <= 2.2, String(boosted));
});

// ---- delivery -----------------------------------------------------------------------------------

const chrome = {
  fmp4: { FLAC: true, OPUS: true, AAC: true },
  mseMp3: true,
  file: { FLAC: true, OGG_OPUS: true, OGG_VORBIS: true, OGG_FLAC: true, MP3: true, AAC: true, ALAC: false, WAV: true },
};

test("a gapless run asks only for what a SourceBuffer appends", () => {
  assert.deepEqual(formatsFor(chrome, true), [{ container: "FMP4", codecs: ["FLAC", "OPUS", "AAC"] }, { container: "MP3", codecs: ["MP3"] }]);
  const safari = { ...chrome, fmp4: { FLAC: true, OPUS: false, AAC: true }, mseMp3: false };
  assert.deepEqual(formatsFor(safari, true), [{ container: "FMP4", codecs: ["FLAC", "AAC"] }]);
  assert.deepEqual(formatsFor(chrome, false).map((format) => format.container), ["FLAC", "OGG", "M4A", "MP3", "WAV"]);
  const firefox = { ...chrome, fmp4: { FLAC: true, OPUS: true, AAC: true, MP3: true }, mseMp3: false };
  assert.deepEqual(formatsFor(firefox, true), [{ container: "FMP4", codecs: ["FLAC", "OPUS", "AAC", "MP3"] }], "an MP3 is copied into fMP4 rather than encoded again");
  assert.deepEqual(formatsFor({ ...chrome, file: { ...chrome.file, OGG_OPUS: false, OGG_VORBIS: false, OGG_FLAC: false } }, false).find((format) => format.container === "OGG"), undefined);
});

test("the named presets show the encoder’s per-channel target, never a bitrate for Original", () => {
  assert.deepEqual(QUALITIES.map(({ value, label }) => [value, label]), [
    ["MINIMUM", "Data saver"], ["LOW", "Low"], ["MEDIUM", "Normal"], ["HIGH", "Transparent"], ["OVERKILL", "Overkill"], ["ORIGINAL", "Original"],
  ]);
  for (const [codec, label, rates] of [
    ["OPUS", "Opus", [32, 48, 64, 80, 96]],
    ["AAC", "AAC", [48, 64, 80, 96, 128]],
    ["MP3", "MP3", [64, 80, 96, 128, 160]],
  ]) {
    const formats = [{ container: "FMP4", codecs: [codec] }];
    rates.forEach((rate, i) => assert.equal(qualityDetail(QUALITIES[i].value, formats), `Target: ${label} · ${rate} kb/s per channel`));
    assert.doesNotMatch(qualityDetail("ORIGINAL", formats), /kb\/s|bit-perfect|Opus|AAC|MP3/);
  }
});

test("the target follows what the session actually declares and the server can encode", () => {
  const aacOnly = { ...chrome, fmp4: { FLAC: true, OPUS: false, AAC: true } };
  assert.match(qualityDetail("HIGH", formatsFor(aacOnly)), /AAC · 96/);
  const files = formatsFor({ ...chrome, fmp4: {} }).reverse();
  assert.match(qualityDetail("HIGH", files), /Opus · 80/);
  const mp3 = { container: "MP3", codecs: ["MP3"] };
  const m4a = { container: "M4A", codecs: ["OPUS", "AAC"] };
  assert.match(qualityDetail("HIGH", [mp3, m4a]), /AAC · 96/);
  const direct = [{ container: "MATROSKA", codecs: ["OPUS"] }, { container: "ADTS", codecs: ["AAC"] }];
  assert.match(qualityDetail("HIGH", [...direct, mp3]), /MP3 · 128/);
  assert.doesNotMatch(qualityDetail("HIGH", direct), /kb\/s/);
});

test("the connection picks the viewer's mobile quality only where the browser says", () => {
  assert.equal(networkOf(undefined), "wifi");
  assert.equal(networkOf({ type: "wifi", effectiveType: "4g" }), "wifi");
  assert.equal(networkOf({ type: "cellular" }), "cellular");
  assert.equal(networkOf({ effectiveType: "3g" }), "cellular");
  assert.equal(networkOf({ effectiveType: "4g", saveData: true }), "cellular");
});

test("the output line says what's really playing and never bit-perfect", () => {
  const flac = { route: "REMUX", codec: "FLAC", sampleRate: 96_000, bitDepth: 24, lossless: true, source: { codec: "flac", sampleRate: 96_000, bitDepth: 24 } };
  assert.equal(outputLine(flac, { outputRate: 48_000 }), "FLAC 24/96 · resampled by the browser to 48 kHz");
  assert.equal(outputLine({ ...flac, sampleRate: 44_100, bitDepth: 16 }, { outputRate: 44_100 }), "FLAC 16/44.1 · browser output at 44.1 kHz");
  const opus = { route: "TRANSCODE", codec: "OPUS", sampleRate: 48_000, lossless: false, bitrateBps: 160_000, source: flac.source };
  assert.equal(outputLine(opus, { outputRate: 48_000, sweetFade: true, levelDb: "−4.2 dB" }), "Opus 160 · from FLAC 24/96 · browser output at 48 kHz · Sweet fade · −4.2 dB");
  assert.equal(outputLine(opus, { device: "Living room" }), "Opus 160 · from FLAC 24/96 · on Living room");
  assert.ok(!outputLine(flac, { outputRate: 96_000 }).includes("bit-perfect"));
  assert.equal(formatLabel({ codec: "MP3", lossless: false, bitrateBps: 320_000 }), "MP3 320");
  assert.equal(formatLabel({ codec: "FLAC", lossless: true, sampleRate: 88_200, bitDepth: 24 }), "FLAC 24/88.2");
});

// ---- the queue's order ---------------------------------------------------------------------------

const items = [1, 2, 3, 4, 5].map((itemId, index) => ({ itemId, index, origin: itemId === 3 || itemId === 4 ? "ADDED" : "SOURCE", track: { id: `t${itemId}` } }));

test("the next and previous items follow repeat", () => {
  assert.equal(following(items, 2, "OFF").itemId, 3);
  assert.equal(following(items, 5, "OFF"), null);
  assert.equal(following(items, 5, "ALL").itemId, 1);
  assert.equal(following(items, 2, "ONE").itemId, 2, "repeating one plays it again");
  assert.equal(following(items, 1, "OFF", 2).itemId, 3, "two ahead, for lining up");
  assert.equal(preceding(items, 1, "OFF"), null);
  assert.equal(preceding(items, 1, "ALL").itemId, 5);
  assert.equal(preceding(items, 3, "OFF").itemId, 2);
});

test("a Cast device is given only what moving on plays, and the track playing", () => {
  const queue = [1, 2, 3, 4, 5, 6].map((itemId) => ({ itemId, origin: "SOURCE", hidden: itemId === 2 || itemId === 4, track: itemId === 5 ? null : { id: `t${itemId}` } }));
  const ids = (list) => list.map((item) => item.itemId);
  assert.deepEqual(ids(deviceWindow(queue, 1, 10)), [1, 3, 6], "hidden and gone tracks stay off the device");
  assert.deepEqual(ids(deviceWindow(queue, 2, 2)), [2, 3], "a hidden track the listener is on goes, then the window fills");
  assert.deepEqual(ids(deviceWindow(queue, null, 10)), [1, 3, 6], "no current item starts at the top");
  assert.deepEqual(ids(toInsert(queue, [1, 3])), [6], "what the server added later skips hidden tracks too");
  assert.deepEqual(ids(toInsert(queue, [6])), [], "nothing after the last");
  assert.deepEqual(ids(toInsert(queue, [9])), [], "a device on an item the queue no longer has gets nothing");
});

test("moving on passes over hidden tracks, but never the one playing", () => {
  const hiding = items.map((item) => ({ ...item, hidden: item.itemId === 2 || item.itemId === 5 }));
  assert.equal(following(hiding, 1, "OFF").itemId, 3, "next skips a hidden track");
  assert.equal(following(hiding, 4, "OFF"), null, "a hidden last track ends the queue");
  assert.equal(following(hiding, 4, "ALL").itemId, 1, "and repeat goes round past it");
  assert.equal(following(hiding, 1, "OFF", 2).itemId, 4, "lining up counts only what will play");
  assert.equal(following(hiding, 2, "ONE").itemId, 2, "repeating one keeps a hidden track the listener picked");
  assert.equal(following(hiding, 2, "OFF").itemId, 3, "a hidden track picked in the queue plays, then moves on");
  assert.equal(preceding(hiding, 3, "OFF").itemId, 1, "previous skips it too");
  assert.equal(preceding(hiding, 1, "ALL").itemId, 4, "and wraps to the last that will play");
  assert.equal(following(hiding.map((item) => ({ ...item, hidden: item.itemId !== 1 })), 1, "ALL").itemId, 1, "only the current track left to play");
  assert.equal(startingAt(hiding, 2).itemId, 3, "a queue started on no track in particular begins after a hidden one");
  assert.equal(startingAt(hiding, 1).itemId, 1);
  assert.equal(startingAt(hiding.map((item) => ({ ...item, hidden: true })), 1), null, "nothing to start on");
});

test("the queue reads as played, playing next, and the rest of the source", () => {
  const parts = sections(items, 2);
  assert.deepEqual(parts.played.map((item) => item.itemId), [1]);
  assert.deepEqual(parts.next.map((item) => item.itemId), [3, 4], "what the listener added sits under Playing next");
  assert.deepEqual(parts.rest.map((item) => item.itemId), [5]);
  assert.deepEqual(sections(items, 4).next.map((item) => item.itemId), [], "only additions right after the current track");
});
