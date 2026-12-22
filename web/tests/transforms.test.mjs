// SPDX-License-Identifier: AGPL-3.0-only
//
// `translate`, `rotate` and `scale` compose with `transform`, but Lightning CSS,
// which minifies the build, drops them from a rule that also sets `transform`:
// the player's playhead lost its centring that way and hung below the bar, in
// production only, as the dev server doesn't minify.

import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";
import assert from "node:assert/strict";

const root = new URL("../src/", import.meta.url).pathname;

function styled(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? styled(path) : /\.(svelte|css)$/.test(name) ? [path] : [];
  });
}

test("no rule sets transform beside translate, rotate or scale", () => {
  const offenders = styled(root).flatMap((path) => {
    const source = readFileSync(path, "utf8");
    const css = (path.endsWith(".css") ? source : source.match(/<style[^>]*>([\s\S]*?)<\/style>/)?.[1] ?? "").replace(/\/\*[\s\S]*?\*\//g, "");
    return [...css.matchAll(/([^{};]+)\{([^{}]*)\}/g)]
      .filter(([, , body]) => /(^|[;\s])transform\s*:/.test(body) && /(^|[;\s])(translate|rotate|scale)\s*:/.test(body))
      .map(([, selector]) => `${relative(root, path)}: ${selector.trim()}`);
  });
  assert.deepEqual(offenders, []);
});
