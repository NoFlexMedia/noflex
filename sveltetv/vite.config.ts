// SPDX-License-Identifier: AGPL-3.0-only

import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import houdini from "houdini/vite";
import { classicPage } from "svelte-tv-native/build";
import { legacyProps } from "svelte-tv-native/legacy";
import { svelteTV } from "svelte-tv-native/vite";
import { defineConfig, type Plugin } from "vite";
import tsconfig from "./tsconfig.json" with { type: "json" };

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));
const alias = Object.entries(tsconfig.compilerOptions.paths).map(([name, [path]]) => {
  if (name.endsWith("/*")) {
    return { find: new RegExp(`^\\${name.slice(0, -1)}`), replacement: here(path.slice(0, -1)) };
  }
  return { find: new RegExp(`^\\${name}$`), replacement: here(path) };
});

function packagedPolyfills(): Plugin {
  return {
    name: "noflex-packaged-polyfills",
    transform: {
      filter: { id: here("src/main.ts") },
      handler: (code) => `import "./packaged-polyfills.js";\n${code}`,
    },
  };
}

function publicDataUrl(path: string, type: string) {
  return `data:${type};base64,${readFileSync(here(`public/${path}`)).toString("base64")}`;
}

function packagedFontAtlases() {
  return Object.fromEntries([400, 600, 700].map((weight) => [weight, {
    atlasUrl: publicDataUrl(`fonts/Inter-${weight}.msdf.png`, "image/png"),
    atlasDataUrl: publicDataUrl(`fonts/Inter-${weight}.msdf.json`, "application/json"),
  }]));
}

// A packaged TV draws at 1080p, so the sheets for larger panels would only weigh down the script.
function packagedSprites() {
  const largest = { icons: 88, brand: 176 } as Record<string, number>;
  return Object.fromEntries(readdirSync(here("public/sprites")).flatMap((name) => {
    const [, kind = "", tier = ""] = /^(icons|brand)-(\d+)\.png$/.exec(name) ?? [];
    return Number(tier) <= (largest[kind] ?? 0) ? [[name, publicDataUrl(`sprites/${name}`, "image/png")]] : [];
  }));
}

function frameworkNotices(packaged: boolean): Plugin {
  return {
    name: "noflex-tv-notices",
    apply: "build",
    generateBundle() {
      const packageDir = dirname(fileURLToPath(import.meta.resolve("svelte-tv-native/package.json")));
      for (const file of ["LICENSE", "NOTICE", "LICENSES/Apache-2.0.txt", "LICENSES/Svelte-MIT.txt"]) {
        this.emitFile({ type: "asset", fileName: `licenses/svelte-tv-native/${file}`, source: readFileSync(join(packageDir, file)) });
      }
      this.emitFile({ type: "asset", fileName: "licenses/solidtv-renderer/NOTICE", source: readFileSync(join(packageDir, "engine/NOTICE")) });
      if (packaged) {
        const coreJs = dirname(fileURLToPath(import.meta.resolve("core-js/package.json")));
        this.emitFile({ type: "asset", fileName: "licenses/core-js/LICENSE", source: readFileSync(join(coreJs, "LICENSE")) });
      }
    },
  };
}

export default defineConfig(async ({ mode }) => {
  const target = mode === "webos" || mode === "tizen" || mode === "android" ? mode : "browser";
  const packaged = target === "webos" || target === "tizen";
  return {
    base: "./",
    publicDir: here("public"),
    define: {
      __DEV__: mode === "development",
      __TARGET__: JSON.stringify(target),
      __PACKAGED_FONT_ATLASES__: packaged ? JSON.stringify(packagedFontAtlases()) : "undefined",
      __PACKAGED_IMAGES__: packaged ? JSON.stringify(packagedSprites()) : "undefined",
      __enableCompressedTextures__: false,
      SVELTETV_DOM_RENDERING: false,
      SVELTETV_DISABLE_SHADERS: false,
    },
    plugins: [
      await houdini(),
      packaged && packagedPolyfills(),
      packaged && legacyProps(),
      svelteTV(),
      frameworkNotices(packaged),
      packaged && classicPage({ index: here("index.html"), entry: "./src/main.ts", fileName: "app.js" }),
    ],
    build: {
      outDir: `dist/${target}`,
      ...(packaged ? {} : { target: "chrome109" }),
      license: { fileName: "licenses/dependencies.md" },
    },
    resolve: { alias },
    server: { port: 5174, fs: { allow: [here("..")] } },
  };
});
