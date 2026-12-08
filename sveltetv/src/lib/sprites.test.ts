// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import { ICON_TIERS } from "$lib/icons.generated.js";
import { tierFor } from "$lib/sprites.js";

describe("tierFor", () => {
  it("draws a sheet no more than about 1.5 times the pixels it covers", () => {
    for (const ratio of [0.45, 0.9, 1, 1.8]) {
      for (let size = 18; size <= 96; size++) {
        const pixels = size * ratio;
        if (pixels < ICON_TIERS[0]! || pixels > ICON_TIERS[ICON_TIERS.length - 1]!) continue;
        const tier = tierFor(size, ICON_TIERS, ratio);
        expect(tier * 1.1).toBeGreaterThanOrEqual(pixels);
        expect(tier / pixels).toBeLessThanOrEqual(1.5);
      }
    }
  });

  it("falls back to the largest tier it has", () => {
    expect(tierFor(400, [24, 32], 1)).toBe(32);
  });
});
