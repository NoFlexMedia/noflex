// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's shared marks (DESIGN.md Music): a hidden track is dimmed with an
// eye-slash by the shared track row (`TrackRow`, which the queue's rows are
// too), never by a screen of its own. This fails on another music file that
// draws the eye-slash.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { expect, it } from "vitest";

const root = new URL("..", import.meta.url).pathname;

function* files(dir: string): Generator<string> {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* files(path);
    else if (name.endsWith(".svelte")) yield path;
  }
}

it("draws a hidden track's mark only in TrackRow", () => {
  const offenders: string[] = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (file === "music/TrackRow.svelte") continue;
    if (/name="eye-slash"|Hidden from autoplay/.test(readFileSync(path, "utf8"))) offenders.push(file);
  }
  expect(offenders).toEqual([]);
});
