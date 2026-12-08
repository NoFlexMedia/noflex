// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it, vi } from "vitest";

vi.mock("$lib/ui.svelte.js", () => ({ toast: () => {} }));
import { forgetViewer, noteRequest, requestFor, requestNote, watchable } from "$lib/requests.svelte.js";
import type { RequestChip } from "$lib/types.js";

const ids = [{ namespace: "tmdb", value: "tv/1396" }, { namespace: "tvdb", value: "81189" }];
const chip = (change: Partial<RequestChip>): RequestChip => ({
  __typename: "MediaRequest", id: "r1", kind: "SERIES", title: "Breaking Bad", year: 2008, status: "PENDING", progress: null,
  quality: "STANDARD", seasons: [], monitorFuture: true, mine: true, origin: "NOFLEX", onBehalf: false, canCancel: true, updatedAt: "2026-12-01T00:00:00Z",
  externalIds: ids.map((id) => ({ __typename: "ExternalId", ...id, label: id.namespace, url: null })), ...change,
} as RequestChip);

describe("requestFor", () => {
  it("prefers what the server pushed since the title was read, matched on any id", () => {
    try {
      const read = chip({ updatedAt: "2026-12-01T00:00:00Z" });
      expect(requestFor({ kind: "SERIES", externalIds: [ids[1]!], request: read })).toBe(read);
      const later = chip({ status: "DOWNLOADING", updatedAt: "2026-12-02T00:00:00Z", externalIds: [{ namespace: "tvdb", value: "81189", label: "TheTVDB", url: null }] });
      noteRequest(later);
      expect(requestFor({ kind: "SERIES", externalIds: [ids[1]!], request: read })?.status).toBe("DOWNLOADING");
      // A film sharing an id with a series is another title.
      expect(requestFor({ kind: "MOVIE", externalIds: ids })).toBeNull();
      // An older push doesn't undo what the page read since.
      const newer = chip({ id: "r2", status: "AVAILABLE", updatedAt: "2026-12-03T00:00:00Z" });
      expect(requestFor({ kind: "SERIES", externalIds: ids, request: newer })).toBe(newer);
      noteRequest(chip({ status: "CANCELLED", updatedAt: "2026-12-04T00:00:00Z" }));
      expect(requestFor({ kind: "SERIES", externalIds: ids })).toBeNull();
    } finally {
      forgetViewer();
    }
    // The next viewer starts with nothing pushed.
    expect(requestFor({ kind: "SERIES", externalIds: ids })).toBeNull();
  });
});

describe("watchable", () => {
  it("takes only films and series a provider knows", () => {
    expect(watchable({ kind: "MOVIE", externalIds: ids })).toBe(true);
    expect(watchable({ kind: "EPISODE", externalIds: ids })).toBe(false);
    expect(watchable({ kind: "SERIES", externalIds: [] })).toBe(false);
    expect(watchable(null)).toBe(false);
  });
});

describe("requestNote", () => {
  it("says where a request came from, as My requests does", () => {
    expect(requestNote(chip({}))).toBe("You asked for this. We’ll let you know when it’s ready.");
    expect(requestNote(chip({ origin: "WATCHLIST" }))).toBe("From your Watchlist. We’ll let you know when it’s ready.");
    expect(requestNote(chip({ onBehalf: true }))).toBe("Requested for you by an administrator. We’ll let you know when it’s ready.");
    expect(requestNote(chip({ mine: false, origin: "WATCHLIST" }))).toBe("Someone asked for this. We’ll let you know when it’s ready.");
    expect(requestNote(chip({ origin: "WATCHLIST", status: "AVAILABLE" }))).toBe("From your Watchlist. It plays in your library now.");
  });
});
