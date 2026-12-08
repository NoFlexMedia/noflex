// SPDX-License-Identifier: AGPL-3.0-only

import { test } from "node:test";
import assert from "node:assert/strict";
import { exactYear, filtersFor, meaningMatch, outsideKinds } from "../src/lib/searchScope.ts";

test("only meaning-only Balanced results get the caption", () => {
  assert.equal(meaningMatch("HYBRID", ["meaning"]), true);
  for (const fields of [["title", "meaning"], ["meaning", "credits"], ["overview", "meaning"], ["title"], []]) {
    assert.equal(meaningMatch("HYBRID", fields), false);
  }
  assert.equal(meaningMatch("VECTOR", ["meaning"]), false);
});

test("a selected library only searches the server that owns it", () => {
  const home = { id: "same-id", server: null };
  const linked = { id: "same-id", server: "remote" };
  assert.equal(filtersFor("remote", home, 1999), undefined);
  assert.equal(filtersFor(null, linked, 1999), undefined);
  assert.equal(filtersFor("other", linked, 1999), undefined);
  assert.deepEqual(filtersFor("remote", linked, 1999), { libraryId: "same-id", year: 1999 });
  assert.deepEqual(filtersFor(null, home, null), { libraryId: "same-id", year: null });
  assert.deepEqual(filtersFor("remote", null, 1999), { libraryId: null, year: 1999 });
  assert.equal(filtersFor(null, null, null), null);
});

test("the year is exact, and Discover only shows films and series", () => {
  assert.equal(exactYear("1999"), 1999);
  for (const value of [null, "", "99", "1990s", "1990–1999", "-123", "0000"]) assert.equal(exactYear(value), null);
  assert.deepEqual(outsideKinds([]), { movies: true, series: true });
  assert.deepEqual(outsideKinds(["MOVIE", "ALBUM"]), { movies: true, series: false });
  assert.deepEqual(outsideKinds(["SERIES"]), { movies: false, series: true });
  assert.deepEqual(outsideKinds(["PHOTO", "EPISODE"]), { movies: false, series: false });
});
