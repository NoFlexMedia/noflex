// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { fill, layout, openSections, sectionAt, startsOf } from "$lib/sections.js";

type W = { id: string; kind: string };
const works = (...ids: string[]): W[] => ids.map((id) => ({ id, kind: id.startsWith("e") ? "BOOK" : "MOVIE" }));
const page = (nodes: W[], endCursor: string | null) => ({ nodes, pageInfo: { hasNextPage: endCursor !== null, endCursor } });
const shows = (work: W) => work.kind !== "BOOK";
const sections = () => openSections<W>([
  { key: "A", label: "A", count: 2, after: null },
  { key: "B", label: "B", count: 0, after: "a2" },
  { key: "C", label: "C", count: 3, after: "a2" },
  { key: "D", label: "D", count: 2, after: "c3" },
]);
const ids = (items: ({ id: string } | { placeholder: string })[]) => items.map((item) => "id" in item ? item.id : "_");

describe("sections", () => {
  it("holds every section's places from the start, leaving out empty ones", () => {
    const parts = sections();
    expect(parts.map((part) => part.key)).toEqual(["A", "C", "D"]);
    expect(startsOf(parts)).toEqual([0, 2, 5]);
    expect(ids(layout(parts))).toEqual(["_", "_", "_", "_", "_", "_", "_"]);
  });

  it("carries a page past a section's end into the sections after it that haven't started", () => {
    const parts = fill(sections(), 0, page(works("a1", "a2", "c1", "c2"), "c2"), shows);
    expect(ids(layout(parts))).toEqual(["a1", "a2", "c1", "c2", "_", "_", "_"]);
    expect(parts[1]).toMatchObject({ taken: 2, next: "c2", done: false });
    // C continues from its own cursor, and stops at its count.
    const more = fill(parts, 1, page(works("c3", "d1"), "d1"), shows);
    expect(ids(layout(more))).toEqual(["a1", "a2", "c1", "c2", "c3", "d1", "_"]);
  });

  it("doesn't pour into a section already read from its own cursor", () => {
    const jumped = fill(sections(), 2, page(works("d1", "d2"), null), shows);
    const above = fill(jumped, 1, page(works("c1", "c2", "c3", "d1"), "d1"), shows);
    expect(ids(layout(above))).toEqual(["_", "_", "c1", "c2", "c3", "d1", "d2"]);
  });

  it("lets a section read to its end keep only what it holds, so the places after it close up", () => {
    // An ebook the TV can't open, and the list ending sooner than counted.
    const parts = fill(sections(), 1, page(works("c1", "e1"), null), shows);
    expect(parts[1]).toMatchObject({ done: true });
    expect(startsOf(parts)).toEqual([0, 2, 3]);
    expect(ids(layout(parts))).toEqual(["_", "_", "c1", "_", "_"]);
  });

  it("never places a work twice when the list has moved since it was counted", () => {
    const parts = fill(sections(), 2, page(works("c3", "d1"), "d1"), shows);
    const shifted = fill(parts, 1, page(works("c2", "c3", "d1"), "d1"), shows);
    expect(ids(layout(shifted))).toEqual(["_", "_", "c2", "c3", "d1"]);
  });

  it("finds the section a place belongs to", () => {
    expect([0, 1, 2, 4, 5, 6].map((index) => sectionAt([0, 2, 5], index))).toEqual([0, 0, 1, 1, 2, 2]);
  });
});
