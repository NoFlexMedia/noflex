// SPDX-License-Identifier: AGPL-3.0-only

import { SCREEN } from "$theme";

/** Fit the design whole and leave any excess on each side of it. */
export function sceneSize(width: number, height: number, density: number) {
  const scale = Math.min(width / SCREEN.width, height / SCREEN.height);
  const appWidth = width / scale;
  const appHeight = height / scale;
  return {
    scale, appWidth, appHeight,
    // The canvas matches the panel's own pixels: a window larger than the design on a
    // scaled desktop (4K at 150%) would otherwise draw at 2560 and be stretched to 3840.
    physicalRatio: density || 1,
    originX: (appWidth - SCREEN.width) / 2,
    originY: (appHeight - SCREEN.height) / 2,
  };
}
