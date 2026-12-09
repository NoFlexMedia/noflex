// SPDX-License-Identifier: AGPL-3.0-only
//
// Loading shows it's alive (DESIGN.md): the spinner turns only as Spinner.svelte
// draws it, and a skeleton breathes only inside SkeletonPulse.svelte. This fails
// on a spinner icon drawn anywhere else, which holds still, as the player's did.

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

it("draws spinners only through Spinner.svelte", () => {
  const strays = [...files(root)]
    .map((path) => relative(root, path))
    .filter((path) => path !== "components/Spinner.svelte")
    .filter((path) => /name=["{]["']?circle-notch/.test(readFileSync(join(root, path), "utf8")));
  expect(strays).toEqual([]);
});

it("breathes every page skeleton", () => {
  // A page's skeleton is its surface2 placeholders before its data: each such file pulses.
  const skeletons = ["pages/CatalogSkeleton.svelte", "pages/Home.svelte", "pages/Title.svelte", "pages/discover/Discover.svelte", "components/TitleChildren.svelte"];
  const still = skeletons.filter((path) => !readFileSync(join(root, path), "utf8").includes("<SkeletonPulse"));
  expect(still).toEqual([]);
});
