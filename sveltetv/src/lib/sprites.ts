// SPDX-License-Identifier: AGPL-3.0-only
//
// Which size of the icon sheets and the mark to draw. The renderer samples textures
// without mipmaps, so a sprite much larger than the pixels it covers aliases.

import { BRAND_TIERS, ICON_TIERS } from "$lib/icons.generated.js";

/** Device pixels per design pixel, set once the scene is fitted to the panel. */
let devicePixels = 1;

export function setDevicePixels(ratio: number) {
  if (ratio > 0 && Number.isFinite(ratio)) devicePixels = ratio;
}

/**
 * The smallest tier that covers `size` design pixels on this panel, else the largest
 * of `tiers`. Packaged builds embed only the tiers a 1080p TV draws.
 */
export function tierFor(size: number, tiers: readonly number[], ratio = devicePixels): number {
  const pixels = size * ratio;
  // A hair under counts: drawing 96 px from a 88 px sheet is sharper than from 128.
  for (const tier of tiers) if (tier * 1.1 >= pixels) return tier;
  return tiers[tiers.length - 1] ?? 0;
}

export const iconTier = (size: number, tiers: readonly number[] = ICON_TIERS) => tierFor(size, tiers);
export const brandTier = (size: number, tiers: readonly number[] = BRAND_TIERS) => tierFor(size, tiers);
