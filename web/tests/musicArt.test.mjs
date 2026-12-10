// SPDX-License-Identifier: AGPL-3.0-only
//
// Tracks carry no art of their own; a track's is its album's, which
// covers.svelte.ts reads for the tracks on screen. Music's cards and rows
// draw art through Cover (and the player through Art), which do that: this
// fails on a music view drawing Artwork itself, which would show a track as
// a placeholder.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";

const src = new URL("../src/", import.meta.url).pathname;
const OWNER = "components/music/browse/Cover.svelte";

function svelteFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? svelteFiles(path) : name.endsWith(".svelte") ? [path] : [];
  });
}

test("music draws art through Cover, which finds a track's album cover", () => {
  const files = [...svelteFiles(join(src, "components/music")), ...svelteFiles(join(src, "routes/music"))];
  const offenders = files.map((path) => relative(src, path)).filter((file) => file !== OWNER && /<Artwork\b/.test(readFileSync(join(src, file), "utf8")));
  assert.deepEqual(offenders, []);
  assert.match(readFileSync(join(src, OWNER), "utf8"), /albumImagesOf/);
});
