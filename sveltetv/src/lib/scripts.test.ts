// SPDX-License-Identifier: AGPL-3.0-only
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { atlasCovers, drawableName, inAtlas, readsRightToLeft, wrapLines } from "$lib/scripts.js";

describe("what the atlas draws", () => {
  it("knows exactly the atlas's glyphs", () => {
    for (const weight of [400, 600, 700]) {
      const atlas = JSON.parse(readFileSync(new URL(`../../public/fonts/Inter-${weight}.msdf.json`, import.meta.url), "utf8")) as { chars: { id: number }[] };
      const held = new Set(atlas.chars.map((char) => char.id));
      for (const id of held) expect(inAtlas(id), `U+${id.toString(16)}`).toBe(true);
      for (let code = 0; code < 0x3000; code++) if (inAtlas(code)) expect(held.has(code), `U+${code.toString(16)}`).toBe(true);
    }
  });

  it("sends every other script to the platform's fonts", () => {
    expect(atlasCovers("Amélie · Ζορμπάς · Брат 2 – “quoted”")).toBe(true);
    expect(atlasCovers("Zero​width️")).toBe(true);
    for (const title of ["千と千尋の神隠し", "기생충", "وجدة", "פאודה", "ฉลาดเกมส์โกง", "जो बचे हैं संग समेट लो", "Your Name. 君の名は。"]) {
      expect(atlasCovers(title), title).toBe(false);
    }
  });
});

describe("drawableName", () => {
  it("keeps a title the platform can draw", () => {
    expect(drawableName(["君の名は。", "Your Name."], true)).toBe("君の名は。");
  });

  it("falls back to a name the atlas draws, never a blank", () => {
    expect(drawableName(["君の名は。", "Kimi no Na wa."], false)).toBe("Kimi no Na wa.");
    expect(drawableName(["君の名は。", null, " "], false)).toBe("君の名は。");
    expect(drawableName([null, "Heat"], false)).toBe("Heat");
  });
});

describe("readsRightToLeft", () => {
  it("follows the first letter", () => {
    expect(readsRightToLeft("פאודה")).toBe(true);
    expect(readsRightToLeft("2019 · وجدة")).toBe(true);
    expect(readsRightToLeft("Fauda פאודה")).toBe(false);
  });
});

describe("wrapLines", () => {
  // Every character is 10 wide.
  const measure = (text: string) => Array.from(text).length * 10;

  it("breaks at spaces and ends what's left over in an ellipsis", () => {
    expect(wrapLines("one two three four", 90, 2, measure)).toEqual(["one two", "three…"]);
    expect(wrapLines("one two", 90, 1, measure)).toEqual(["one two"]);
    expect(wrapLines("one two three", 90, 1, measure)).toEqual(["one two…"]);
  });

  it("breaks between characters of a script written without spaces", () => {
    expect(wrapLines("千と千尋の神隠し", 50, 2, measure)).toEqual(["千と千尋の", "神隠し"]);
    expect(wrapLines("千と千尋の神隠し", 50, 1, measure)).toEqual(["千と千尋…"]);
  });

  it("breaks a word too wide for a line", () => {
    expect(wrapLines("abcdefghij", 40, 3, measure)).toEqual(["abcd", "efgh", "ij"]);
  });
});
