// SPDX-License-Identifier: AGPL-3.0-only

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MediaFiles$unmasked } from "$houdini/artifacts/MediaFiles";
import type { StartPlayback$unmasked } from "$houdini/artifacts/StartPlayback";
import type { WorkDetail$unmasked } from "$houdini/artifacts/WorkDetail";
import { DEFAULT_PLAYBACK_PREFERENCES } from "$player";
import { DEFAULT_SKIP } from "$segments";
import { resetCache } from "$lib/graphql.svelte.js";
import { configureHost } from "$lib/host.js";
import { closePlayer, player, playWork, restartSession } from "$lib/playback.svelte.js";
import { app, changeServer, chooseProfile, signIn, switchProfile } from "$lib/session.svelte.js";
import { adoptSession, restore, useServer } from "$lib/tokens.js";
import { toast } from "$lib/ui.svelte.js";

vi.mock("$lib/ui.svelte.js", () => ({ toast: vi.fn() }));
vi.mock("$theme", () => ({ richMotion: () => false }));

const vera = { id: "vera", name: "Vera", hasPin: false };
const kit = { id: "kit", name: "Kit", hasPin: false };
const credentials = (name: string) => ({ token: `${name}-access`, refreshToken: `${name}-refresh` });
const serverInfo = { __typename: "ServerInfo", id: "server", localUrls: [], name: "TV", version: "1", backend: "test", isConfigured: true };
const work = {
  __typename: "Work", id: "w1", title: "Sintel", kind: "MOVIE", parentId: null, seriesId: null, libraryId: "lib", originalTitle: null, sortTitle: "Sintel", year: 2010,
  communityRating: null, indexNumber: null, indexEnd: null, parentIndex: null, runtimeMs: 1000, indexing: null, images: [],
  seriesTitle: null, externalIds: [], overview: null, tagline: null, credits: [], tags: [], ratings: [],
  userData: { __typename: "UserData", played: false, positionMs: null, favorite: false, playbackSpeed: null },
} satisfies NonNullable<WorkDetail$unmasked["work"]>;
const detail: WorkDetail$unmasked = {
  work,
  editions: [{ __typename: "Edition", id: "cut", workId: work.id, name: "Default", runtimeMs: 1000, segments: [], segmentFetch: null, chapters: [], trickplay: null }],
};
const media: MediaFiles$unmasked = {
  mediaFiles: [{ __typename: "MediaFile", id: "file", editionId: "cut", path: "/sintel.mkv", partIndex: 1, sizeBytes: 100, container: "mkv", probe: { audio: [] }, fileUrl: null, subtitleTracks: [], subtitleOffsets: [] }],
};
const unknownStream = {
  __typename: "StreamSummary", container: null, videoCodec: null, videoProfile: null, videoLevel: null, bitDepth: null,
  width: null, height: null, videoRange: null, audioCodec: null, audioChannels: null, bitrateBps: null,
} as const;
const movieStream = (id: string): StartPlayback$unmasked["startPlaybackSession"] => {
  const file = { ...unknownStream, container: "matroska,webm", videoCodec: "H264", width: 1920, height: 1080 } as const;
  return {
    __typename: "PlaybackSession", sessionId: id, route: "DIRECT", url: `/stream/${id}`, jobId: null, startPositionMs: 0, adaptive: false, qualities: [], subtitles: [],
    decision: { __typename: "PlaybackDecisionInfo", plan: "DIRECT_PLAY", reasons: [], source: file, target: file, encoder: null, audioEncoder: null, hardware: false, tonemap: false },
  };
};
const data = (body: unknown) => new Response(JSON.stringify({ data: body }), { headers: { "Content-Type": "application/json" } });

let heard: string[];
let sent: Record<string, Record<string, unknown>>;
let answers: Record<string, (authorization: string) => Response | Promise<Response>>;

function hold(operation: string) {
  let release!: (answer: Response) => void;
  let dispatch!: (authorization: string) => void;
  const answer = new Promise<Response>((resolve) => { release = resolve; });
  const sent = new Promise<string>((resolve) => { dispatch = resolve; });
  answers[operation] = (auth) => { dispatch(auth); return answer; };
  return { sent, release };
}

beforeEach(() => {
  const stored = new Map<string, string>();
  configureHost({
    storage: { get: (key) => stored.get(key) ?? null, set: (key, value) => { stored.set(key, value); }, remove: (key) => { stored.delete(key); } },
    deviceName: () => "TV",
    capabilities: async () => ({ directPlay: [], hls: [], videoCodecs: [], audioCodecs: [], subtitleCodecs: [], maxHeight: null, maxBitrateBps: null }),
    shapesDialogue: false,
  });
  restore();
  useServer("http://tv.test:28793");
  adoptSession(credentials("kit"), kit);
  adoptSession(credentials("vera"), vera);
  app.phase = "app";
  app.playbackPrefs = DEFAULT_PLAYBACK_PREFERENCES;
  closePlayer();
  resetCache();
  vi.mocked(toast).mockClear();
  heard = [];
  sent = {};
  answers = {
    WorkDetail: () => data(detail),
    MediaFiles: () => data(media),
    StartPlayback: () => data({ startPlaybackSession: movieStream("sintel") }),
    StopPlayback: () => data({ stopPlaybackSession: true }),
    RememberedProfiles: () => data({ rememberedProfiles: [] }),
    Login: () => data({ login: { __typename: "LoginResult", ...credentials("vera-new"), user: { __typename: "User", ...vera } } }),
    Bootstrap: (auth) => {
      const viewer = auth === "Bearer kit-access" ? kit : vera;
      return data({ viewer: { __typename: "User", ...viewer, username: viewer.id, avatarUrl: null, isAdmin: false, canBrowsePeople: false }, libraries: [], contentCategories: [], preferences: [], playbackPreferences: { __typename: "PlaybackPreferences", ...DEFAULT_PLAYBACK_PREFERENCES, skip: { __typename: "SegmentSkip", ...DEFAULT_SKIP } }, navigationPreferences: { __typename: "NavigationPreferences", order: [], hidden: [] }, linkedServers: [], serverInfo });
    },
    RegisterDevice: () => data({ registerDevice: { __typename: "Device", id: "tv" } }),
  };
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
    const { operationName, variables } = JSON.parse(init.body as string);
    heard.push(operationName);
    sent[operationName] = variables;
    return answers[operationName]!((init.headers as Record<string, string>).Authorization ?? "");
  });
});

