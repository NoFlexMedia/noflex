// SPDX-License-Identifier: AGPL-3.0-only
//
// Packs the Phosphor icons and Simple Icons marks the app draws, and NoFlex's own mark,
// into one white sprite sheet the renderer tints, so the icons batch into one draw.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { Resvg } from "@resvg/resvg-js";

const CELL = 96;
const COLUMNS = 8;

// name -> weight. `fill` is for transport controls and ratings, as on the web.
const ICONS = {
  "arrow-clockwise": "regular", "arrow-counter-clockwise": "regular", "arrow-right": "regular", backspace: "regular",
  "book-open": "regular", books: "regular", broadcast: "regular", "cards-three": "regular", "caret-right": "regular", "circle-notch": "bold",
  check: "bold", "check-circle": "regular", "closed-captioning": "regular", "clock-counter-clockwise": "regular", "film-strip": "regular",
  gear: "regular", globe: "regular", heart: "regular", "heart-fill": "fill", house: "regular", image: "regular", info: "regular",
  "lock-key": "regular", "magnifying-glass": "regular", "music-notes": "regular", pause: "fill", play: "fill", "shield-check": "regular",
  "sign-out": "regular", "skip-forward": "fill", sparkle: "regular", stack: "regular", star: "fill", tag: "duotone", subtitles: "regular", television: "regular",
  translate: "regular", user: "regular", "warning-circle": "regular", "arrow-up": "regular", x: "regular",
  "android-logo-fill": "fill", "apple-logo-fill": "fill", browser: "regular", desktop: "regular", "device-tablet": "regular", "game-controller": "regular", laptop: "regular", "linux-logo-fill": "fill", "windows-logo-fill": "fill",
  "caret-down": "regular", "device-mobile": "regular", "download-simple": "regular", gauge: "regular", "monitor-play": "regular", "sliders-horizontal": "regular",
  "list-numbers": "regular", microphone: "regular", plus: "regular", "television-simple": "regular", "user-switch": "regular", "user-minus": "regular", "caret-left": "regular", eye: "regular", "eye-slash": "regular",
  compass: "regular", bell: "regular", "bookmark-simple": "regular", "bookmark-simple-fill": "fill", tray: "regular", flag: "regular", headphones: "regular",
  "funnel-simple": "regular", moon: "regular", "arrow-down": "regular", hourglass: "regular", prohibit: "regular", "pencil-simple": "regular", "chat-circle-text": "regular",
  users: "regular", "skip-back": "fill", "user-circle": "regular", "list-bullets": "regular", "caret-up": "regular",
  // Status chips: lib/ts/status.ts.
  "calendar-blank": "regular", "circle-dashed": "regular", "circle-half": "regular", queue: "regular", "tray-arrow-down": "regular", "x-circle": "regular",
};

// Sprite name -> slug, for device brands Phosphor doesn't draw. See lib/ts/device.ts.
const MARKS = {
  "mark-archlinux": "archlinux", "mark-brave": "brave", "mark-chrome": "googlechrome", "mark-debian": "debian", "mark-duckduckgo": "duckduckgo", "mark-fedora": "fedora",
  "mark-firefox": "firefoxbrowser", "mark-googletv": "googletv", "mark-linuxmint": "linuxmint", "mark-manjaro": "manjaro", "mark-nixos": "nixos", "mark-nvidia": "nvidia",
  "mark-opensuse": "opensuse", "mark-opera": "opera", "mark-playstation": "playstation", "mark-popos": "popos", "mark-safari": "safari", "mark-steamdeck": "steamdeck",
  "mark-ubuntu": "ubuntu", "mark-vivaldi": "vivaldi",
};

const source = (name, weight) => readFileSync(`node_modules/@phosphor-icons/core/assets/${weight}/${name.replace(/-fill$/, "")}${weight === "regular" ? "" : `-${weight}`}.svg`, "utf8").replace(/fill="currentColor"/, 'fill="#ffffff"');
const inner = (svg) => svg.replace(/<!--[\s\S]*?-->\s*/, "").replace(/^<svg[^>]*>/, "").replace(/<\/svg>\s*$/, "");

const names = [...Object.keys(ICONS), ...Object.keys(MARKS)].sort();
const rows = Math.ceil(names.length / COLUMNS);
const cells = names.map((name, index) => {
  const x = (index % COLUMNS) * CELL;
  const y = Math.floor(index / COLUMNS) * CELL;
  const [box, body] = MARKS[name]
    ? ["0 0 24 24", inner(readFileSync(`node_modules/simple-icons/icons/${MARKS[name]}.svg`, "utf8")).replace(/<title>.*?<\/title>/, "")]
    : ["0 0 256 256", inner(source(name, ICONS[name]))];
  return { name, x, y, body: `<svg x="${x}" y="${y}" width="${CELL}" height="${CELL}" viewBox="${box}" fill="#ffffff">${body}</svg>` };
});
const sheet = `<svg xmlns="http://www.w3.org/2000/svg" width="${COLUMNS * CELL}" height="${rows * CELL}">${cells.map((cell) => cell.body).join("")}</svg>`;
writeFileSync("public/icons.png", new Resvg(sheet, { fitTo: { mode: "original" } }).render().asPng());

// Colored, so it stays out of the tinted sheet.
const brand = readFileSync("../web/static/favicon.svg", "utf8");
const mark = (size) => new Resvg(brand, { fitTo: { mode: "width", value: size } }).render().asPng();
writeFileSync("public/brand.png", mark(256));

// What each store's launcher draws.
const write = (path, png) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, png); };
write("hosts/webos/icon.png", mark(80));
write("hosts/webos/largeIcon.png", mark(130));
write("hosts/tizen/icon.png", mark(512));
write("hosts/android/app/src/main/res/mipmap-xhdpi/ic_launcher.png", mark(192));
// The Android TV tile uses the page's background.
const placed = (x, y, size) => `<svg x="${x}" y="${y}" width="${size}" height="${size}" viewBox="0 0 64 64">${inner(brand)}</svg>`;
const canvas = (width, height, fill, body) => new Resvg(`<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}"><rect width="${width}" height="${height}" fill="${fill}"/>${body}</svg>`).render().asPng();
write("hosts/android/app/src/main/res/drawable-xhdpi/banner.png", canvas(320, 180, "#07080b", placed(110, 40, 100)));
// Android 8 on crops the launcher icon to its own shape, a circle on Google TV, and fills
// around a plain PNG in white. As layers, the shape is the mark's lime all the way out
// (colors.xml), with only the glyph on top, inside the mask's 72dp of the 108dp layer, at
// 432px for xxxhdpi.
const glyph = inner(brand).replace(/<path fill="#d4ff5a"[^>]*\/>\s*/, "");
write("hosts/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher_foreground.png", new Resvg(`<svg xmlns="http://www.w3.org/2000/svg" width="432" height="432"><svg x="96" y="96" width="240" height="240" viewBox="0 0 64 64">${glyph}</svg></svg>`).render().asPng());

const table = cells.map((cell) => `  "${cell.name}": [${cell.x}, ${cell.y}],`).join("\n");
writeFileSync("src/lib/icons.generated.ts", `// SPDX-License-Identifier: AGPL-3.0-only
//
// Generated by scripts/build-icons.mjs. Each icon's top-left in public/icons.png.

export const ICON_CELL = ${CELL};
export const ICON_CELLS = {
${table}
} as const;

export type IconName = keyof typeof ICON_CELLS;
`);
console.log(`${names.length} icons, ${COLUMNS * CELL}×${rows * CELL}`);
