// SPDX-License-Identifier: AGPL-3.0-only

import { readFileSync } from "node:fs";
import { buildSchema, parse, validate } from "graphql";
import { ArtifactKind, CachePolicy } from "houdini/runtime";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const tokens = vi.hoisted(() => ({ access: "first", viewer: "first", url: "http://tv.test:28793/graphql", refreshes: 0 }));
vi.mock("$lib/tokens.js", () => ({
  activeAccount: () => ({ id: tokens.viewer }),
  graphqlUrl: () => tokens.url,
  currentAccessToken: () => tokens.access,
  authHeaders: () => ({ Authorization: `Bearer ${tokens.access}` }),
  hasSession: () => true,
  refreshAccessToken: async () => { tokens.refreshes++; tokens.access = "second"; },
}));

import * as documents from "$lib/graphql/documents.js";
import { CHILD_PAGE, MARK_PLAYED, SERVER_INFO, SET_FAVORITE, WORK_DETAIL, WORKS_BY_ID } from "$lib/graphql/documents.js";
import { createQuery, lookup, request, resetCache } from "$lib/graphql.svelte.js";
import { mountQuery, queryId } from "$lib/graphql.test-support.svelte.js";

const schema = buildSchema(readFileSync(new URL("../../../backend/crates/noflex-graphql/tests/snapshots/schema.graphql", import.meta.url), "utf8"));

