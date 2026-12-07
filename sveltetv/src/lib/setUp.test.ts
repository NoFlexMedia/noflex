// SPDX-License-Identifier: AGPL-3.0-only

import { beforeEach, describe, expect, it, vi } from "vitest";

const state = vi.hoisted(() => ({
  origin: null as string | null,
  app: { phase: "connect", profiles: [] as unknown[] },
  connected: [] as string[],
  approved: true,
}));

vi.mock("$lib/session.svelte.js", () => ({
  app: state.app,
  connect: async (origin: string) => { state.connected.push(origin); state.origin = origin; state.app.phase = "auth"; },
  checkDeviceCode: async () => { if (state.approved) state.app.phase = "app"; return state.approved; },
}));
vi.mock("$lib/tokens.js", () => ({
  normalizeOrigin: (input: string) => input.replace(/\/+$/, ""),
  serverOrigin: () => state.origin,
}));
vi.mock("$lib/ui.svelte.js", () => ({ toast: () => {} }));
vi.mock("$lib/host.js", () => ({ host: {} }));

const { receiveSetUp } = await import("$lib/setUp.svelte.js");

beforeEach(() => {
  state.origin = null;
  state.app.phase = "connect";
  state.app.profiles = [];
  state.connected = [];
  state.approved = true;
});

describe("receiveSetUp", () => {
  it("connects to the phone's server and signs in with its code", async () => {
    expect(await receiveSetUp({ server: "https://noflex.example/", code: "ABC123" })).toBeNull();
    expect(state.connected).toEqual(["https://noflex.example"]);
    expect(state.app.phase).toBe("app");
  });

  it("never moves a TV someone is signed in on to another server", async () => {
    state.origin = "https://home.example";
    state.app.phase = "auth";
    state.app.profiles = [{ id: "1" }];
    expect(await receiveSetUp({ server: "https://elsewhere.example", code: "ABC123" })).toMatch(/another server/);
    expect(state.connected).toEqual([]);
  });

  it("adds someone on the server the TV already uses", async () => {
    state.origin = "https://home.example";
    state.app.phase = "auth";
    state.app.profiles = [{ id: "1" }];
    expect(await receiveSetUp({ server: "https://home.example", code: "ABC123" })).toBeNull();
    expect(state.connected).toEqual([]);
  });

  it("says so when the code doesn't sign it in", async () => {
    state.approved = false;
    expect(await receiveSetUp({ server: "https://noflex.example", code: "NOPE00" })).toMatch(/couldn’t sign in/);
  });
});
