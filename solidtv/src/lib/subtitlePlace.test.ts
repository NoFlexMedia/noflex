// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { subtitleBottom } from "$player";

// A 2.39:1 film on a 1080-line screen leaves a 139-line bar under the picture.
const scope = { screen: 1080, picture: 803, floor: 40 };

describe("subtitleBottom", () => {
  it("hangs a subtitle from the picture's lower edge when the bar has room", () => {
    const bottom = subtitleBottom("below", { ...scope, text: 60 });
    // Its top sits a small gap under the picture.
    expect(bottom + 60).toBeCloseTo((1080 - 803) / 2 - 803 * 0.02);
  });

  it("sits as low as it may when the bar is too short, covering as little picture as it can", () => {
    expect(subtitleBottom("below", { ...scope, text: 120 })).toBe(40);
    expect(subtitleBottom("below", { screen: 1080, picture: 1080, floor: 40, text: 60 })).toBe(40);
  });

  it("keeps on the picture inside it, above the bar", () => {
    expect(subtitleBottom("picture", { ...scope, text: 60 })).toBeGreaterThan((1080 - 803) / 2);
  });

  it("rises above whatever the floor holds clear", () => {
    for (const place of ["below", "picture", "screen"] as const) expect(subtitleBottom(place, { ...scope, text: 60, floor: 300 })).toBe(300);
  });
});
