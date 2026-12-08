// SPDX-License-Identifier: AGPL-3.0-only

import { sveltekit } from "@sveltejs/kit/vite";
import houdini from "houdini/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [houdini(), sveltekit()],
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
