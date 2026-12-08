// SPDX-License-Identifier: AGPL-3.0-only

import { renderer } from "svelte-tv-native";
import { thumbAt } from "$lib/player/trickplay.js";
import type { Trickplay } from "$lib/types.js";

export function thumbnail(trick: Trickplay | null | undefined, positionMs: number) {
  const tile = thumbAt(trick, positionMs);
  if (!tile) return null;
  const { url, ...rect } = tile;
  return renderer.createTexture("SubTexture", {
    texture: renderer.createTexture("ImageTexture", { src: url }),
    ...rect,
  });
}
