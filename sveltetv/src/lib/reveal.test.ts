// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { revealPosition } from "$lib/reveal.js";

// A title page: the column rests at 0 under a 1200-tall screen, its details 760 tall.
const view = { top: 0, height: 1200 };
const rail = (top: number, height = 372) => ({ section: { top, height }, card: { top: top + 72, height: 252 } });

describe("revealPosition", () => {
  it("leaves the details in view while the focused card is on screen", () => {
    const { card, section } = rail(768);
    expect(revealPosition(0, 0, view, card, section)).toBe(0);
  });

  it("scrolls a rail below the screen up only until all of it shows", () => {
    const { card, section } = rail(1356);
    expect(revealPosition(0, 0, view, card, section)).toBe(1200 - 1728);
  });

  it("lines a rail above the screen up with the top, where the column rests", () => {
    const { card, section } = rail(768);
    expect(revealPosition(-1400, 0, view, card, section)).toBe(-768);
  });
});
