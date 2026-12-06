// SPDX-License-Identifier: AGPL-3.0-only
//
// The one menu every Photos card opens (`components/photos/CardMenu.svelte`,
// mounted once by the Photos layout): an album's or a person's quick
// actions, from its kebab, a right click or a long press, as a poster's are
// (`WorkCard`).

import { pointAnchor } from "$lib/workMenu.svelte.js";

export { pointAnchor };

type Anchor = Element | { getBoundingClientRect(): DOMRect };

export interface CardMenuRequest {
  /** What it acts on: a `PhotoAlbumCard` album or a `PhotoClusterCard` person or pet. */
  album?: any;
  cluster?: any;
  /** Follows a change the card's list doesn't pick up from the cache (a delete, a merge). */
  onchanged?: (() => void) | null;
  card: Element | null;
  /** What the menu opens beside: the kebab, or the point right-clicked. */
  anchor: Anchor | null;
  /** Where focus goes back to when it closes. */
  returnTo: HTMLElement | null;
  /** A bottom sheet, for a long press on a touch screen. */
  sheet: boolean;
}

export const cardMenu = $state<{ open: boolean; request: CardMenuRequest | null }>({ open: false, request: null });

export function openCardMenu(request: CardMenuRequest): void {
  cardMenu.request = request;
  cardMenu.open = true;
}

const PRESS_MS = 500;
const SLOP = 10;

/**
 * A card's ways into its menu besides the kebab: a long press on touch opens
 * it as a sheet, a right click (or the menu key) beside the pointer. Moving
 * the finger cancels a press, and the click its release makes is swallowed
 * so the card doesn't open too. `open(anchor, sheet)` opens the menu, with
 * `null` for the kebab's own anchor.
 */
export class MenuPress {
  #open: (anchor: Anchor | null, sheet: boolean) => void;
  #press: { x: number; y: number; timer: ReturnType<typeof setTimeout> } | null = null;
  #swallow = false;

  constructor(open: (anchor: Anchor | null, sheet: boolean) => void) {
    this.#open = open;
  }

  down = (event: PointerEvent): void => {
    if (event.pointerType !== "touch" || !event.isPrimary) return;
    clearTimeout(this.#press?.timer);
    this.#press = { x: event.clientX, y: event.clientY, timer: setTimeout(this.#long, PRESS_MS) };
  };

  move = (event: PointerEvent): void => {
    if (this.#press && Math.hypot(event.clientX - this.#press.x, event.clientY - this.#press.y) > SLOP) this.end();
  };

  end = (): void => {
    clearTimeout(this.#press?.timer);
    this.#press = null;
    // No click follows a press some browsers took as their own; don't eat the next tap.
    if (this.#swallow) setTimeout(() => (this.#swallow = false), 400);
  };

  #long = (): void => {
    clearTimeout(this.#press?.timer);
    this.#press = null;
    this.#swallow = true;
    navigator.vibrate?.(8);
    this.#open(null, true);
  };

  /** Ending a long press makes no click, so no focus moves out of the sheet it opened either. */
  touchEnd = (event: TouchEvent): void => {
    if (this.#swallow) event.preventDefault();
  };

  /** The card's own click: none after a long press. */
  click = (event: MouseEvent): void => {
    if (!this.#swallow) return;
    event.preventDefault();
    this.#swallow = false;
  };

  contextMenu = (event: MouseEvent): void => {
    event.preventDefault();
    if (this.#swallow || this.#press || matchMedia("(hover: none)").matches) {
      // A touch's own long press (Android's) beat the timer to it.
      if (this.#press) this.#long();
      return;
    }
    // From the keyboard (the menu key, Shift+F10) there's no point to open at.
    const keyboard = event.button !== 2 || (!event.clientX && !event.clientY);
    this.#open(keyboard ? null : pointAnchor(event.clientX, event.clientY), false);
  };
}
