// SPDX-License-Identifier: AGPL-3.0-only

declare const __PACKAGED_IMAGES__: Record<string, string> | undefined;

/** A sprite in `public/sprites/`, e.g. `icons-44.png`. */
export function bundledImage(name: string): string {
  // A file: page can't supply its own images to WebGL through CORS.
  return __PACKAGED_IMAGES__?.[name] ?? `${import.meta.env.BASE_URL}sprites/${name}`;
}

/** The tiers a packaged build embeds, else all of them. */
export function bundledTiers(prefix: "icons" | "brand", tiers: readonly number[]): readonly number[] {
  if (typeof __PACKAGED_IMAGES__ === "undefined" || !__PACKAGED_IMAGES__) return tiers;
  const images = __PACKAGED_IMAGES__;
  return tiers.filter((tier) => `${prefix}-${tier}.png` in images);
}
