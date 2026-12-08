// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { idInputs, idSegment, mergeIds, parseIdSegment, personPath, sameTitle, titlePath } from "$lib/externalIds.js";

const ids = [{ namespace: "tvdb", value: "81189" }, { namespace: "imdb", value: "tt0903747" }];
// What the router hands a page: the segment, decoded.
const routed = (path: string) => decodeURIComponent(path.split("/").pop()!);

describe("external ids", () => {
  it("addresses a title by the first id it was listed with, whichever namespace's", () => {
    expect(titlePath({ kind: "SERIES", externalIds: ids })).toBe("/discover/series/tvdb%3A81189");
    expect(parseIdSegment(routed(titlePath({ kind: "SERIES", externalIds: ids })!))).toEqual([{ namespace: "tvdb", value: "81189" }]);
  });

  it("opens the library's page for a title the viewer can play", () => {
    expect(titlePath({ kind: "MOVIE", externalIds: ids, work: { id: "w1" } })).toBe("/works/w1");
  });

  it("keeps a value's own colons, slashes and spaces", () => {
    const odd = [{ namespace: "some-plugin", value: "a:b/c d" }];
    expect(parseIdSegment(routed(titlePath({ kind: "MOVIE", externalIds: odd })!))).toEqual(odd);
    expect(parseIdSegment(routed(personPath({ externalIds: odd })!))).toEqual(odd);
  });

  it("sends every id a library series and its provider know it by, once each", () => {
    const library = [{ namespace: "othercat", value: "7" }, ids[0]];
    expect(mergeIds(library, ids, null)).toEqual([{ namespace: "othercat", value: "7" }, ...ids]);
    expect(mergeIds(undefined, ids)).toEqual(ids);
  });

  it("names nothing without an id", () => {
    expect(idSegment([])).toBeNull();
    expect(titlePath({ kind: "MOVIE", externalIds: [] })).toBeNull();
    expect(personPath({})).toBeNull();
    expect(parseIdSegment("")).toBeNull();
    expect(parseIdSegment("tmdb")).toBeNull();
    expect(parseIdSegment(":12")).toBeNull();
  });

  it("matches a title on any id the two share, within one kind", () => {
    expect(sameTitle({ kind: "SERIES", externalIds: ids }, { kind: "SERIES", externalIds: [{ namespace: "imdb", value: "tt0903747" }] })).toBe(true);
    expect(sameTitle({ kind: "MOVIE", externalIds: ids }, { kind: "SERIES", externalIds: ids })).toBe(false);
    expect(sameTitle({ kind: "SERIES", externalIds: ids }, { kind: "SERIES" })).toBe(false);
  });

  it("hands ids back without the label, link or typename the API added", () => {
    expect(idInputs([{ namespace: "tmdb", value: "1", label: "TMDB", url: "https://example.org/1", __typename: "ExternalId" } as never])).toEqual([{ namespace: "tmdb", value: "1" }]);
  });
});
