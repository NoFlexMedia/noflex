// SPDX-License-Identifier: AGPL-3.0-only
//
// The opening: the mark the launcher and the page showed, centred, carries on into the
// scene and flies to where the first screen draws its own. A mark that is waiting for
// it to land stays hidden, so what moves is the one mark, never a copy over another.

export type MarkSpot = "nav" | "profiles";

export const opening = $state({
  /** Where the flying mark lands, while it flies. */
  landing: undefined as MarkSpot | undefined,
});

/** Whether a page's own mark at `spot` should hide while the opening mark flies to it. */
export const awaitsMark = (spot: MarkSpot | undefined) => !!spot && opening.landing === spot;

/** Drops the page's splash (styles.css), which shows through wherever the canvas is clear. */
export function endPageSplash() {
  if (typeof document !== "undefined") document.documentElement.classList.remove("splash");
}
