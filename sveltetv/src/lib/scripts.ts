// SPDX-License-Identifier: AGPL-3.0-only
//
// Text in scripts the Inter atlases don't hold: CJK, Hangul, Arabic, Hebrew,
// Thai, Devanagari and the rest. The renderer draws SDF text from one atlas
// per weight and has no fallback, so such a run would draw blank. Instead it
// is drawn once by the platform's own fonts on a 2D canvas, which shapes it
// (Arabic joining, Indic conjuncts, right-to-left order), and shown as a
// texture tinted like text. Nothing ships for it: no glyphs are added to the
// atlases or the package. Without a canvas, a title falls back to another
// name the atlas can draw (its original or sort title), so it's never blank.

import { ATLAS_RANGES } from "$lib/atlasRanges.js";

// Marks the atlas needn't draw for a line to read: joiners, variation selectors, direction marks.
const INVISIBLE = /[​-‏‪-‮⁠-⁤︀-️﻿]/u;

/** Whether the atlas holds code point `code`. */
export function inAtlas(code: number): boolean {
  for (const [from, to] of ATLAS_RANGES) if (code >= from && code <= to) return true;
  return false;
}

/** Whether every character of `text` draws from the atlas. */
export function atlasCovers(text: string): boolean {
  for (const char of text) {
    const code = char.codePointAt(0)!;
    if (!inAtlas(code) && code !== 0x0a && code !== 0x09 && !INVISIBLE.test(char)) return false;
  }
  return true;
}

// Hebrew, Arabic, Syriac, Thaana, NKo and their presentation forms.
const RTL = /[֐-ࣿיִ-﷿ﹰ-ﻼ]/u;
const STRONG = /[\p{L}]/u;

/** Whether `text` reads right to left: its first letter is from a right-to-left script. */
export function readsRightToLeft(text: string): boolean {
  for (const char of text) if (STRONG.test(char)) return RTL.test(char);
  return false;
}

/**
 * The first of `names` that can be drawn: by the atlas, or, when `canvas`,
 * by the platform's fonts. Failing all, the first, as it is.
 */
export function drawableName(names: readonly (string | null | undefined)[], canvas: boolean): string {
  const given = names.filter((name): name is string => !!name?.trim());
  return given.find((name) => canvas || atlasCovers(name)) ?? given[0] ?? "";
}

// Where a line may break: after spaces, and between any two characters of a
// script written without them (CJK, Hangul syllables are spaced, Thai isn't).
const UNSPACED = /[฀-๿຀-໿က-႟　-鿿豈-﫿＀-￯]/u;

function pieces(text: string): string[] {
  const out: string[] = [];
  let word = "";
  for (const char of text) {
    if (char === " ") { out.push(`${word} `); word = ""; }
    else if (UNSPACED.test(char)) { if (word) out.push(word); out.push(char); word = ""; }
    else word += char;
  }
  if (word) out.push(word);
  return out;
}

/**
 * `text` broken into at most `maxLines` lines no wider than `width`, as
 * `measure` sizes a string; the last ends in "…" when text is left over.
 * A word wider than a line breaks between characters.
 */
export function wrapLines(text: string, width: number, maxLines: number, measure: (text: string) => number): string[] {
  const lines: string[] = [];
  let line = "";
  const queue = pieces(text.replace(/\s+/g, " ").trim());
  while (queue.length) {
    const piece = queue.shift()!;
    if (measure((line + piece).trimEnd()) <= width) { line += piece; continue; }
    if (!line) {
      // Too wide alone: take what fits of it, a character at a time.
      const chars = Array.from(piece);
      let fit = chars[0]!;
      for (let index = 1; index < chars.length && measure(fit + chars[index]) <= width; index++) fit += chars[index];
      line = fit;
      queue.unshift(chars.slice(Array.from(fit).length).join(""));
      if (!queue[0]) queue.shift();
    } else queue.unshift(piece);
    lines.push(line.trimEnd());
    line = "";
    if (lines.length === maxLines) break;
  }
  if (line && lines.length < maxLines) lines.push(line.trimEnd());
  else if (queue.length || line) {
    let last = lines[lines.length - 1] ?? "";
    while (last && measure(`${last}…`) > width) last = Array.from(last).slice(0, -1).join("").trimEnd();
    lines[lines.length - 1] = `${last}…`;
  }
  return lines;
}
