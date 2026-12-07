// SPDX-License-Identifier: AGPL-3.0-only

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import houdini from "houdini/vite";
import { classicPage } from "sveltetv/build";
import { legacyProps } from "sveltetv/legacy";
import { svelteTV } from "sveltetv/vite";
import { defineConfig, type Plugin } from "vite";
import tsconfig from "./tsconfig.json" with { type: "json" };

const here = (path: string) => fileURLToPath(new URL(path, import.meta.url));
const alias = Object.entries(tsconfig.compilerOptions.paths).map(([name, [path]]) => {
  if (name.endsWith("/*")) {
    return { find: new RegExp(`^\\${name.slice(0, -1)}`), replacement: here(path.slice(0, -1)) };
  }
  return { find: new RegExp(`^\\${name}$`), replacement: here(path) };
});

function webOSPolyfills(): Plugin {
  return {
    name: "noflex-webos-polyfills",
    transform: {
      filter: { id: here("src/main.ts") },
      handler: (code) => `import "./webos-polyfills.js";\n${code}`,
    },
  };
}

function publicDataUrl(path: string, type: string) {
  return `data:${type};base64,${readFileSync(here(`../solidtv/public/${path}`)).toString("base64")}`;
}

function webOSFontAtlases() {
  return Object.fromEntries([400, 600, 700].map((weight) => [weight, {
    atlasUrl: publicDataUrl(`fonts/Inter-${weight}.msdf.png`, "image/png"),
    atlasDataUrl: publicDataUrl(`fonts/Inter-${weight}.msdf.json`, "application/json"),
  }]));
}

function frameworkNotices(webos: boolean): Plugin {
  return {
    name: "noflex-tv-notices",
    apply: "build",
    generateBundle() {
      const packageDir = dirname(fileURLToPath(import.meta.resolve("sveltetv/package.json")));
      for (const file of ["LICENSE", "NOTICE", "LICENSES/Apache-2.0.txt", "LICENSES/Svelte-MIT.txt"]) {
        this.emitFile({ type: "asset", fileName: `licenses/sveltetv/${file}`, source: readFileSync(join(packageDir, file)) });
      }
      this.emitFile({ type: "asset", fileName: "licenses/solidtv-renderer/NOTICE", source: readFileSync(join(packageDir, "engine/NOTICE")) });
      if (webos) {
        const coreJs = dirname(fileURLToPath(import.meta.resolve("core-js/package.json")));
        this.emitFile({ type: "asset", fileName: "licenses/core-js/LICENSE", source: readFileSync(join(coreJs, "LICENSE")) });
      }
    },
  };
}

export default defineConfig(async ({ mode }) => {
  const target = mode === "webos" || mode === "android" ? mode : "browser";
  const webos = target === "webos";
  return {
    base: "./",
    publicDir: here("../solidtv/public"),
    define: {
      __DEV__: mode === "development",
      __TARGET__: JSON.stringify(target),
      __WEBOS_FONT_ATLASES__: webos ? JSON.stringify(webOSFontAtlases()) : "undefined",
      __WEBOS_IMAGES__: webos ? JSON.stringify({
        "brand.png": publicDataUrl("brand.png", "image/png"),
        "icons.png": publicDataUrl("icons.png", "image/png"),
      }) : "undefined",
      __enableCompressedTextures__: false,
      SVELTETV_DOM_RENDERING: false,
      SVELTETV_DISABLE_SHADERS: false,
    },
    plugins: [
      await houdini(),
      webos && webOSPolyfills(),
      webos && legacyProps(),
      svelteTV(),
      frameworkNotices(webos),
      webos && classicPage({ index: here("index.html"), entry: "./src/main.ts", fileName: "app.js" }),
    ],
    build: {
      outDir: `dist/${target}`,
      ...(webos ? {} : { target: "chrome109" }),
      license: { fileName: "licenses/dependencies.md" },
    },
    resolve: { alias },
    server: { port: 5174, fs: { allow: [here("..")] } },
  };
});
