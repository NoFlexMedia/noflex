// SPDX-License-Identifier: AGPL-3.0-only

import { sveltekit } from "@sveltejs/kit/vite";
import houdini from "houdini/vite";
import { defineConfig } from "vite";

// SvelteKit's client entry points preloaded on the initial HTML page.
const INITIAL_ENTRIES = [
  /[\\/]\.svelte-kit[\\/]generated[\\/]client-optimized[\\/](?:app|nodes[\\/]0)\.js$/,
  /[\\/]@sveltejs[\\/]kit[\\/]src[\\/]runtime[\\/]client[\\/]entry\.js$/,
];

const initialCache = new WeakMap<object, Map<string, boolean>>();

function reachesInitialEntry(
  moduleId: string,
  ctx: { getModuleInfo(id: string): { importers: readonly string[] } | null },
): boolean {
  let cache = initialCache.get(ctx);
  if (!cache) {
    cache = new Map();
    initialCache.set(ctx, cache);
  }
  const cached = cache.get(moduleId);
  if (cached !== undefined) return cached;

  const visited = new Set<string>();
  const stack = [moduleId];
  while (stack.length > 0) {
    const cur = stack.pop()!;
    if (visited.has(cur)) continue;
    visited.add(cur);
    const hit = cache.get(cur);
    if (hit === true || INITIAL_ENTRIES.some((re) => re.test(cur))) {
      cache.set(moduleId, true);
      return true;
    }
    if (hit === false) continue;
    const info = ctx.getModuleInfo(cur);
    if (!info) continue;
    for (const importer of info.importers) {
      if (!visited.has(importer)) stack.push(importer);
    }
  }
  for (const id of visited) cache.set(id, false);
  return false;
}

export default defineConfig({
  plugins: [houdini(), sveltekit()],
  build: {
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              // Rolldown splits every shared subset of SvelteKit route entries
              // into its own chunk, leaving 150+ small modulepreload requests
              // on first load. Grouping dependencies already statically
              // imported by the initial shell collapses those into one chunk
              // without adding bytes to first load or pulling in lazy routes.
              debugName: "shell",
              name(moduleId, ctx) {
                if (INITIAL_ENTRIES.some((re) => re.test(moduleId))) return null;
                return reachesInitialEntry(moduleId, ctx) ? "shell" : null;
              },
              minShareCount: 2,
            },
          ],
        },
      },
    },
  },
  server: {
    fs: { allow: ["../lib/ts"] },
    proxy: Object.fromEntries(
      [
        "/graphql",
        "/download",
        "/stream",
        "/recordings",
        "/images",
        "/trickplay",
        "/auth",
        "/plugins",
        // Artwork of titles outside the library; `/discover` itself is an app route.
        "/discover/images",
        // Logo proxy only; `/live-tv` itself is an app route.
        "/live-tv/channels",
        // Photos' bytes; `/photos` itself is an app route.
        "/photos/uploads",
        "/photos/assets",
        "/photos/downloads",
        "/photos/imports",
        "/photos/map",
        "/photos/shared",
      ].map((path) => [path, { target: "http://127.0.0.1:28793", ws: path === "/graphql" }]),
    ),
  },
});
