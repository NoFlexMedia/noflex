// SPDX-License-Identifier: AGPL-3.0-only

import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("$lib/tokens.js", () => ({
  currentAccessToken: () => "home-token",
  graphqlUrl: () => "http://home.test:28793/graphql",
}));

import { listLinkedServers, setLinkedServers, syncWatchState } from "$lib/sync.svelte.js";

describe("syncWatchState", () => {
  afterEach(() => {
    setLinkedServers([]);
    vi.unstubAllGlobals();
  });

  it("carries items both ways for enabled servers and updates syncedUntil", async () => {
    const requests: { url: string; auth: string | null; body: Record<string, any> }[] = [];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const headers = new Headers(init?.headers);
        const body = JSON.parse(String(init?.body ?? "{}"));
        requests.push({ url, auth: headers.get("Authorization"), body });
        const query = String(body.query ?? "");
        if (query.includes("watchSyncItems")) {
          const items = url.startsWith("http://home.test")
            ? [
                {
                  __typename: "WatchSyncItem",
                  externalIds: [{ __typename: "ExternalId", namespace: "tmdb", value: "100" }],
                  season: null,
                  episode: null,
                  played: true,
                  positionMs: null,
                  lastPlayed: "2026-12-01T12:00:00Z",
                },
              ]
            : [
                {
                  __typename: "WatchSyncItem",
                  externalIds: [{ __typename: "ExternalId", namespace: "tmdb", value: "200" }],
                  season: 1,
                  episode: 2,
                  played: false,
                  positionMs: 45000,
                  lastPlayed: "2026-12-02T12:00:00Z",
                },
              ];
          return new Response(JSON.stringify({ data: { watchSyncItems: items } }), { status: 200 });
        }
        if (query.includes("syncWatchState")) {
          return new Response(JSON.stringify({ data: { syncWatchState: true } }), { status: 200 });
        }
        return new Response(JSON.stringify({ data: { updateLinkedServer: { id: "s1" } } }), {
          status: 200,
        });
      }),
    );

    setLinkedServers([
      {
        id: "s1",
        origin: "http://peer.test:28793/",
        name: "Peer",
        apiKey: "peer-key",
        syncEnabled: true,
        syncedUntil: "2026-11-01T00:00:00Z",
      },
      {
        id: "s2",
        origin: "http://disabled.test:28793",
        name: "Disabled",
        apiKey: "disabled-key",
        syncEnabled: false,
        syncedUntil: null,
      },
      {
        id: "s3",
        origin: "http://nokey.test:28793",
        name: "No Key",
        apiKey: "",
        syncEnabled: true,
        syncedUntil: null,
      },
    ]);

    await syncWatchState();

    expect(requests.some((r) => r.url.includes("disabled.test") || r.url.includes("nokey.test"))).toBe(
      false,
    );
    const peerPush = requests.find(
      (r) => r.url === "http://peer.test:28793/graphql" && String(r.body.query).includes("syncWatchState"),
    );
    expect(peerPush?.auth).toBe("Bearer peer-key");
    expect(peerPush?.body.variables.items).toEqual([
      {
        externalIds: [{ namespace: "tmdb", value: "100" }],
        season: null,
        episode: null,
        played: true,
        positionMs: null,
        lastPlayed: "2026-12-01T12:00:00Z",
      },
    ]);

    const homePush = requests.find(
      (r) => r.url === "http://home.test:28793/graphql" && String(r.body.query).includes("syncWatchState"),
    );
    expect(homePush?.auth).toBe("Bearer home-token");
    expect(homePush?.body.variables.items).toHaveLength(1);

    const markSynced = requests.find(
      (r) =>
        r.url === "http://home.test:28793/graphql" &&
        String(r.body.query).includes("updateLinkedServer"),
    );
    expect(markSynced?.body.variables.id).toBe("s1");
    expect(listLinkedServers()[0]?.syncedUntil).not.toBe("2026-11-01T00:00:00Z");
  });
});
