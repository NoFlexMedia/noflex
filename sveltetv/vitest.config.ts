// SPDX-License-Identifier: AGPL-3.0-only

import { svelte } from "@sveltejs/vite-plugin-svelte";
import { defineConfig } from "vitest/config";
import { scenePreprocess, vectorAssets } from "svelte-tv-native/vite";
import appConfig from "./vite.config.js";

export default defineConfig(async (env) => {
  const app = await appConfig(env);
  return {
    ...app,
    // Component tests mount scenes with the DOM renderer, which jsdom can host.
    define: { ...app.define, SVELTETV_DOM_RENDERING: true },
    // The tests run in Node, but service lifetimes use Svelte's client effects;
    // components compile for the scene renderer, as svelteTV() has them.
    plugins: [
      vectorAssets(),
      svelte({
        preprocess: [scenePreprocess()],
        compilerOptions: { experimental: { customRenderer: "svelte-tv-native/renderer" } },
        dynamicCompileOptions: () => ({ generate: "client" }),
      }),
    ],
    resolve: { ...app.resolve, conditions: ["svelte-custom-renderer", "browser", "svelte", "development"] },
    ssr: {
      noExternal: ["svelte", "esm-env"],
      resolve: { conditions: ["svelte-custom-renderer", "module", "development"] },
    },
    test: {
      include: ["src/**/*.{test,spec}.ts"],
      server: { deps: { inline: [/^svelte(?:\/|$)/, /^svelte-tv-native(?:\/|$)/] } },
    },
  };
});
