// SPDX-License-Identifier: AGPL-3.0-only

import { afterEach, describe, expect, it, vi } from "vitest";
import { findLocalRoute } from "$lib/localRoute.js";

const ID = "0193f5b2-2f4e-7c3a-9d1e-5b6a7c8d9e0f";

/** Answers `serverInfo { id }` for each origin in `ids`; anywhere else is unreachable. */
function network(ids: Record<string, string>): void {
  vi.stubGlobal("fetch", async (url: string) => {
    const id = ids[url.replace(/\/graphql$/, "")];
    if (!id) throw new TypeError("Failed to fetch");
    return { ok: true, json: async () => ({ data: { serverInfo: { id } } }) };
  });
}

afterEach(() => { vi.unstubAllGlobals(); });

describe("finding the local route", () => {
  it("takes the first URL, in the server's order, that answers as the server", async () => {
    network({ "http://172.17.0.2:28793": "another-server", "http://192.168.1.5:28793": ID, "http://10.0.0.7:28793": ID });
    const urls = ["http://172.17.0.2:28793", "http://172.30.0.9:28793", "http://192.168.1.5:28793", "http://10.0.0.7:28793"];
    expect(await findLocalRoute(ID, urls, false)).toBe("http://192.168.1.5:28793");
  });

  it("finds none where nothing answers as the server, or without an id", async () => {
    network({ "http://192.168.1.5:28793": "another-server" });
    expect(await findLocalRoute(ID, ["http://192.168.1.5:28793"], false)).toBeNull();
    expect(await findLocalRoute("", ["http://192.168.1.5:28793"], false)).toBeNull();
  });

  it("leaves plain HTTP alone from a page served over HTTPS", async () => {
    network({ "http://192.168.1.5:28793": ID, "https://nas.lan": ID });
    expect(await findLocalRoute(ID, ["http://192.168.1.5:28793"], true)).toBeNull();
    expect(await findLocalRoute(ID, ["http://192.168.1.5:28793", "https://nas.lan"], true)).toBe("https://nas.lan");
  });
});
