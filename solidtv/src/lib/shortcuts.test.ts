// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import { addressShortcuts } from "$lib/shortcuts.js";

describe("addressShortcuts", () => {
  it("starts with a scheme or a home network's prefix", () => {
    expect(addressShortcuts("")).toEqual(["https://", "http://", "192.168."]);
    expect(addressShortcuts("https://")).toEqual(["192.168."]);
  });

  it("offers an ending for a name until it has one", () => {
    expect(addressShortcuts("https://noflex.example")).toEqual([".com", ".net", ".org", ".local"]);
    expect(addressShortcuts("nas")).toContain(".local");
    expect(addressShortcuts("noflex.example.COM")).toEqual([]);
  });

  it("has nothing to add to an address, a port or a path", () => {
    expect(addressShortcuts("192.168.1.20")).toEqual([]);
    expect(addressShortcuts("nas.local:28793")).toEqual([]);
    expect(addressShortcuts("example.com/noflex")).toEqual([]);
  });
});
