// SPDX-License-Identifier: AGPL-3.0-only

import { SCREEN } from "$theme";

/** Fit the design whole and leave any excess on each side of it. */
export function sceneSize(width: number, height: number, density: number) {
  const scale = Math.min(width / SCREEN.width, height / SCREEN.height);
  const appWidth = width / scale;
  const appHeight = height / scale;
  return {
    scale, appWidth, appHeight,
    physicalRatio: scale >= 1 ? 1 : density,
    originX: (appWidth - SCREEN.width) / 2,
    originY: (appHeight - SCREEN.height) / 2,
  };
}
