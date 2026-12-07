// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { subtitleBottom } from "$player";

// A 2.39:1 film on a 1080-line screen leaves a 139-line bar under the picture.
const wide = { screen: 1080, picture: 803, floor: 27, line: 66, pair: 132 };
const under = (1080 - 803) / 2 - 803 * 0.02;

describe("subtitleBottom", () => {
  it("holds the bottom line still where two lines don't fit under the picture", () => {
    const one = subtitleBottom("below", { ...wide, text: 66 });
    const two = subtitleBottom("below", { ...wide, text: 132 });
    expect(one).toBe(two);
    // A single line sits wholly under the picture.
    expect(one + 66).toBeCloseTo(under);
  });

  it("hangs every subtitle from the picture where two lines fit, its top held still", () => {
    // Portrait on a phone: the bars dwarf the picture.
    const tall = { screen: 800, picture: 220, floor: 20, line: 24, pair: 48 };
    const room = (800 - 220) / 2 - 220 * 0.02;
    for (const text of [24, 48]) expect(subtitleBottom("below", { ...tall, text }) + text).toBeCloseTo(room);
  });

  it("sits as low as it may when even one line overflows the bar", () => {
    expect(subtitleBottom("below", { screen: 1080, picture: 1080, floor: 27, line: 66, pair: 132, text: 66 })).toBe(27);
  });

  it("keeps on the picture inside it, above the bar", () => {
    expect(subtitleBottom("picture", { ...wide, text: 66 })).toBeGreaterThan((1080 - 803) / 2);
  });

  it("rises above whatever the floor holds clear", () => {
    for (const place of ["below", "picture", "screen"] as const) expect(subtitleBottom(place, { ...wide, text: 66, floor: 300 })).toBe(300);
  });
});
