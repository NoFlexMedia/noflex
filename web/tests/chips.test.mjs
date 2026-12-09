// SPDX-License-Identifier: AGPL-3.0-only
//
// Chips and badges (DESIGN.md) are drawn only by components/ui/Chip.svelte,
// Badge.svelte and StatusChip.svelte. This fails on chip styling anywhere
// else: a rule for a chip-, badge- or pill-named class, or a capsule built by
// hand (a fully rounded box with its own type and padding).

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";

const root = new URL("../src/", import.meta.url).pathname;
const OWNERS = new Set(["components/ui/Chip.svelte", "components/ui/Badge.svelte", "components/ui/StatusChip.svelte"]);

/**
 * Capsules that aren't chips, by file and selector, and why. Keep this short:
 * a label in a capsule is a chip.
 */
const CAPSULES = {
  "app.css": {
    ".btn": "a button",
    ".tabs button, .tabs a": "tabs",
    ".nf-select.round": "a select's trigger, an input that opens a list",
  },
  "components/JumpRail.svelte": { ".bubble": "the jump rail's readout of the section under the pointer, a tooltip that follows it" },
  "components/Topbar.svelte": { ".search": "opens the search palette: an input's stand-in" },
  "components/admin/status/diag.css": { ".search-input": "a search field" },
  "components/books/AudiobookPlayer.svelte": {
    ".bubble": "the seek bubble (DESIGN.md), a readout riding the scrubber",
    ".tool": "the player's tool buttons",
  },
  "components/music/player/NowPlaying.svelte": { ".tool": "Now playing's panel buttons (Lyrics, Queue, Devices), as the audiobook player's tools" },
  "components/detail/AdminSheet.svelte": { ".lock": "a field's lock toggle, an icon button that reads “Locked” while on" },
  "components/filters/RuleGroup.svelte": { ".connector": "the rule tree's all/any switch, opaque over the tree's line" },
  "components/photos/Scrubber.svelte": { ".label": "the scrubber's month readout, a tooltip that follows the pointer" },
  "components/photos/editor/Editor.svelte": { ".tool-tabs button": "the editor's tool tabs" },
  "components/ui/Segmented.svelte": { ".seg :global(.seg-item)": "the segmented control" },
  "routes/search/+page.svelte": { ".options :global(.mode)": "the search method's segmented control" },
};

function* files(dir) {
  for (const name of readdirSync(dir)) {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) yield* files(path);
    else if (/\.(svelte|css)$/.test(name)) yield path;
  }
}

/** Each rule's selector and body, from a stylesheet or a component's <style>. */
function* rules(source) {
  const css = source.endsWith(".css") ? readFileSync(source, "utf8") : [...readFileSync(source, "utf8").matchAll(/<style[^>]*>([\s\S]*?)<\/style>/g)].map((match) => match[1]).join("\n");
  const flat = css.replace(/\/\*[\s\S]*?\*\//g, "");
  // Innermost blocks only: an at-rule's own block holds rules, not declarations.
  for (const match of flat.matchAll(/([^{};]+)\{([^{}]*)\}/g)) yield { selector: match[1].trim(), body: match[2] };
}

const NAMED = /\.(?:[\w-]*-)?(?:chip|badge|pill)(?:-[\w-]*)?(?![\w-])/;
const ROUND = /border-radius:\s*(?:9{2,}px|50vh|100vh|100px)/;
const TYPED = /(?:^|;)\s*(?:font-size|font):/;
const PADDED = /(?:^|;)\s*padding(?:-inline)?:/;

test("chips and badges are drawn only by their components", () => {
  const problems = [];
  for (const path of files(root)) {
    const file = relative(root, path);
    if (OWNERS.has(file)) continue;
    for (const { selector, body } of rules(path)) {
      if (NAMED.test(selector)) problems.push(`${file}: \`${selector}\` styles a chip; use Chip, Badge or StatusChip`);
      else if (ROUND.test(body) && TYPED.test(body) && PADDED.test(body) && !CAPSULES[file]?.[selector]) {
        problems.push(`${file}: \`${selector}\` is a capsule built by hand; use Chip or Badge, or list it in CAPSULES with why it isn't a chip`);
      }
    }
  }
  assert.deepEqual(problems, [], problems.join("\n"));
});
