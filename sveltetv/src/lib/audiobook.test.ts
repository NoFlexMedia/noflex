// SPDX-License-Identifier: AGPL-3.0-only

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_PLAYBACK_PREFERENCES } from "$player";
import { DEFAULT_SKIP } from "$segments";
import { audiobook, listen, pause, setRate, setSleep, stop, toggle } from "$lib/audiobook.svelte.js";
import { resetCache } from "$lib/graphql.svelte.js";
import { configureHost } from "$lib/host.js";
import type { PlayerEvent, VideoPlayer } from "$lib/player/types.js";
import { closePlayer, player } from "$lib/playback.svelte.js";
import { app } from "$lib/session.svelte.js";
import { adoptSession, restore, useServer } from "$lib/tokens.js";

vi.mock("$lib/ui.svelte.js", () => ({ toast: vi.fn() }));
vi.mock("$theme", () => ({ richMotion: () => false }));
vi.mock("$lib/live.js", () => ({ subscribe: () => () => {} }));

const MINUTE = 60_000;

/**
 * A host player that answers as the real ones do: what it was told takes effect
 * at once, but the events saying so arrive later.
 */
class FakeEngine implements VideoPlayer {
  playing = false;
  at = 0;
  rate = 1;
  destroyed = false;
  calls: string[] = [];
  private listener: (event: PlayerEvent) => void = () => {};
  private later(event: PlayerEvent) { setTimeout(() => { if (!this.destroyed) this.listener(event); }, 0); }
  async load(source: { startSeconds?: number }) { this.at = source.startSeconds ?? 0; this.calls.push("load"); this.later({ type: "ready" }); }
  play() { this.playing = true; this.calls.push("play"); this.later({ type: "playing" }); }
  pause() { this.playing = false; this.calls.push("pause"); this.later({ type: "paused" }); }
  seek(seconds: number) { this.at = seconds; this.calls.push(`seek ${seconds}`); }
  position() { return this.at; }
  duration() { return 6 * 60; }
  seekableEnd() { return 6 * 60; }
  buffered() { return this.at; }
  paused() { return !this.playing; }
  setAudioTrack() {}
  setRate(rate: number) { this.rate = rate; }
  stats() { return { width: 0, height: 0 }; }
  on(listener: (event: PlayerEvent) => void) { this.listener = listener; }
  destroy() { this.destroyed = true; this.calls.push("destroy"); }
  /** The playhead reaching `seconds`, as the host's clock reports it. */
  tick(seconds: number) { this.at = seconds; this.listener({ type: "time" }); }
}

const book = {
  __typename: "Work", id: "book", title: "The Lantern Road", kind: "AUDIO_BOOK", parentId: null, seriesId: null, libraryId: "lib", year: 2026,
  communityRating: null, indexNumber: null, indexEnd: null, parentIndex: null, runtimeMs: 6 * MINUTE, indexing: null, images: [],
  seriesTitle: null, originalTitle: null, sortTitle: "Lantern Road", externalIds: [], overview: null, tagline: null, credits: [], tags: [], ratings: [],
  userData: { __typename: "UserData", played: false, positionMs: 0, favorite: false, playbackSpeed: 1.4 },
};
const chapters = [0, 1, 2, 3, 4, 5].map((index) => ({ __typename: "Chapter", positionMs: index * MINUTE, title: `Chapter ${index + 1}` }));
const detail = {
  work: book,
  editions: [{ __typename: "Edition", id: "rec", workId: "book", name: "Unabridged", runtimeMs: 6 * MINUTE, segments: [], segmentFetch: null, chapters, trickplay: null }],
};
const media = {
  mediaFiles: [{ __typename: "MediaFile", id: "m4b", editionId: "rec", path: "/book.m4b", partIndex: 1, sizeBytes: 1, container: "mp4", probe: { duration_ms: 6 * MINUTE, audio: [] }, fileUrl: "/files/book.m4b", subtitleTracks: [], subtitleOffsets: [] }],
};
const data = (body: unknown) => new Response(JSON.stringify({ data: body }), { headers: { "Content-Type": "application/json" } });
const settle = () => new Promise((resolve) => setTimeout(resolve, 5));

let engines: FakeEngine[];
let heard: { name: string; variables: Record<string, unknown> }[];

