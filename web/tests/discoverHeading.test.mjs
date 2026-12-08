// SPDX-License-Identifier: AGPL-3.0-only
//
// A filtered Discover grid's heading names the filter (`filterHeading`);
// the TV and the app hold the same cases.

import { test } from "node:test";
import assert from "node:assert/strict";
import { filterHeading } from "../src/lib/discoverHeading.ts";

const NAMES = { genres: { 18: "Drama", 35: "Comedy" }, services: { 8: "Netflix", 9: "Prime Video" }, networks: { 49: "HBO" }, studios: { 2: "Pixar" }, keywords: { 7: "heist" } };
const nameOf = (key, id) => NAMES[key]?.[id];
const filter = (lists = {}, kind = "SERIES") => ({ kind, genres: [], studios: [], networks: [], keywords: [], services: [], ...lists });
// A list's ids count one each; `extra` adds the conditions that aren't lists (a rating, dates).
const heading = (lists, { kind = "SERIES", extra = 0, names = nameOf } = {}) => {
  const f = filter(lists, kind);
  const count = Object.entries(f).reduce((sum, [key, value]) => sum + (Array.isArray(value) && !(key === "networks" && kind === "MOVIE") ? value.length : 0), extra);
  return filterHeading(f, count, names);
};

test("one condition alone is its own grid", () => {
  assert.equal(heading({ genres: ["18"] }), "Drama series");
  assert.equal(heading({ genres: ["18"] }, { kind: "MOVIE" }), "Drama films");
  assert.equal(heading({ services: ["8"] }), "On Netflix");
  assert.equal(heading({ networks: ["49"] }), "HBO");
  assert.equal(heading({ studios: ["2"] }, { kind: "MOVIE" }), "Pixar");
  assert.equal(heading({ keywords: ["7"] }), "“heist”");
});

test("a single source leads what else narrows it", () => {
  assert.equal(heading({ services: ["8"] }, { extra: 1 }), "Netflix · Series");
  assert.equal(heading({ services: ["8"], genres: ["18"] }), "Netflix · Drama series");
  assert.equal(heading({ services: ["8"], genres: ["18", "35"] }), "Netflix · Series");
  assert.equal(heading({ networks: ["49"], keywords: ["7"] }), "HBO · Series");
  assert.equal(heading({ studios: ["2"], genres: ["35"] }, { kind: "MOVIE" }), "Pixar · Comedy films");
  assert.equal(heading({ services: ["8"] }, { kind: "MOVIE", extra: 2 }), "Netflix · Films");
});

test("without a single source, a single genre names it", () => {
  assert.equal(heading({ genres: ["18"] }, { extra: 1 }), "Drama series");
  assert.equal(heading({ services: ["8", "9"], genres: ["18"] }), "Drama series");
  assert.equal(heading({ services: ["8"], networks: ["49"] }), "Series");
  assert.equal(heading({ genres: ["18", "35"] }, { kind: "MOVIE" }), "Films");
  assert.equal(heading({}, { extra: 1 }), "Series");
  assert.equal(heading({}, { kind: "MOVIE" }), "Films");
});

test("a film's networks don't count as a source", () => {
  assert.equal(heading({ networks: ["49"], services: ["8"] }, { kind: "MOVIE", extra: 1 }), "Netflix · Films");
});

test("a name not yet known holds its place", () => {
  assert.equal(heading({ services: ["8"] }, { extra: 1, names: () => null }), "…");
  assert.equal(heading({ services: ["8"], genres: ["18"] }, { names: (key, id) => (key === "genres" ? null : nameOf(key, id)) }), "…");
});
