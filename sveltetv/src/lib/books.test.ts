// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { chapterIndex, chaptersOf, chapterStep, credited, length, locate, names, seriesLine, timeline, totalMs } from "$lib/books.js";

const MIN = 60_000;
const file = (id: string, partIndex: number, minutes: number) => ({ id, partIndex, fileUrl: `/files/${id}`, probe: { duration_ms: minutes * MIN } });

describe("timeline", () => {
  it("lines a recording's parts up in part order, an alternate version once", () => {
    const parts = timeline([file("b", 1, 30), file("a", 0, 20), file("b-flac", 1, 30), file("c", 2, 10)]);
    expect(parts.map((part) => [part.id, part.offsetMs])).toEqual([["a", 0], ["b", 20 * MIN], ["c", 50 * MIN]]);
    expect(totalMs(parts)).toBe(60 * MIN);
  });

  it("finds the part holding a whole-book position, and stays inside the last", () => {
    const parts = timeline([file("a", 0, 20), file("b", 1, 30)]);
    expect(locate(parts, 25 * MIN)).toEqual({ part: parts[1], offsetMs: 5 * MIN });
    expect(locate(parts, 0)).toEqual({ part: parts[0], offsetMs: 0 });
    expect(locate(parts, 99 * MIN)?.offsetMs).toBe(30 * MIN - 1);
    expect(locate([], 0)).toBeNull();
  });
});

describe("chapters", () => {
  const parts = timeline([file("a", 0, 20), file("b", 1, 30)]);
  const chapters = [{ positionMs: 10 * MIN, title: "Two" }, { positionMs: 0, title: "One" }, { positionMs: 30 * MIN, title: " " }];

  it("are the recording's own, in order, else one per part", () => {
    expect(chaptersOf(chapters, parts).map((chapter) => chapter.positionMs)).toEqual([0, 10 * MIN, 30 * MIN]);
    expect(chaptersOf([], parts)).toEqual([{ positionMs: 0, title: "Part 1" }, { positionMs: 20 * MIN, title: "Part 2" }]);
    expect(chaptersOf(null, parts.slice(0, 1))).toEqual([]);
  });

  it("step to the next, or back to this one's start unless just begun", () => {
    const sorted = chaptersOf(chapters, parts);
    expect(chapterIndex(sorted, 15 * MIN)).toBe(1);
    expect(chapterStep(sorted, 15 * MIN, 1)).toBe(30 * MIN);
    expect(chapterStep(sorted, 15 * MIN, -1)).toBe(10 * MIN);
    expect(chapterStep(sorted, 10 * MIN + 1000, -1)).toBe(0);
    expect(chapterStep(sorted, 40 * MIN, 1)).toBe(30 * MIN);
    expect(chapterStep([], 0, 1)).toBeNull();
  });
});

describe("credits", () => {
  const credits = [
    { personId: "1", name: "Ann Leckie", role: "Author" },
    { personId: "2", name: "Adjoa Andoh", role: "Narrator" },
    { personId: "1", name: "Ann Leckie", role: "Author" },
    { personId: "3", name: "John Scalzi", role: "Author" },
    { personId: "4", name: "N. K. Jemisin", role: "Author" },
  ];

  it("names people once each, and how many more", () => {
    const authors = credited(credits, "Author");
    expect(authors.map((person) => person.personId)).toEqual(["1", "3", "4"]);
    expect(names(authors)).toBe("Ann Leckie, John Scalzi and 1 more");
    expect(names(authors, 3)).toBe("Ann Leckie, John Scalzi and N. K. Jemisin");
    expect(names(credited(credits, "Narrator"))).toBe("Adjoa Andoh");
    expect(names([])).toBe("");
  });

  it("says where a book sits in its series, and how long it runs", () => {
    expect(seriesLine({ position: "3", series: { display: "The Expanse" } })).toBe("Book 3 of The Expanse");
    expect(seriesLine({ position: null, series: { display: "Discworld" } })).toBe("Discworld");
    expect(length(692 * MIN)).toBe("11 h 32 min");
    expect(length(48 * MIN)).toBe("48 min");
  });
});