beforeEach(() => {
  vi.useRealTimers();
  engines = [];
  const stored = new Map<string, string>();
  configureHost({
    storage: { get: (key) => stored.get(key) ?? null, set: (key, value) => { stored.set(key, value); }, remove: (key) => { stored.delete(key); } },
    deviceName: () => "TV",
    capabilities: async () => ({ directPlay: [], hls: [], videoCodecs: [], audioCodecs: [], subtitleCodecs: [], maxHeight: null, maxBitrateBps: null }),
    createPlayer: async () => { const engine = new FakeEngine(); engines.push(engine); return engine; },
  });
  restore();
  useServer("http://tv.test:28793");
  adoptSession({ token: "vera-access", refreshToken: "vera-refresh" }, { id: "vera", name: "Vera", hasPin: false });
  app.phase = "app";
  app.playbackPrefs = { ...DEFAULT_PLAYBACK_PREFERENCES, skip: DEFAULT_SKIP };
  resetCache();
  heard = [];
  const answers: Record<string, () => Response> = {
    WorkDetail: () => data(detail),
    MediaFiles: () => data(media),
    ReportProgress: () => data({ reportProgress: { __typename: "UserData", played: false, positionMs: 0, favorite: false } }),
    SetPlaybackSpeed: () => data({ setPlaybackSpeed: { __typename: "UserData", played: false, positionMs: 0, favorite: false, playbackSpeed: 1.5 } }),
    StopPlayback: () => data({ stopPlaybackSession: true }),
  };
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
    const { operationName, variables } = JSON.parse(init.body as string);
    heard.push({ name: operationName, variables });
    return answers[operationName]!();
  });
});

afterEach(() => {
  stop();
  closePlayer();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

async function listening(): Promise<FakeEngine> {
  expect(await listen(book)).toBe(true);
  await settle();
  const engine = engines.at(-1)!;
  expect(engine.playing).toBe(true);
  expect(audiobook.playing).toBe(true);
  return engine;
}

describe("the sleep timer", () => {
  it("pauses at the end of the chapter and stays paused at the next one's start", async () => {
    const engine = await listening();
    engine.tick(30);
    setSleep({ chapters: 1 });
    // The engine says it's playing chapter 2 before any "paused" could arrive.
    engine.tick(61);
    expect(engine.playing).toBe(false);
    expect(engine.at).toBe(60);
    expect(audiobook.sleep).toBeNull();
    await settle();
    expect(engine.playing).toBe(false);
    expect(audiobook.playing).toBe(false);
  });

  it("counts the next N chapters from the one playing", async () => {
    const engine = await listening();
    engine.tick(30);
    setSleep({ chapters: 3 });
    engine.tick(61);
    engine.tick(121);
    expect(engine.playing).toBe(true);
    engine.tick(181);
    expect(engine.playing).toBe(false);
    expect(engine.at).toBe(180);
  });

  it("pauses when its minutes run out", async () => {
    const engine = await listening();
    vi.useFakeTimers();
    setSleep({ minutes: 1 });
    vi.advanceTimersByTime(61_000);
    expect(engine.playing).toBe(false);
    expect(audiobook.sleep).toBeNull();
  });
});

describe("playing and pausing", () => {
  it("doesn't play again when a load finishes after a pause", async () => {
    let release!: () => void;
    configureHost({ createPlayer: () => new Promise((resolve) => { release = () => { const engine = new FakeEngine(); engines.push(engine); resolve(engine); }; }) });
    const opening = listen(book);
    await vi.waitFor(() => expect(release).toBeDefined());
    pause();
    release();
    await opening;
    await settle();
    expect(engines[0].playing).toBe(false);
    toggle();
    expect(engines[0].playing).toBe(true);
  });
});

describe("speed", () => {
  it("starts at the book's own speed and saves a settled change for it", async () => {
    const engine = await listening();
    expect(audiobook.rate).toBe(1.4);
    expect(engine.rate).toBe(1.4);
    vi.useFakeTimers();
    setRate(1.45);
    setRate(1.5);
    expect(engine.rate).toBe(1.5);
    expect(heard.filter((call) => call.name === "SetPlaybackSpeed")).toHaveLength(0);
    await vi.advanceTimersByTimeAsync(700);
    vi.useRealTimers();
    await vi.waitFor(() => expect(heard.some((call) => call.name === "SetPlaybackSpeed")).toBe(true));
    expect(heard.filter((call) => call.name === "SetPlaybackSpeed").map((call) => call.variables)).toEqual([{ id: "book", speed: 1.5 }]);
  });

  it("starts a book without its own speed at the listener's default", async () => {
    app.playbackPrefs = { ...app.playbackPrefs, audiobookSpeed: 1.25 } as typeof app.playbackPrefs;
    const saved = book.userData.playbackSpeed;
    (book.userData as { playbackSpeed: number | null }).playbackSpeed = null;
    try {
      await listening();
      expect(audiobook.rate).toBe(1.25);
    } finally {
      book.userData.playbackSpeed = saved;
    }
  });
});

describe("one player", () => {
  it("closes a video before a book takes the player", async () => {
    player.current = { sessionId: "film", url: "/stream/film", workId: "film", title: "Sintel" } as typeof player.current;
    await listening();
    expect(player.current).toBeNull();
  });
});
