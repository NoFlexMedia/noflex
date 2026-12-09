// SPDX-License-Identifier: AGPL-3.0-only

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { inflateSync } from "node:zlib";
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

// The player's skip arrows carry their step inside the ring, as the web's SkipIcon
// draws it: Phosphor's arrow with the figures outlined from Inter Bold, so the scene
// draws each as one filled vector (src/lib/icons.ts) rather than text laid over an icon.
// Rerun after changing SKIP_STEPS (src/lib/settings.svelte.ts) or the audiobook's steps.
const STEPS = [5, 10, 15, 30];
/** WOFF 1.0 to the sfnt resvg reads: inflate each table and lay them out again. */
function sfnt(woff) {
  const count = woff.readUInt16BE(12);
  const tables = [];
  for (let index = 0; index < count; index++) {
    const at = 44 + index * 20;
    const offset = woff.readUInt32BE(at + 4), packed = woff.readUInt32BE(at + 8), length = woff.readUInt32BE(at + 12);
    const raw = woff.subarray(offset, offset + packed);
    tables.push({ tag: woff.readUInt32BE(at), sum: woff.readUInt32BE(at + 16), data: packed < length ? inflateSync(raw) : Buffer.from(raw) });
  }
  const out = Buffer.alloc(tables.reduce((size, table) => size + ((table.data.length + 3) & ~3), 12 + 16 * count));
  let power = 1, log = 0;
  while (power * 2 <= count) { power *= 2; log++; }
  out.writeUInt32BE(woff.readUInt32BE(4), 0);
  out.writeUInt16BE(count, 4); out.writeUInt16BE(power * 16, 6); out.writeUInt16BE(log, 8); out.writeUInt16BE((count - power) * 16, 10);
  let offset = 12 + 16 * count;
  tables.forEach((table, index) => {
    const at = 12 + index * 16;
    out.writeUInt32BE(table.tag, at); out.writeUInt32BE(table.sum, at + 4); out.writeUInt32BE(offset, at + 8); out.writeUInt32BE(table.data.length, at + 12);
    table.data.copy(out, offset);
    offset += (table.data.length + 3) & ~3;
  });
  return out;
}
const bold = sfnt(readFileSync("node_modules/inter-ui/Inter (web)/Inter-Bold.woff"));
const arrow = (name) => /<path d="([^"]+)"/.exec(readFileSync(`node_modules/@phosphor-icons/core/assets/regular/${name}.svg`, "utf8"))[1];
/** The figures as path data on the icon's 256-unit grid; resvg lays the text out and outlines it. */
function figures(seconds) {
  // A pair of digits at 0.3 of the icon reaches the arrowhead's bar, so it sets smaller (web's SkipIcon).
  const size = String(seconds).length > 1 ? 67 : 77;
  const baseline = Math.round(133 + (0.727 * size) / 2);
  const text = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256"><text x="128" y="${baseline}" font-size="${size}" font-weight="700" font-family="Inter" text-anchor="middle">${seconds}</text></svg>`;
  const outlined = new Resvg(text, { font: { fontBuffers: [bold], loadSystemFonts: false, defaultFontFamily: "Inter" } }).toString();
  const paths = [...outlined.matchAll(/ d="([^"]+)"/g)].map((match) => match[1]);
  if (!paths.length) throw new Error(`no outline for ${seconds}`);
  return paths.join(" ");
}
for (const seconds of STEPS) {
  for (const [way, name] of [["back", "arrow-counter-clockwise"], ["forward", "arrow-clockwise"]]) {
    const svg = `<!-- SPDX-License-Identifier: AGPL-3.0-only -->
<!-- Generated by scripts/build-icons.mjs from Phosphor's ${name} and Inter Bold. -->
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" fill="currentColor"><path d="${arrow(name)}"/><path d="${figures(seconds)}"/></svg>
`;
    write(`src/icons/seek-${way}-${seconds}.svg`, svg);
  }
}
