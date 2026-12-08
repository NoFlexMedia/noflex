// SPDX-License-Identifier: AGPL-3.0-only

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { Resvg } from "@resvg/resvg-js";

const brand = readFileSync("../web/static/favicon.svg", "utf8");
const inner = (svg) => svg.replace(/<!--[\s\S]*?-->\s*/, "").replace(/^<svg[^>]*>/, "").replace(/<\/svg>\s*$/, "");
const mark = (size) => new Resvg(brand, { fitTo: { mode: "width", value: size } }).render().asPng();
const write = (path, png) => { mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, png); };

// The CSS first paint uses a PNG before the scene is ready.
write("public/sprites/brand-176.png", mark(176));

// What each store's launcher draws.
write("hosts/webos/icon.png", mark(80));
write("hosts/webos/largeIcon.png", mark(130));
write("hosts/tizen/icon.png", mark(512));
write("hosts/android/app/src/main/res/mipmap-xhdpi/ic_launcher.png", mark(192));
// The launch window's mark (res/drawable/splash.xml, MainActivity), which the page's
// splash and then the scene take over at the same size and place.
write("hosts/android/app/src/main/res/drawable-nodpi/splash_mark.png", mark(256));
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
