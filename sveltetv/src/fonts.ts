// SPDX-License-Identifier: AGPL-3.0-only

import type { FontLoadOptions } from "svelte-tv-native";

type Weight = 400 | 600 | 700;
declare const __PACKAGED_FONT_ATLASES__: Record<Weight, { atlasUrl: string; atlasDataUrl: string }> | undefined;

const base = import.meta.env.BASE_URL;
const metrics = { ascender: 2728, descender: -680, lineGap: 0, unitsPerEm: 2816 };

function face(fontFamily: string, weight: Weight): FontLoadOptions {
  return {
    type: "msdf",
    fontFamily,
    ...(__PACKAGED_FONT_ATLASES__?.[weight] ?? {
      atlasUrl: `${base}fonts/Inter-${weight}.msdf.png`,
      atlasDataUrl: `${base}fonts/Inter-${weight}.msdf.json`,
    }),
    metrics,
  };
}

export const fonts = [face("Inter", 400), face("Inter600", 600), face("Inter700", 700)];
