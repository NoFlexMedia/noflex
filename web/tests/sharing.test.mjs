// SPDX-License-Identifier: AGPL-3.0-only
//
// Whom to share something with is picked in one place,
// components/PeoplePicker.svelte (DESIGN.md Sharing with people): the
// directory of everyone on the server, for a viewer allowed to see it, or an
// exact username. This fails on another component reading the directory.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";

const root = new URL("../src/", import.meta.url).pathname;

function* files(dir) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* files(path);
    else if (/\.(svelte|ts|js)$/.test(name)) yield path;
  }
}

test("only PeoplePicker reads the people directory", () => {
  const readers = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (/ShareDirectory|shareDirectory/.test(readFileSync(path, "utf8"))) readers.push(file);
  }
  assert.deepEqual(readers, ["components/PeoplePicker.svelte"]);
});
