// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { activeCount, emptyFilter, facetPath, filterHeading, filterInput, filterOfList, filterPath, isFiltered, parseFilter, yearsLabel, type DiscoverFilter } from "$lib/discoverFilter.js";

/** A path's query as the router hands it to the page. */
const queryOf = (path: string) => Object.fromEntries(new URLSearchParams(path.split("?")[1]));

describe("discover filters", () => {
  it("round-trip through the route, leaving defaults out", () => {
    const filter = { ...emptyFilter("SERIES"), genres: ["18", "80"], networks: ["49"], fromYear: 2008, toYear: 2013, minRating: 7, sort: "RATING" as const, ascending: true };
    const path = filterPath(filter);
    expect(path).toBe("/discover/all?kind=SERIES&list=FILTERED&genre=18%2C80&network=49&from=2008-01-01&to=2013-12-31&rating=7&sort=rating&order=asc");
    expect(parseFilter(queryOf(path))).toEqual(filter);
    expect(filterPath(emptyFilter())).toBe("/discover/all?kind=MOVIE&list=FILTERED");
  });

  it("reads the web's day-precise dates as years, and drops networks from films", () => {
    const filter = parseFilter({ kind: "MOVIE", from: "1999-06-01", to: "nonsense", network: "49", rating: "-3" });
    expect([filter.fromYear, filter.toYear, filter.networks, filter.minRating]).toEqual([1999, null, [], null]);
  });

  it("tells a filtered grid from a fixed list", () => {
    expect(isFiltered({ kind: "MOVIE", list: "POPULAR" })).toBe(false);
    expect(isFiltered(queryOf(facetPath("MOVIE", "studios", "420")))).toBe(true);
  });

  it("asks for the span of years whole, and counts each condition once", () => {
    const filter = { ...emptyFilter(), genres: ["28"], fromYear: 2000, toYear: 2009 };
    expect(filterInput(filter)).toMatchObject({ genres: ["28"], releasedFrom: "2000-01-01", releasedTo: "2009-12-31", minRating: null, networks: [] });
    expect(activeCount(filter)).toBe(2);
    expect(activeCount(emptyFilter())).toBe(0);
  });

  it("opens a fixed list's panel on the filter showing the same titles", () => {
    const now = new Date("2026-12-07T12:00:00Z");
    expect(filterOfList("UPCOMING", "MOVIE", now)).toMatchObject({ sort: "RELEASE_DATE", ascending: true, fromYear: 2026 });
    expect(filterOfList("TOP_RATED", "SERIES", now)).toMatchObject({ sort: "RATING", kind: "SERIES" });
  });

  it("names a span of years", () => {
    expect(yearsLabel({ fromYear: 2010, toYear: 2019 })).toBe("2010–2019");
    expect(yearsLabel({ fromYear: 2020, toYear: 2020 })).toBe("2020");
    expect(yearsLabel({ fromYear: null, toYear: 1999 })).toBe("Up to 1999");
    expect(yearsLabel({ fromYear: null, toYear: null })).toBe("Any year");
  });
});

describe("filterHeading", () => {
  // The web's and the app's cases (web/tests/discoverHeading.test.mjs), but keywords: the TV has none.
  const NAMES: Record<string, Record<string, string>> = { genres: { 18: "Drama", 35: "Comedy" }, services: { 8: "Netflix", 9: "Prime Video" }, networks: { 49: "HBO" }, studios: { 2: "Pixar" } };
  const nameOf = (key: string, id: string): string | undefined => NAMES[key]?.[id];
  const heading = (lists: Partial<DiscoverFilter>, kind: "MOVIE" | "SERIES" = "SERIES", names = nameOf) =>
    filterHeading({ ...emptyFilter(kind), ...lists }, names);

  it("names one condition alone as its own grid", () => {
    expect(heading({ genres: ["18"] })).toBe("Drama series");
    expect(heading({ genres: ["18"] }, "MOVIE")).toBe("Drama films");
    expect(heading({ services: ["8"] })).toBe("On Netflix");
    expect(heading({ networks: ["49"] })).toBe("HBO");
    expect(heading({ studios: ["2"] }, "MOVIE")).toBe("Pixar");
  });

  it("leads with a single source, and names what else narrows it", () => {
    expect(heading({ services: ["8"], minRating: 7 })).toBe("Netflix · Series");
    expect(heading({ services: ["8"], genres: ["18"] })).toBe("Netflix · Drama series");
    expect(heading({ services: ["8"], genres: ["18", "35"] })).toBe("Netflix · Series");
    expect(heading({ studios: ["2"], genres: ["35"] }, "MOVIE")).toBe("Pixar · Comedy films");
    expect(heading({ services: ["8"], fromYear: 2010, minRating: 6 }, "MOVIE")).toBe("Netflix · Films");
  });

  it("falls back to a single genre, then the kind", () => {
    expect(heading({ genres: ["18"], minRating: 7 })).toBe("Drama series");
    expect(heading({ services: ["8", "9"], genres: ["18"] })).toBe("Drama series");
    expect(heading({ services: ["8"], networks: ["49"] })).toBe("Series");
    expect(heading({ genres: ["18", "35"] }, "MOVIE")).toBe("Films");
    expect(heading({ minRating: 7 })).toBe("Series");
  });

  it("doesn't count a film's networks as a source", () => {
    expect(heading({ networks: ["49"], services: ["8"], minRating: 7 }, "MOVIE")).toBe("Netflix · Films");
  });

  it("holds a name's place until it's known", () => {
    expect(heading({ services: ["8"], minRating: 7 }, "SERIES", () => undefined)).toBe("…");
  });
});
