// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { missingLine, requestMissingLabel, seasonEntries, seasonRuns, toRequest, type ProviderSeason } from "$lib/seasons.js";

const season = (number: number, availability: ProviderSeason["availability"], more: Partial<ProviderSeason> = {}): ProviderSeason => ({
  number, title: number ? `Season ${number}` : "Specials", airDate: `${2010 + number}-01-01`, episodeCount: 10, airedEpisodeCount: 10,
  episodesInLibrary: availability === "FULL" ? 10 : availability === "PARTIAL" ? 8 : 0, availability, ...more,
});
const work = (indexNumber: number) => ({ id: `s${indexNumber}`, indexNumber, title: `Season ${indexNumber}`, year: 2010 + indexNumber });
const TODAY = "2026-12-07";

describe("seasonEntries", () => {
  it("reads each season's state from the server's availability", () => {
    const entries = seasonEntries([season(1, "FULL"), season(2, "PARTIAL"), season(3, "NONE"), season(4, "NONE", { airedEpisodeCount: 0, airDate: "2027-03-01" })], [work(1), work(2)], null, TODAY);
    expect(entries.map((entry) => entry.state)).toEqual(["full", "partial", "missing", "unaired"]);
    expect(entries[1]).toMatchObject({ have: 8, of: 10, work: work(2) });
    expect(entries[2]!.work).toBeUndefined();
  });

  it("counts a partly aired season as whole once the server says so", () => {
    const [airing] = seasonEntries([season(5, "FULL", { episodeCount: 10, airedEpisodeCount: 4, episodesInLibrary: 4 })], [work(5)], null, TODAY);
    expect(airing!.state).toBe("full");
  });

  it("marks what an open request asks for, the whole series or named seasons", () => {
    const seasons = [season(1, "FULL"), season(2, "NONE"), season(3, "NONE")];
    expect(seasonEntries(seasons, [], { seasons: [] }, TODAY).map((entry) => entry.requested)).toEqual([false, true, true]);
    expect(seasonEntries(seasons, [], { seasons: [3] }, TODAY).map((entry) => entry.requested)).toEqual([false, false, true]);
  });

  it("keeps library seasons the provider doesn't list, and puts specials last", () => {
    const entries = seasonEntries([season(0, "NONE", { episodeCount: 3 }), season(1, "FULL")], [work(1), work(9)], null, TODAY);
    expect(entries.map((entry) => entry.number)).toEqual([1, 9, 0]);
    expect(entries[1]).toMatchObject({ state: "full", label: "Season 9" });
  });

  it("falls back to the library alone without a provider", () => {
    expect(seasonEntries(null, [work(2), work(1)], null, TODAY).map((entry) => [entry.number, entry.state])).toEqual([[1, "full"], [2, "full"]]);
  });

  it("leaves out specials the provider lists as empty", () => {
    expect(seasonEntries([season(0, "NONE", { episodeCount: 0 }), season(1, "NONE")], [], null, TODAY)).toHaveLength(1);
  });

  it("deduplicates duplicate provider seasons with the same number", () => {
    const entries = seasonEntries([season(1, "FULL"), season(1, "NONE")], [work(1)], null, TODAY);
    expect(entries).toHaveLength(1);
    expect(entries[0]!.state).toBe("full");
  });
});

describe("what's missing", () => {
  const entries = seasonEntries([season(1, "FULL"), season(2, "PARTIAL"), season(3, "NONE"), season(5, "NONE"), season(6, "NONE"), season(7, "NONE"),
    season(8, "NONE", { airedEpisodeCount: 0 })], [], null, TODAY);

  it("writes runs of seasons with an en dash", () => {
    expect(seasonRuns([3])).toBe("3");
    expect(seasonRuns([7, 3, 5, 6])).toBe("3, 5–7");
    expect(seasonRuns([1, 2])).toBe("1, 2");
    expect(seasonRuns([1, 2, 3, 4])).toBe("1–4");
  });

  it("says what's missing in a line", () => {
    expect(missingLine(entries)).toBe("Missing seasons 3, 5–7 and 2 episodes of season 2");
    expect(missingLine(entries.filter((entry) => entry.number !== 2))).toBe("Missing seasons 3, 5–7");
    expect(missingLine(entries.filter((entry) => entry.number === 2))).toBe("Missing 2 episodes of season 2");
    expect(missingLine(entries.filter((entry) => entry.number === 3))).toBe("Missing season 3");
    expect(missingLine(entries.filter((entry) => entry.number === 1 || entry.number === 8))).toBe("");
  });

  it("asks for what's missing and not yet requested", () => {
    expect(toRequest(entries)).toEqual([2, 3, 5, 6, 7]);
    expect(toRequest(seasonEntries([season(1, "NONE"), season(2, "NONE")], [], { seasons: [1] }, TODAY))).toEqual([2]);
    expect(requestMissingLabel(1)).toBe("Request 1 missing season");
    expect(requestMissingLabel(5)).toBe("Request 5 missing seasons");
  });
});
