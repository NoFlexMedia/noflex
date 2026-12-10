// SPDX-License-Identifier: AGPL-3.0-only
//
// app.css's `.list` lays out its children as bordered, padded flex rows (a
// settings list). A component may adjust it in place (`.tasks .list li`), but
// one that defines `.list` afresh for a list of its own gets both: its rows
// shrink to their content, with the settings list's borders between them, as
// the queue's once did. A list of a component's own takes another name.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";

const root = new URL("../src/", import.meta.url).pathname;

function svelteFiles(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? svelteFiles(path) : name.endsWith(".svelte") ? [path] : [];
  });
}

test("no component defines a list of its own as .list", () => {
  const offenders = svelteFiles(root).filter((path) => {
    const source = readFileSync(path, "utf8");
    const style = source.match(/<style[^>]*>([\s\S]*?)<\/style>/)?.[1] ?? "";
    const usesGlobal = /class="list(?:\s[^"]*)?"/.test(source);
    // A rule for `.list` itself, not one reaching into the settings list.
    const restyles = /(^|[},])\s*\.list\s*[{,]/m.test(style);
    return usesGlobal && restyles;
  });
  assert.deepEqual(offenders.map((path) => relative(root, path)), []);
});
