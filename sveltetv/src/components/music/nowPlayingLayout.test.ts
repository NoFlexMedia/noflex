// SPDX-License-Identifier: AGPL-3.0-only
//
// Now playing's transport row stays clear of the queue and lyrics pane and
// of the screen's edge, however many tools it holds (Lyrics shows only once
// a track has some).

import { expect, it } from "vitest";
import { transportRowWidth } from "$components/player/transport";
import { GUTTER, SCREEN } from "$theme";
import { nowPlayingLayout } from "./nowPlayingLayout";

for (const small of [11, 12]) {
  const buttons = { primary: 1, small };
  it(`keeps ${small + 1} buttons left of the pane`, () => {
    const layout = nowPlayingLayout(true, buttons);
    const rowEnd = layout.infoX + transportRowWidth(1, small, layout.rowGap);
    expect(rowEnd).toBeLessThanOrEqual(layout.infoX + layout.infoWidth);
    expect(rowEnd).toBeLessThan(layout.paneX);
    expect(layout.paneWidth).toBeGreaterThanOrEqual(720);
    expect(layout.paneX + layout.paneWidth).toBeLessThanOrEqual(SCREEN.width - GUTTER);
  });
  it(`keeps ${small + 1} buttons on screen with nothing open`, () => {
    const layout = nowPlayingLayout(false, buttons);
    expect(layout.infoX + transportRowWidth(1, small, layout.rowGap)).toBeLessThanOrEqual(layout.infoX + layout.infoWidth);
    expect(layout.infoX + layout.infoWidth).toBeLessThanOrEqual(SCREEN.width - GUTTER);
  });
}
