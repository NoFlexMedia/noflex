// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { listenedTime, listeningSeries } from "../../lib/ts/music/stats.ts";
import { mixNarrowings, mixValue } from "../../lib/ts/music/browse.ts";

/** `count` days from 2026-01-01 in a -05:00 offset, each heard `listens` times for a minute a listen. */
function days(count, listens = 1) {
  const first = Date.UTC(2026, 0, 1);
  return Array.from({ length: count }, (_, index) => {
    const date = new Date(first + index * 86_400_000).toISOString().slice(0, 10);
    return { start: `${date}T00:00:00-05:00`, listens, listenedMs: listens * 60_000 };
  });
}

test("a month or less is a bar a day", () => {
  const { bucket, points } = listeningSeries(days(31));
  assert.equal(bucket, "DAY");
  assert.equal(points.length, 31);
});

test("a year is a bar a week, each starting on its first day, the last one short", () => {
  const { bucket, points } = listeningSeries(days(366));
  assert.equal(bucket, "WEEK");
  assert.equal(points.length, 53);
  assert.equal(points[1].start, "2026-01-08T00:00:00-05:00");
  assert.equal(points[0].listens, 7);
  assert.equal(points.at(-1).listens, 366 - 52 * 7);
  assert.equal(points.reduce((sum, point) => sum + point.listenedMs, 0), 366 * 60_000, "nothing is lost between bars");
});

test("longer than a year is a calendar month a bar, by the listener's own date", () => {
  const { bucket, points } = listeningSeries(days(500));
  assert.equal(bucket, "MONTH");
  assert.equal(points[0].listens, 31);
  assert.equal(points[1].start, "2026-02-01T00:00:00-05:00");
  assert.equal(points[1].listens, 28);
});

test("no days, no bars", () => {
  assert.deepEqual(listeningSeries([]), { bucket: "DAY", points: [] });
});

test("time listened reads in minutes, then hours and minutes, then hours", () => {
  assert.equal(listenedTime(0), "0 min");
  assert.equal(listenedTime(20_000), "<1 min");
  assert.equal(listenedTime(45 * 60_000), "45 min");
  assert.equal(listenedTime(200 * 60_000), "3 h 20 min");
  assert.equal(listenedTime(180 * 60_000), "3 h");
  assert.equal(listenedTime(1234.4 * 3_600_000), "1,234 h");
});

test("a mix is kept to one mood, genre, style or decade, written as the server reads it", () => {
  const groups = mixNarrowings({ genre: [{ value: "rock", label: "Rock", count: 3 }], mood: [], style: [{ value: "shoegaze", label: "Shoegaze", count: 1 }], decades: [1990], earliest: 1990 });
  assert.deepEqual(groups.map((group) => group.facet), ["genre", "style", "decade"], "a facet with nothing is left out");
  assert.equal(mixValue(groups[2].items[0]), "decade:1990");
  assert.equal(groups[2].items[0].label, "1990s");
  assert.equal(mixValue(groups[0].items[0]), "genre:rock");
  assert.equal(mixValue(null), null);
});
