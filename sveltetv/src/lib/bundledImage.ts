// SPDX-License-Identifier: AGPL-3.0-only

type BundledImage = "brand.png" | "icons.png";
declare const __PACKAGED_IMAGES__: Record<BundledImage, string> | undefined;

export function bundledImage(name: BundledImage): string {
  // A file: page can't supply its own images to WebGL through CORS.
  return __PACKAGED_IMAGES__?.[name] ?? `${import.meta.env.BASE_URL}${name}`;
}
