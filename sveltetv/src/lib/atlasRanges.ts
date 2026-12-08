// SPDX-License-Identifier: AGPL-3.0-only
//
// The code points the Inter atlases hold (`scripts/build-fonts.mjs` renders
// exactly these): Latin, Greek, Cyrillic and common punctuation. CJK can't
// fit in one atlas; text in other scripts is drawn by the system's own fonts
// (`$lib/scripts.ts`).

export const ATLAS_RANGES: readonly (readonly [number, number])[] = [
  [0x20, 0x7e], [0xa0, 0x17f], [0x370, 0x3ff], [0x400, 0x45f], [0x2010, 0x2027], [0x2030, 0x203a],
  [0x20ac, 0x20ac], [0x2122, 0x2122], [0x2190, 0x2193], [0x2212, 0x2212], [0xd7, 0xd7],
];