afterEach(() => { vi.unstubAllGlobals(); });

describe("playback ownership", () => {
  it("does not open or stop a late movie under the next viewer, or clear their preparing state", async () => {
    const movie = hold("StartPlayback");
    const opening = playWork(work);
    expect(await Promise.race([movie.sent, opening])).toBe("Bearer vera-access");

    await switchProfile();
    await chooseProfile(kit.id);
    const lookup = hold("WorkDetail");
    const next = playWork({ ...work, id: "w2" });
    expect(await lookup.sent).toBe("Bearer kit-access");

    movie.release(data({ startPlaybackSession: movieStream("late") }));
    expect(await opening).toBe(false);
    expect(player.current).toBeNull();
    expect(player.preparing).toBe("w2");
    expect(heard).not.toContain("StopPlayback");

    answers.StartPlayback = () => data({ startPlaybackSession: movieStream("kit") });
    lookup.release(data(detail));
    expect(await next).toBe(true);
    expect(player.current?.sessionId).toBe("kit");
  });

  it("does not retry or show an old failure after signing in again as the same viewer", async () => {
    const start = hold("StartPlayback");
    const opening = playWork(work);
    expect(await start.sent).toBe("Bearer vera-access");
    await signIn(vera.id, "password");
    expect(app.phase).toBe("app");
    expect(player.preparing).toBeNull();

    start.release(new Response(null, { status: 401 }));
    expect(await opening).toBe(false);
    expect(player.current).toBeNull();
    expect(heard.filter((name) => name === "StartPlayback")).toHaveLength(1);
    expect(toast).not.toHaveBeenCalled();
  });

  it("does not resolve media files after a work lookup answers on the profile screen", async () => {
    const lookup = hold("WorkDetail");
    const opening = playWork(work);
    await lookup.sent;
    await switchProfile();
    lookup.release(data(detail));
    expect(await opening).toBe(false);
    expect(heard).not.toContain("MediaFiles");
  });

  it("does not start a replacement after its stop answers under another viewer", async () => {
    expect(await playWork(work)).toBe(true);
    const stop = hold("StopPlayback");
    const replacement = restartSession(null, 100);
    expect(await stop.sent).toBe("Bearer vera-access");
    await switchProfile();
    await chooseProfile(kit.id);
    stop.release(data({ stopPlaybackSession: true }));
    expect(await replacement).toBe(false);
    expect(heard.filter((name) => name === "StartPlayback")).toHaveLength(1);
  });

  it("does not dispatch a queued restart stop after leaving the server", async () => {
    expect(await playWork(work)).toBe(true);
    const replacement = restartSession(null, 100);
    changeServer();
    expect(await replacement).toBe(false);
    expect(heard).not.toContain("StopPlayback");
  });

  it("discards a replacement after close and stops it as the same viewer", async () => {
    expect(await playWork(work)).toBe(true);
    const start = hold("StartPlayback");
    const replacement = restartSession(null, 100);
    await start.sent;
    const cleanup = hold("StopPlayback");
    closePlayer();
    start.release(data({ startPlaybackSession: movieStream("replacement") }));
    expect(await replacement).toBe(false);
    expect(player.current).toBeNull();
    expect(await cleanup.sent).toBe("Bearer vera-access");
    cleanup.release(data({ stopPlaybackSession: true }));
  });
});

describe("dialogue boost", () => {
  it("has the server filter the sound only where the player can't shape it", async () => {
    app.playbackPrefs = { ...DEFAULT_PLAYBACK_PREFERENCES, dialogueBoost: true };
    expect(await playWork(work)).toBe(true);
    expect(sent.StartPlayback?.dialogueBoost).toBe(true);
    expect(player.current?.dialogueBoost).toBe(true);

    // ExoPlayer shapes it, so nothing may be passed through undecoded.
    const asked: (boolean | undefined)[] = [];
    configureHost({ shapesDialogue: true, capabilities: async (shaping) => { asked.push(shaping); return { directPlay: [], hls: [], videoCodecs: [], audioCodecs: [], subtitleCodecs: [], maxHeight: null, maxBitrateBps: null }; } });
    expect(await restartSession(null, 100)).toBe(true);
    expect(sent.StartPlayback?.dialogueBoost).toBe(false);
    expect(asked).toEqual([true]);
    expect(player.current?.dialogueBoost).toBe(true);
  });
});
