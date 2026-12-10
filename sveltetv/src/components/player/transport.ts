// SPDX-License-Identifier: AGPL-3.0-only
//
// The sizes of a row of `TransportButton`s, for screens that place things
// beside one.

/** The play button's circle; the rest are smaller and centred on the same line. */
export const TRANSPORT_HEIGHT = 84;
const SMALL = 72;

/** A transport button's width in the row. */
export const transportWidth = (primary: boolean): number => (primary ? TRANSPORT_HEIGHT : SMALL);

/** How wide a row of `primary` and `small` buttons is, `gap` apart. */
export function transportRowWidth(primary: number, small: number, gap: number): number {
  const buttons = primary + small;
  return primary * transportWidth(true) + small * transportWidth(false) + Math.max(0, buttons - 1) * gap;
}

/**
 * The widest gap up to `gap` that fits `primary` and `small` buttons in
 * `width`, so a full row never runs past what's beside it.
 */
export function transportGapWithin(width: number, primary: number, small: number, gap: number): number {
  const buttons = primary + small;
  if (buttons < 2) return gap;
  const room = width - transportRowWidth(primary, small, 0);
  return Math.max(0, Math.min(gap, Math.floor(room / (buttons - 1))));
}
