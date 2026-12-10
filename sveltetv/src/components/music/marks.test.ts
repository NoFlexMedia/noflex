// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's shared marks (DESIGN.md Music): a hidden track is dimmed with an
// eye-slash by the shared track row (`TrackRow`, which the queue's rows are
// too), and quoted text is credited by `SourceCredit`, never by a screen of
// its own. This fails on another file that draws either.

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

it("credits quoted text only with SourceCredit", () => {
  const offenders: string[] = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (file === "music/SourceCredit.svelte") continue;
    const raw = readFileSync(path, "utf8");
    // What's passed to the component is its own; the rest of the file mustn't draw a credit line.
    const rest = raw.replace(/<SourceCredit\b[^>]*>/g, "");
    if (/licenseUrl|CC BY-SA|Lyrics from/.test(rest)) offenders.push(file);
    // A quoted overview or lyrics' credit read, and nothing there to credit it.
    else if (/overviewSource|lyrics\??\.credit\b/.test(raw) && !/<(SourceCredit|AboutText)\b/.test(raw)) offenders.push(file);
  }
  expect(offenders).toEqual([]);
});
