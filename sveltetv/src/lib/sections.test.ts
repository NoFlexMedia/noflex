// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { fill, layout, needed, openSections, PAGE, sectionAt, startsOf, type Part } from "$lib/sections.js";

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
const ids = (items: (W | undefined)[]) => Array.from(items, (item) => item?.id ?? "_");
const append = (parts: Part<W>[], index: number, data: ReturnType<typeof page>) =>
  fill(parts, { index, after: parts[index]!.next, first: PAGE }, data, shows, 0);

describe("sections", () => {
  it("holds every section's places from the start, leaving out empty ones", () => {
    const parts = sections();
    expect(parts.map((part) => part.key)).toEqual(["A", "C", "D"]);
    expect(startsOf(parts)).toEqual([0, 2, 5]);
    expect(ids(layout(parts))).toEqual(["_", "_", "_", "_", "_", "_", "_"]);
  });

  it("carries a page past a section's end into the sections after it that haven't started", () => {
    const parts = append(sections(), 0, page(works("a1", "a2", "c1", "c2"), "c2"));
    expect(ids(layout(parts))).toEqual(["a1", "a2", "c1", "c2", "_", "_", "_"]);
    expect(parts[1]).toMatchObject({ taken: 2, next: "c2", done: false });
    // C continues from its own cursor, and stops at its count.
    const more = append(parts, 1, page(works("c3", "d1"), "d1"));
    expect(ids(layout(more))).toEqual(["a1", "a2", "c1", "c2", "c3", "d1", "_"]);
  });

  it("doesn't pour into a section already read from its own cursor", () => {
    const jumped = append(sections(), 2, page(works("d1", "d2"), null));
    const above = append(jumped, 1, page(works("c1", "c2", "c3", "d1"), "d1"));
    expect(ids(layout(above))).toEqual(["_", "_", "c1", "c2", "c3", "d1", "d2"]);
  });

  it("lets a section read to its end keep only what it holds, so the places after it close up", () => {
    // An ebook the TV can't open, and the list ending sooner than counted.
    const parts = append(sections(), 1, page(works("c1", "e1"), null));
    expect(parts[1]).toMatchObject({ done: true });
    expect(startsOf(parts)).toEqual([0, 2, 3]);
    expect(ids(layout(parts))).toEqual(["_", "_", "c1", "_", "_"]);
  });

  it("never places a work twice when the list has moved since it was counted", () => {
    const parts = append(sections(), 2, page(works("c3", "d1"), "d1"));
    const shifted = append(parts, 1, page(works("c2", "c3", "d1"), "d1"));
    expect(ids(layout(shifted))).toEqual(["_", "_", "c2", "c3", "d1"]);
  });

  it.each([true, false])("bounds the card window and reads back from the saved cursor (sectioned: %s)", (sectioned) => {
    const total = 12000;
    let parts = openSections<W>(sectioned ? [{ key: "M", label: "M", count: total }] : []);
    function readAt(index: number) {
      const read = needed(parts, index, 6)!;
      const start = Number(read.after);
      const nodes = Array.from({ length: read.first }, (_, i) => ({ id: String(start + i), kind: "MOVIE" }));
      parts = fill(parts, read, page(nodes, String(start + read.first)), shows, index);
      return read;
    }
    for (let index = 0; index <= total / 2; index += PAGE) readAt(index);
    const items = layout(parts);
    expect(items.length).toBe(sectioned ? total : total / 2 + PAGE);
    expect(items[total / 2]?.id).toBe(String(total / 2));
    // The renderer maps the array to index keys: evicted and unread slots must be holes.
    expect(Object.keys(items).length).toBeLessThanOrEqual(4 * PAGE);
    expect(readAt(72)).toMatchObject({ after: "48", first: PAGE });
    expect(layout(parts)[72]?.id).toBe("72");
    expect(layout(parts).length).toBe(items.length);
    expect(needed(parts, total / 2, 6)?.after).toBe(String(total / 2 - PAGE));
  });

  it("reloads a page split at a section boundary without moving the next section", () => {
    const parts = openSections<W>([
      { key: "A", label: "A", count: 2 },
      { key: "B", label: "B", count: 3, after: "a2" },
      { key: "C", label: "C", count: 500, after: "b3" },
    ]);
    const data = page(works("a1", "a2", "b1", "e2", "b3"), "b3");
    const away = fill(parts, needed(parts, 0, 6)!, data, shows, 400);
    const read = needed(away, 2, 6)!;
    expect(read).toMatchObject({ after: "a2", first: 3 });
    const back = fill(away, read, page(works("b1", "e2", "b3"), "b3"), shows, 2);
    expect(ids(layout(back).slice(0, 5))).toEqual(["_", "_", "b1", "b3", "_"]);
    expect(startsOf(back)).toEqual([0, 2, 4]);
  });

  it("finds the section a place belongs to", () => {
    expect([0, 1, 2, 4, 5, 6].map((index) => sectionAt([0, 2, 5], index))).toEqual([0, 0, 1, 1, 2, 2]);
  });
});
