// SPDX-License-Identifier: AGPL-3.0-only
//
// Chips and badges (DESIGN.md) are drawn only by Chip.svelte, Badge.svelte
// and StatusChip.svelte, whose inset Chip.test.ts holds even. This fails on a
// capsule built anywhere else: a view rounded to half its height with a label
// inside, which is how the old request chip came out lopsided.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { expect, it } from "vitest";

const root = new URL("..", import.meta.url).pathname;
const OWNERS = new Set(["components/Chip.svelte", "components/Badge.svelte", "components/StatusChip.svelte"]);
/** Capsules with a label that aren't chips, and why. Keep it short. */
const ALLOWED: Record<string, string> = {
  "components/Button.svelte": "a button: focusable, pressed, measured from its own label",
  "components/player/Timeline.svelte": "the seek bubble (DESIGN.md), a readout that grows out of the playhead",
  "components/music/WaveformBar.svelte": "music's seek bubble, the scrub head's time over the waveform",
};

function* files(dir: string): Generator<string> {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* files(path);
    else if (name.endsWith(".svelte")) yield path;
  }
}

/** An opening view tag, and whether its radius is half its height, by name or shorthand. */
const CAPSULE = /<(view|View)\b([^>]*?)>/g;
const halfHeight = (attributes: string) => {
  const height = /(?:\bheight=\{([^}]+)\}|\{(height)\})/.exec(attributes);
  const name = height?.[1] ?? height?.[2];
  const radius = /\bborderRadius=\{([^}]+)\}/.exec(attributes)?.[1];
  // As wide as it's tall is a circle (an avatar, a face), not a capsule.
  const width = /(?:\bwidth=\{([^}]+)\}|\{(width)\})/.exec(attributes);
  if (name && (width?.[1] ?? width?.[2]) === name) return false;
  if (!name || !radius) return false;
  const numeric = Number(name) > 0 && Number(radius) * 2 === Number(name);
  return numeric || radius.replace(/\s/g, "") === `${name.replace(/\s/g, "")}/2` || /radius\.pill/.test(radius);
};

it("chips and badges are drawn only by their components", () => {
  const problems: string[] = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (OWNERS.has(file) || ALLOWED[file]) continue;
    const source = readFileSync(path, "utf8");
    for (const match of source.matchAll(CAPSULE)) {
      if (match[2]!.endsWith("/") || !halfHeight(match[2]!)) continue;
      // Its own content, up to the tag that closes it.
      const rest = source.slice(match.index! + match[0].length);
      const close = new RegExp(`</${match[1]}>`).exec(rest);
      const body = close ? rest.slice(0, close.index) : "";
      if (/<(text|Text)\b/.test(body)) {
        problems.push(`${file}:${source.slice(0, match.index).split("\n").length}: a capsule with a label; use Chip, Badge or StatusChip`);
      }
    }
  }
  expect(problems).toEqual([]);
});