describe("documents", () => {
  for (const [name, document] of Object.entries(documents)) {
    it(`${name} is valid against the server's schema`, () => {
      expect(validate(schema, parse(document.raw)).map((error) => error.message)).toEqual([]);
    });
  }

  // A change here changes what the TV shows while it waits, and how often it asks.
  it("reads each query as it was decided", () => {
    const policies = Object.fromEntries(Object.values(documents).flatMap((document) =>
      document.kind === ArtifactKind.Query ? [[document.name, document.policy]] : []));
    expect(policies).toEqual({
      ServerInfo: CachePolicy.NetworkOnly,
      Bootstrap: CachePolicy.NetworkOnly,
      Libraries: CachePolicy.NetworkOnly,
      RememberedProfiles: CachePolicy.NetworkOnly,
      MyDevices: CachePolicy.NetworkOnly,
      WorksById: CachePolicy.NetworkOnly,
      MySmartMarks: CachePolicy.NetworkOnly,
      PreparedVersions: CachePolicy.NetworkOnly,
      SmartMarksForWork: CachePolicy.NetworkOnly,
      ServerActivity: CachePolicy.NetworkOnly,
      DiscoveryStatus: CachePolicy.NetworkOnly,
      Discover: CachePolicy.NetworkOnly,
      DiscoverSearch: CachePolicy.NetworkOnly,
      RequestPolicy: CachePolicy.NetworkOnly,
      MyRequests: CachePolicy.NetworkOnly,
      Watchlist: CachePolicy.NetworkOnly,
      RequestPreferences: CachePolicy.NetworkOnly,
      UnreadNotifications: CachePolicy.NetworkOnly,
      Notifications: CachePolicy.NetworkOnly,
      ReportingAllowed: CachePolicy.NetworkOnly,
      OpenProblemReport: CachePolicy.NetworkOnly,
      ListeningPlace: CachePolicy.NetworkOnly,
      WatchSyncItems: CachePolicy.NetworkOnly,
      Home: CachePolicy.CacheAndNetwork,
      CategoryShelves: CachePolicy.CacheAndNetwork,
      CategoryWorks: CachePolicy.CacheAndNetwork,
      LibraryWorks: CachePolicy.CacheAndNetwork,
      WorkSections: CachePolicy.CacheAndNetwork,
      Collections: CachePolicy.CacheAndNetwork,
      Search: CachePolicy.NoCache,
      WorkDetail: CachePolicy.CacheAndNetwork,
      MediaFiles: CachePolicy.CacheAndNetwork,
      ChildPage: CachePolicy.CacheAndNetwork,
      DiscoverHome: CachePolicy.CacheAndNetwork,
      DiscoverTitle: CachePolicy.CacheAndNetwork,
      DiscoverPerson: CachePolicy.CacheAndNetwork,
      AudiobookShelf: CachePolicy.CacheAndNetwork,
      AudiobookGroups: CachePolicy.CacheAndNetwork,
      BookExtras: CachePolicy.CacheAndNetwork,
      TagWorks: CachePolicy.CacheAndNetwork,
      LibraryPerson: CachePolicy.CacheAndNetwork,
      WorkCrumb: CachePolicy.CacheOrNetwork,
      HeroWork: CachePolicy.CacheOrNetwork,
      DiscoverBrowseBy: CachePolicy.CacheOrNetwork,
      DiscoverChoices: CachePolicy.CacheOrNetwork,
      // Music: what a queue and a track's file say now, else what pages draw from the cache first.
      MyPlayQueues: CachePolicy.NetworkOnly,
      PlayQueue: CachePolicy.NetworkOnly,
      TrackFiles: CachePolicy.NetworkOnly,
      TrackWaveform: CachePolicy.NetworkOnly,
      MusicTrackSearch: CachePolicy.NetworkOnly,
      MusicSeedSearch: CachePolicy.NetworkOnly,
      // Devices come and go.
      MusicConnectDevices: CachePolicy.NetworkOnly,
      MusicHome: CachePolicy.CacheAndNetwork,
      // Walks every track: kept for the session.
      MusicRadioChoices: CachePolicy.CacheOrNetwork,
      MusicBrowseFacets: CachePolicy.CacheOrNetwork,
      MusicTrackFacets: CachePolicy.CacheOrNetwork,
      MusicSimilarTracks: CachePolicy.CacheOrNetwork,
      MusicArtists: CachePolicy.CacheAndNetwork,
      MusicAlbums: CachePolicy.CacheAndNetwork,
      MusicTracks: CachePolicy.CacheAndNetwork,
      MusicAlbumPage: CachePolicy.CacheAndNetwork,
      MusicAlbumTracks: CachePolicy.CacheAndNetwork,
      MusicArtistPage: CachePolicy.CacheAndNetwork,
      MusicArtistAlbums: CachePolicy.CacheAndNetwork,
      MusicPlaylists: CachePolicy.CacheAndNetwork,
      MusicPlaylist: CachePolicy.CacheAndNetwork,
      MyListening: CachePolicy.CacheAndNetwork,
      MusicAlbumsById: CachePolicy.CacheOrNetwork,
      MusicTrackFormat: CachePolicy.CacheOrNetwork,
      TrackEditions: CachePolicy.CacheOrNetwork,
      TrackTags: CachePolicy.CacheOrNetwork,
      MusicTransition: CachePolicy.CacheOrNetwork,
      TrackLyrics: CachePolicy.CacheOrNetwork,
      HiddenTracks: CachePolicy.NetworkOnly,
      MusicSharedPlaylists: CachePolicy.CacheAndNetwork,
      SearchPlaylists: CachePolicy.NetworkOnly,
      PlaylistShareContacts: CachePolicy.NetworkOnly,
      ShareDirectory: CachePolicy.NetworkOnly,
    });
  });
});

// ---- the client -----------------------------------------------------------------

const work = (id: string, title: string, played = false, parentId: string | null = null) => ({
  __typename: "Work", id, kind: "MOVIE", parentId, seriesId: null, libraryId: "lib", title, originalTitle: null, sortTitle: title, year: 2008, communityRating: null,
  indexNumber: null, indexEnd: null, parentIndex: null, runtimeMs: 1000, indexing: null, images: [],
  userData: { __typename: "UserData", played, positionMs: 0, favorite: false, playbackSpeed: null },
});
const detail = (id: string, title: string, played = false) => ({
  work: { ...work(id, title, played), seriesTitle: null, externalIds: [], overview: null, tagline: null, credits: [], tags: [], ratings: [] },
  editions: [],
});
const children = (works: ReturnType<typeof work>[]) => ({
  works: { __typename: "WorkConnection", nodes: works.map((item) => ({ ...item, overview: null })), pageInfo: { __typename: "PageInfo", hasNextPage: false, endCursor: null } },
});
const userData = (played: boolean) => ({ __typename: "UserData", played, positionMs: 0, favorite: false, hidden: false, playbackSpeed: null });

