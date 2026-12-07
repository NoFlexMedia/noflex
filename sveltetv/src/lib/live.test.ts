// SPDX-License-Identifier: AGPL-3.0-only

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const tokens = vi.hoisted(() => ({ access: "first", refreshedFrom: [] as (string | null | undefined)[] }));
vi.mock("$lib/tokens.js", () => ({
  graphqlUrl: () => "http://tv.test:28793/graphql",
  currentAccessToken: () => tokens.access,
  authHeaders: () => ({ Authorization: `Bearer ${tokens.access}` }),
  refreshAccessToken: async (stale?: string | null) => { tokens.refreshedFrom.push(stale); tokens.access = "second"; },
}));

import { DEVICE_COMMANDS, SERVER_ACTIVITY_UPDATES } from "$lib/graphql/documents.js";
import { subscribe } from "$lib/live.js";

/** The server's end of a `graphql-transport-ws` socket, enough of a browser WebSocket for `graphql-ws`. */
class FakeSocket {
  static CONNECTING = 0;
  static OPEN = 1;
  static CLOSING = 2;
  static CLOSED = 3;
  static all: FakeSocket[] = [];
  readyState = FakeSocket.CONNECTING;
  protocol = "graphql-transport-ws";
  sent: any[] = [];
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: ((event: { code: number; reason: string; wasClean: boolean }) => void) | null = null;
  onerror: ((event: unknown) => void) | null = null;

  constructor(readonly url: string) {
    FakeSocket.all.push(this);
    setTimeout(() => { this.readyState = FakeSocket.OPEN; this.onopen?.(); });
  }
  send(data: string) { this.sent.push(JSON.parse(data)); }
  close(code = 1000, reason = "") { this.drop(code, reason); }
  drop(code: number, reason = "") {
    if (this.readyState === FakeSocket.CLOSED) return;
    this.readyState = FakeSocket.CLOSED;
    this.onclose?.({ code, reason, wasClean: true });
  }
  push(message: object) { this.onmessage?.({ data: JSON.stringify(message) }); }
  subscriptions() { return this.sent.filter((message) => message.type === "subscribe"); }
}

beforeEach(() => {
  FakeSocket.all = [];
  tokens.access = "first";
  tokens.refreshedFrom = [];
  vi.stubGlobal("WebSocket", FakeSocket);
});

afterEach(() => { vi.unstubAllGlobals(); });

/** The `index`th socket opened, once it has sent its `connection_init`. */
async function opened(index: number): Promise<FakeSocket> {
  await vi.waitFor(() => expect(FakeSocket.all[index]?.sent.some((message) => message.type === "connection_init")).toBe(true), { timeout: 3000 });
  return FakeSocket.all[index]!;
}

/** Accept the `index`th socket, and return it once `count` subscriptions are on it. */
async function accepted(index: number, count: number): Promise<FakeSocket> {
  const socket = await opened(index);
  socket.push({ type: "connection_ack" });
  await vi.waitFor(() => expect(socket.subscriptions()).toHaveLength(count));
  return socket;
}

describe("subscriptions", () => {
  it("share one socket, and resume on the next when it drops", async () => {
    const activity: any[] = [];
    const commands: any[] = [];
    const live: boolean[] = [];
    const stops = [
      subscribe(SERVER_ACTIVITY_UPDATES, {}, (data) => activity.push(data), (value) => live.push(value)),
      subscribe(DEVICE_COMMANDS, { device: "tv" }, (data) => commands.push(data)),
    ];

    const socket = await accepted(0, 2);
    expect(FakeSocket.all).toHaveLength(1);
    expect(socket.url).toBe("ws://tv.test:28793/graphql/ws");
    expect(socket.sent[0].payload).toEqual({ Authorization: "Bearer first" });
    const [a, b] = socket.subscriptions();
    expect(a.payload).toMatchObject({ operationName: SERVER_ACTIVITY_UPDATES.name, query: SERVER_ACTIVITY_UPDATES.raw });
    expect(b.payload).toMatchObject({ operationName: DEVICE_COMMANDS.name, query: DEVICE_COMMANDS.raw, variables: { device: "tv" } });

    socket.push({ id: a.id, type: "next", payload: { data: { serverActivity: { playing: 1 } } } });
    socket.push({ id: b.id, type: "next", payload: { data: { deviceCommands: { kind: "PAUSE" } } } });
    expect(activity).toEqual([{ serverActivity: { playing: 1 } }]);
    expect(commands).toEqual([{ deviceCommands: { kind: "PAUSE" } }]);
    expect(live).toEqual([true]);

    socket.drop(1006);
    expect(live).toEqual([true, false]);
    const again = await accepted(1, 2);

    for (const stop of stops) stop();
    await vi.waitFor(() => expect(again.readyState).toBe(FakeSocket.CLOSED));
  });

  it("don't count a subscription the server rejects, and ask again later", async () => {
    const data: any[] = [];
    const live: boolean[] = [];
    const stop = subscribe(DEVICE_COMMANDS, { device: "not-a-uuid" }, (value) => data.push(value), (value) => live.push(value));
    const socket = await accepted(0, 1);
    const [first] = socket.subscriptions();
    socket.push({ id: first.id, type: "next", payload: { data: null, errors: [{ message: "Failed to parse \"UUID\"" }] } });
    socket.push({ id: first.id, type: "complete" });

    // Its own socket went with it, idle: the next try opens another.
    await accepted(1, 1);
    expect(data).toEqual([]);
    expect(live).toEqual([]);

    stop();
  });

  it("take a fresh token when the server refuses the socket", async () => {
    const live: boolean[] = [];
    const stop = subscribe(SERVER_ACTIVITY_UPDATES, {}, () => {}, (value) => live.push(value));
    (await opened(0)).drop(4403, "Forbidden");

    const socket = await accepted(1, 1);
    expect(tokens.refreshedFrom).toEqual(["first"]);
    expect(socket.sent[0].payload).toEqual({ Authorization: "Bearer second" });
    expect(live).toEqual([]);

    stop();
  });
});
