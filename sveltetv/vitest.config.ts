// SPDX-License-Identifier: AGPL-3.0-only

import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";
import appConfig from "./vite.config.js";

export default defineConfig(async (env) => {
  const app = await appConfig(env);
  return {
    ...app,
    // The tests run in Node, but service lifetimes use Svelte's client effects.
    plugins: [svelte({ dynamicCompileOptions: () => ({ generate: "client" }) })],
    resolve: { ...app.resolve, conditions: ["svelte-custom-renderer", "browser", "svelte", "development"] },
    ssr: {
      noExternal: ["svelte", "esm-env"],
      resolve: { conditions: ["svelte-custom-renderer", "module", "development"] },
    },
    test: {
      include: ["src/**/*.{test,spec}.ts"],
      server: { deps: { inline: [/^svelte(?:\/|$)/] } },
    },
  };
});