/** The server: what each operation answers, by name, and every request it heard. */
const server = {
  answers: {} as Record<string, (variables: any, authorization: string) => Response | Promise<Response>>,
  heard: [] as string[],
  urls: [] as string[],
};
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
const data = (body: unknown) => json({ data: body });

const mounted: (() => void)[] = [];
function mount<T>(make: () => T): { query: T; dispose: () => void } {
  const entry = mountQuery(make);
  mounted.push(entry.dispose);
  return entry;
}

/** Settle what's in flight: a response, Houdini's dispatch, and Svelte's effects. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  tokens.access = "first";
  tokens.viewer = "first";
  tokens.url = "http://tv.test:28793/graphql";
  tokens.refreshes = 0;
  server.answers = {};
  server.heard = [];
  server.urls = [];
  resetCache();
  vi.stubGlobal("fetch", async (url: string, init: RequestInit) => {
    const body = JSON.parse(init.body as string);
    server.heard.push(body.operationName);
    server.urls.push(url);
    return server.answers[body.operationName]!(body.variables, (init.headers as Record<string, string>).Authorization ?? "");
  });
});

afterEach(() => {
  while (mounted.length) mounted.pop()!();
  vi.unstubAllGlobals();
});

describe("createQuery", () => {
  it("paints from the cache at once, then from the network", async () => {
    server.answers.WorkDetail = ({ id }) => data(detail(id, "Big Buck Bunny"));
    const first = mount(() => createQuery(WORK_DETAIL, () => ({ id: "w1" })));
    await settle();
    expect(first.query.data()?.work?.title).toBe("Big Buck Bunny");
    first.dispose();

    server.answers.WorkDetail = ({ id }) => data(detail(id, "Big Buck Bunny (2008)"));
    const second = mount(() => createQuery(WORK_DETAIL, () => ({ id: "w1" })));
    expect(second.query.data()?.work?.title).toBe("Big Buck Bunny");
    expect(second.query.fetching()).toBe(true);
    await settle();
    expect(second.query.data()?.work?.title).toBe("Big Buck Bunny (2008)");
    expect(second.query.fetching()).toBe(false);
  });

  it("holds while its variables are null, with nothing to show", async () => {
    server.answers.WorkDetail = ({ id }) => data(detail(id, `Title ${id}`));
    const id = queryId("w1");
    const { query } = mount(() => createQuery(WORK_DETAIL, () => (id.get() ? { id: id.get()! } : null)));
    await settle();
    expect(query.data()?.work?.title).toBe("Title w1");

    id.set(null);
    expect(query.data()).toBeUndefined();
    expect(query.fetching()).toBe(false);
    await settle();
    expect(server.heard).toEqual(["WorkDetail"]);
  });

  it("keeps what's on screen when the network fails, and says why", async () => {
    server.answers.WorkDetail = ({ id }) => data(detail(id, "Sintel"));
    const { query } = mount(() => createQuery(WORK_DETAIL, () => ({ id: "w1" })));
    await settle();
    server.answers.WorkDetail = () => json({ errors: [{ message: "database is locked" }] });
    await query.refetch();
    expect(query.data()?.work?.title).toBe("Sintel");
    expect(query.error()).toBe("database is locked");
  });

  it("shows a new viewer nothing of the last one's, even an answer still on its way", async () => {
    let answer!: () => void;
    server.answers.WorkDetail = ({ id }) => new Promise((resolve) => { answer = () => resolve(data(detail(id, "Theirs"))); });
    const { query } = mount(() => createQuery(WORK_DETAIL, () => ({ id: "w1" })));
    await settle();

    const late = answer;
    resetCache();
    late();
    await settle();
    expect(query.data()).toBeUndefined();

    answer();
    await settle();
    expect(query.data()?.work?.title).toBe("Theirs");
    resetCache();
    expect(query.data()).toBeUndefined();
  });

  it("redraws a work wherever it's shown when a mutation changes its play state", async () => {
    server.answers.WorkDetail = ({ id }) => data(detail(id, "Elephants Dream"));
    server.answers.MarkPlayed = () => data({ markPlayed: userData(true) });
    const { query } = mount(() => createQuery(WORK_DETAIL, () => ({ id: "w1" })));
    await settle();
    expect(query.data()?.work?.userData?.played).toBe(false);

    await request(MARK_PLAYED, { id: "w1" });
    await settle();
    expect(query.data()?.work?.userData?.played).toBe(true);
    expect(server.heard).toEqual(["WorkDetail", "MarkPlayed"]);
  });
});

describe("request", () => {
  it("answers from the cache where its policy allows, and refreshes it behind", async () => {
    server.answers.WorkDetail = ({ id }) => data(detail(id, "Spring"));
    expect((await request(WORK_DETAIL, { id: "w1" })).work?.title).toBe("Spring");

    server.answers.WorkDetail = ({ id }) => data(detail(id, "Spring (2019)"));
    expect((await request(WORK_DETAIL, { id: "w1" })).work?.title).toBe("Spring");
    await settle();
    expect(server.heard).toEqual(["WorkDetail", "WorkDetail"]);
    expect((await lookup(WORK_DETAIL, { id: "w1" })).work?.title).toBe("Spring (2019)");
    expect(server.heard).toHaveLength(2);
  });

  it("asks again for a series' seasons and episodes once it's marked", async () => {
    const episode = work("e1", "Llama Drama", false, "s1");
    server.answers.ChildPage = () => data(children([episode]));
    server.answers.MarkPlayed = () => data({ markPlayed: userData(true) });
    const season = { library: "lib", parent: "s1", after: null };
    await lookup(CHILD_PAGE, season);
    await lookup(CHILD_PAGE, season);
    expect(server.heard).toEqual(["ChildPage"]);

    await request(MARK_PLAYED, { id: "s1" });
    server.answers.ChildPage = () => data(children([{ ...episode, userData: userData(true) }]));
    expect((await lookup(CHILD_PAGE, season)).works.nodes[0]?.userData?.played).toBe(true);
    expect(server.heard).toEqual(["ChildPage", "MarkPlayed", "ChildPage"]);
  });

  it("refreshes active descendants but keeps other series cached", async () => {
    const series = { library: "lib", parent: "series" };
    const season = { library: "lib", parent: "season", after: "page-2" };
    const other = { library: "lib", parent: "other" };
    const nodes = { series: work("season", "Season", false, "series"), season: work("episode", "Episode", false, "season"), other: work("other-episode", "Other", false, "other") };
    let marked = false;
    server.answers.ChildPage = ({ parent }: { parent: keyof typeof nodes }) => data(children([{ ...nodes[parent], userData: userData(marked && parent !== "other") }]));
    server.answers.WorkDetail = ({ id }) => data(detail(id, "Episode", marked));
    server.answers.MarkPlayed = () => { marked = true; return data({ markPlayed: userData(true) }); };
    await Promise.all([lookup(CHILD_PAGE, series), lookup(CHILD_PAGE, season), lookup(CHILD_PAGE, other)]);
    const { query } = mount(() => createQuery(WORK_DETAIL, () => ({ id: "episode" })));
    await settle();
    expect(query.data()?.work?.userData?.played).toBe(false);

    await request(MARK_PLAYED, { id: "series" });
    await settle();
    expect(query.data()?.work?.userData?.played).toBe(true);
    expect((await lookup(CHILD_PAGE, season)).works.nodes[0]?.userData?.played).toBe(true);
    expect((await lookup(CHILD_PAGE, series)).works.nodes[0]?.userData?.played).toBe(true);
    expect((await lookup(CHILD_PAGE, other)).works.nodes[0]?.userData?.played).toBe(false);
    expect(server.heard.filter((name) => name === "ChildPage")).toHaveLength(5);
  });

  it("does not dispatch or retry a request after its caller has moved on", async () => {
    let active = true;
    const isCurrent = () => active;
    const queued = request(WORKS_BY_ID, { ids: ["w1"] }, { isCurrent });
    active = false;
    await expect(queued).rejects.toThrow("no longer current");
    expect(server.heard).toEqual([]);

    active = true;
    let release!: (response: Response) => void;
    const sent = new Promise<void>((resolve) => {
      server.answers.WorksById = () => new Promise((finish) => { release = finish; resolve(); });
    });
    const inFlight = request(WORKS_BY_ID, { ids: ["w1"] }, { isCurrent });
    await sent;
    active = false;
    release(json({ errors: [{ message: "Token expired" }] }));
    await expect(inFlight).rejects.toThrow("no longer current");
    expect(tokens.refreshes).toBe(0);
    expect(server.heard).toEqual(["WorksById"]);
  });

  it("does not refresh on a noRefresh request or after its viewer or server has changed", async () => {
    server.answers.ServerInfo = () => new Response(null, { status: 401 });
    await expect(request(SERVER_INFO, {}, { noRefresh: true })).rejects.toMatchObject({ name: "ApiError" });
    expect(tokens.refreshes).toBe(0);

    let release!: (response: Response) => void;
    const sent = new Promise<void>((resolve) => {
      server.answers.WorksById = () => new Promise((finish) => { release = finish; resolve(); });
    });
    const old = request(WORKS_BY_ID, { ids: ["w1"] });
    await sent;
    tokens.viewer = tokens.access = "second";
    tokens.url = "http://next.test:28793/graphql";
    release(new Response(null, { status: 401 }));
    await expect(old).rejects.toThrow("no longer current");
    expect(tokens.refreshes).toBe(0);
    server.answers.WorksById = ({ ids }, auth) => data({ worksById: ids.map((id: string) => work(id, auth)) });
    expect((await request(WORKS_BY_ID, { ids: ["w1"] })).worksById[0]?.title).toBe("Bearer second");
    expect(server.urls).toEqual(["http://tv.test:28793/graphql", "http://tv.test:28793/graphql", "http://next.test:28793/graphql"]);
  });

  it("keeps a late play-state mutation out of the next viewer's cache", async () => {
    let release!: (response: Response) => void;
    const sent = new Promise<void>((resolve) => {
      server.answers.SetFavorite = () => new Promise((finish) => { release = finish; resolve(); });
    });
    const old = request(SET_FAVORITE, { id: "w1", favorite: true });
    await sent;
    tokens.viewer = tokens.access = "second";
    resetCache();
    server.answers.WorkDetail = ({ id }) => data(detail(id, "Second viewer"));
    const { query } = mount(() => createQuery(WORK_DETAIL, () => ({ id: "w1" })));
    await settle();
    release(data({ setFavorite: { ...userData(false), favorite: true } }));
    await old;
    expect(query.data()?.work?.userData?.favorite).toBe(false);
    expect((await lookup(WORK_DETAIL, { id: "w1" })).work?.userData?.favorite).toBe(false);
  });

  it("refreshes a refused token once and tries again", async () => {
    server.answers.WorksById = ({ ids }, authorization) => (authorization === "Bearer second" ? data({ worksById: ids.map((id: string) => work(id, "Sintel")) }) : json({ errors: [{ message: "Token expired" }] }));
    expect((await request(WORKS_BY_ID, { ids: ["w1"] })).worksById[0]?.title).toBe("Sintel");
    expect(tokens.refreshes).toBe(1);

    server.answers.WorksById = () => new Response("", { status: 401 });
    await expect(request(WORKS_BY_ID, { ids: ["w1"] })).rejects.toThrow("The server returned 401.");
    expect(tokens.refreshes).toBe(2);
  });

  it("tells a refusal from an unreachable server", async () => {
    server.answers.WorksById = () => json({ errors: [{ message: "not found", extensions: { code: "NOT_FOUND" } }] });
    await expect(request(WORKS_BY_ID, { ids: ["w1"] })).rejects.toMatchObject({ name: "ApiError", message: "not found", codes: ["NOT_FOUND"] });

    server.answers.WorksById = () => { throw new TypeError("Failed to fetch"); };
    await expect(request(WORKS_BY_ID, { ids: ["w1"] })).rejects.toMatchObject({ name: "Error", message: expect.stringContaining("could not reach") });
  });
});
