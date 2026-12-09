// SPDX-License-Identifier: AGPL-3.0-only

import { describe, expect, it } from "vitest";
import { ICON_VECTORS } from "$lib/icons.js";
import { SKIP_STEPS } from "$lib/settings.svelte.js";

describe("skip arrows", () => {
  // The player names `seek-back-${step}`; scripts/build-icons.mjs draws one per step.
  it.each([...SKIP_STEPS, 15, 30])("draw %s seconds both ways", (step) => {
    expect(ICON_VECTORS).toHaveProperty([`seek-back-${step}`]);
    expect(ICON_VECTORS).toHaveProperty([`seek-forward-${step}`]);
  });
});
