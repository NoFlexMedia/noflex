// SPDX-License-Identifier: AGPL-3.0-only
//
// Where Now playing puts its parts (DESIGN.md Music): the art and words side
// by side, or, with the queue or lyrics open, the art over the words on the
// left and the pane on the right. The left column is as wide as the
// transport row needs, so the pane never covers its last buttons.

import { GUTTER, SCREEN } from "$theme";
import { transportGapWithin, transportRowWidth } from "$components/player/transport";

/** The art's side with nothing open, and the narrowest the left column gets with a pane. */
const ART_WIDE = 640;
const ART_NARROW = 440;
const COLUMN = 820;
/** Between the left column and the pane. */
const PANE_GAP = 64;
const ROW_GAP_WIDE = 16;
const ROW_GAP_NARROW = 8;

export interface NowPlayingLayout {
  art: number;
  artX: number;
  artY: number;
  infoX: number;
  infoY: number;
  /** The words, the seek bar and the transport row all span this. */
  infoWidth: number;
  barY: number;
  rowY: number;
  rowGap: number;
  paneX: number;
  paneWidth: number;
}

/** The layout with a pane open or not, for a transport row of `buttons` (the play button and `small` others). */
export function nowPlayingLayout(pane: boolean, buttons: { primary: number; small: number }): NowPlayingLayout {
  const artX = GUTTER + 96;
  if (!pane) {
    const infoX = artX + ART_WIDE + 96;
    const infoWidth = SCREEN.width - infoX - GUTTER - 40;
    return {
      art: ART_WIDE, artX, artY: 150, infoX, infoY: 150, infoWidth, barY: 600, rowY: 760,
      rowGap: transportGapWithin(infoWidth, buttons.primary, buttons.small, ROW_GAP_WIDE),
      paneX: SCREEN.width, paneWidth: 0,
    };
  }
  const infoWidth = Math.max(COLUMN, transportRowWidth(buttons.primary, buttons.small, ROW_GAP_NARROW));
  const artY = 110;
  const infoY = artY + ART_NARROW + 40;
  const paneX = artX + infoWidth + PANE_GAP;
  return {
    art: ART_NARROW, artX, artY, infoX: artX, infoY, infoWidth, barY: infoY + 190, rowY: infoY + 360,
    rowGap: ROW_GAP_NARROW, paneX, paneWidth: SCREEN.width - paneX - GUTTER,
  };
}
