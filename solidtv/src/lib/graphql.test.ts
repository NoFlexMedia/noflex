// SPDX-License-Identifier: AGPL-3.0-only

import { readFileSync } from "node:fs";
import { stringifyDocument } from "@urql/core";
import { buildSchema, parse, validate } from "graphql";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const tokens = vi.hoisted(() => ({ access: "first", refreshes: 0 }));
vi.mock("$lib/tokens.js", () => ({
  graphqlUrl: () => "http://tv.test:28793/graphql",
  currentAccessToken: () => tokens.access,
  authHeaders: () => ({ Authorization: `Bearer ${tokens.access}` }),
  hasSession: () => true,
  refreshAccessToken: async () => { tokens.refreshes++; tokens.access = "second"; },
}));

import * as documents from "$lib/graphql/documents.js";
import { CHILD_PAGE, MARK_PLAYED, WORK_DETAIL, WORKS_BY_ID } from "$lib/graphql/documents.js";
import { POLICIES } from "$lib/graphql/policies.js";
import { createQuery, lookup, request, resetCache } from "$lib/graphql.js";

const schema = buildSchema(readFileSync(new URL("../../../backend/crates/noflex-graphql/tests/snapshots/schema.graphql", import.meta.url), "utf8"));

describe("documents", () => {
  for (const [name, document] of Object.entries(documents)) {
    it(`${name} is valid against the server's schema`, () => {
      expect(validate(schema, parse(stringifyDocument(document))).map((error) => error.message)).toEqual([]);
    });
  }

  it("each query has a policy, and each policy a query", () => {
    const queries = Object.values(documents).flatMap((document) => document.definitions.flatMap((definition) => (definition.kind === "OperationDefinition" && definition.operation === "query" ? [definition.name!.value] : [])));
    expect(Object.keys(POLICIES).sort()).toEqual(queries.sort());
  });

  // A change here changes what the TV shows while it waits, and how often it asks: make it on purpose.
  it("reads each query as it was decided", () => {
    expect(POLICIES).toEqual({
      ServerInfo: "network-only",
      Bootstrap: "network-only",
      Libraries: "network-only",
      RememberedProfiles: "network-only",
      MyDevices: "network-only",
      WorksById: "network-only",
      MySmartMarks: "network-only",
      PreparedVersions: "network-only",
      SmartMarksForWork: "network-only",
      LiveGuide: "network-only",
      ServerActivity: "network-only",
      Home: "cache-and-network",
      CategoryShelves: "cache-and-network",
      CategoryWorks: "cache-and-network",
      LibraryWorks: "cache-and-network",
      Collections: "cache-and-network",
      Search: "cache-and-network",
      WorkDetail: "cache-and-network",
      MediaFiles: "cache-and-network",
      ChildPage: "cache-and-network",
      LiveChannels: "cache-and-network",
      WorkCrumb: "cache-first",
    });
  });
});

// ---- the client -----------------------------------------------------------------

const work = (id: string, title: string, played = false, parentId: string | null = null) => ({
  __typename: "Work", id, kind: "MOVIE", parentId, seriesId: null, libraryId: "lib", title, year: 2008, communityRating: null,
  indexNumber: null, indexEnd: null, parentIndex: null, runtimeMs: 1000, indexing: null, images: [],
  userData: { __typename: "UserData", played, positionMs: 0, favorite: false },
});
const detail = (id: string, title: string, played = false) => ({
  work: { ...work(id, title, played), overview: null, tagline: null, credits: [], tags: [], ratings: [] },
  editions: [],
});
const children = (works: ReturnType<typeof work>[]) => ({
  works: { __typename: "WorkConnection", nodes: works.map((item) => ({ ...item, overview: null })), pageInfo: { __typename: "PageInfo", hasNextPage: false, endCursor: null } },
});
const userData = (played: boolean) => ({ __typename: "UserData", played, positionMs: 0, favorite: false });

/** The server: what each operation answers, by name, and every request it heard. */
const server = {
  answers: {} as Record<string, (variables: any, authorization: string) => Response | Promise<Response>>,
  heard: [] as string[],
};
const json = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
const data = (body: unknown) => json({ data: body });

const mounted: (() => void)[] = [];
function mount<T>(make: () => T): { query: T; dispose: () => void } {
  return createRoot((dispose) => {
    mounted.push(dispose);
    return { query: make(), dispose };
  });
}

/** Settle what's in flight: a response, urql's dispatch, Solid's effects. */
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  tokens.access = "first";
  tokens.refreshes = 0;
  server.answers = {};
  server.heard = [];
  resetCache();
  vi.stubGlobal("fetch", async (_url: string, init: RequestInit) => {
    const body = JSON.parse(init.body as string);
    server.heard.push(body.operationName);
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
    const [id, setId] = createSignal<string | null>("w1");
    const { query } = mount(() => createQuery(WORK_DETAIL, () => (id() ? { id: id()! } : null)));
    await settle();
    expect(query.data()?.work?.title).toBe("Title w1");

    setId(null);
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
