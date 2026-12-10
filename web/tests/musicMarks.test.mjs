// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's shared marks (DESIGN.md Music): a hidden track's row is drawn by the
// shared track row and the queue's row with `HiddenMark`, and quoted text's
// credit by `SourceCredit`, never a screen's own. This fails on a file that
// draws either itself.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";

const root = new URL("../src/", import.meta.url).pathname;

function* files(dir) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* files(path);
    else if (/\.svelte$/.test(name)) yield path;
  }
}

const music = (file) => /^components\/music\//.test(file) || /^routes\/music\//.test(file);

test("a hidden track's mark is only HiddenMark, in the shared rows", () => {
  const offenders = [];
  const users = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    const source = readFileSync(path, "utf8");
    if (file === "components/music/browse/HiddenMark.svelte") continue;
    if (music(file) && /Hidden from autoplay/.test(source)) offenders.push(file);
    if (/<HiddenMark\b/.test(source)) users.push(file);
  }
  assert.deepEqual(offenders, []);
  assert.deepEqual(users.sort(), ["components/music/browse/TrackList.svelte", "components/music/player/QueuePanel.svelte"]);
});

test("quoted text is credited only by SourceCredit", () => {
  const offenders = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (file === "components/music/SourceCredit.svelte") continue;
    const raw = readFileSync(path, "utf8");
    // What's passed to the component is its own; the rest of the file mustn't draw a credit line.
    const rest = raw.replace(/<SourceCredit\b[^>]*>/g, "");
    if (music(file) && /licenseUrl|CC BY-SA|Lyrics from/.test(rest)) offenders.push(file);
    // A quoted overview or lyrics' credit read, and nothing there to credit it.
    else if (/overviewSource|lyrics\??\.credit\b/.test(raw) && !/<(SourceCredit|About)\b/.test(raw)) offenders.push(file);
  }
  assert.deepEqual(offenders, []);
});
