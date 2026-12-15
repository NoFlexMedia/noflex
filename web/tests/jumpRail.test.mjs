// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { foldLabels, sectionAt, sectionAtOffset, sectionForKey, sectionStarts } from "../src/lib/jumpRail.ts";

const letters = (keys) => keys.split("").map((key) => ({ key, count: 3 }));

test("a row belongs to the section of its first title", () => {
  const starts = sectionStarts([{ count: 7 }, { count: 2 }, { count: 0 }, { count: 9 }]);
  assert.deepEqual(starts, [0, 7, 9, 9]);
  // Five to a row, rows 100px apart: row 1 opens with the first's last two titles.
  assert.equal(sectionAtOffset(starts, -40, 100, 5), 0);
  assert.equal(sectionAtOffset(starts, 150, 100, 5), 0);
  assert.equal(sectionAtOffset(starts, 200, 100, 5), 3);
  // An empty section never holds a place.
  assert.equal(sectionAt(starts, 9), 3);
  assert.equal(sectionAt(starts, 8), 1);
});

test("labels fold into dots, keeping both ends", () => {
  assert.deepEqual(foldLabels(3, 22, 16).map((mark) => mark.index), [0, 1, 2]);
  const folded = foldLabels(28, 6, 16);
  const kept = folded.filter((mark) => !mark.dot).map((mark) => mark.index);
  assert.deepEqual(kept, [0, 3, 6, 9, 12, 15, 18, 21, 24, 27]);
  assert.deepEqual(folded.slice(0, 3), [{ index: 0, dot: false }, { index: 1.5, dot: true }, { index: 3, dot: false }]);
  // The end too close to the last kept one takes its place.
  assert.deepEqual(foldLabels(8, 8, 16).filter((mark) => !mark.dot).map((mark) => mark.index), [0, 2, 4, 7]);
  // Kept labels are never closer than they need, on any rail with room for two.
  for (const count of [5, 28, 120]) {
    for (const slot of [1, 3.3, 7, 15.9]) {
      if ((count - 1) * slot < 16) continue;
      const indices = foldLabels(count, slot, 16).filter((mark) => !mark.dot).map((mark) => mark.index);
      assert.equal(indices[0], 0);
      assert.equal(indices.at(-1), count - 1);
      for (let i = 1; i < indices.length; i++) assert.ok((indices[i] - indices[i - 1]) * slot >= 16, `${count} at ${slot}`);
    }
  }
});

test("a typed letter goes to its section, or the next one the list has", () => {
  const sections = letters("#ABDMZ…");
  assert.equal(sectionForKey(sections, "m"), 4);
  assert.equal(sectionForKey(sections, "C"), 3);
  assert.equal(sectionForKey(sections, "7"), 0);
  assert.equal(sectionForKey(sections, "Q"), 5);
  const descending = letters("…ZMDBA#");
  assert.equal(sectionForKey(descending, "c", true), 4);
  assert.equal(sectionForKey(descending, "n", true), 2);
  assert.equal(sectionForKey(descending, "1", true), 6);
  // Decades aren't typed to, nor is anything but a letter or a digit.
  assert.equal(sectionForKey([{ key: "1990" }, { key: "" }], "1"), -1);
  assert.equal(sectionForKey(sections, "?"), -1);
});
