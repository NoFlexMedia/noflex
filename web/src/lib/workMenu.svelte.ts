// SPDX-License-Identifier: AGPL-3.0-only
//
// The one menu every card opens (`WorkMenu`, mounted once by the layout), so a
// screen of cards carries a button each rather than a menu each.

export interface WorkMenuRequest {
  work: any;
  /** The card's two lines, which head the menu so it's clear what it acts on. */
  heading: string;
  line: string;
  /** The card's morph key, so Go to title carries its poster across. */
  key: string | null;
  card: Element | null;
  /** What the menu opens beside: the kebab, or the point right-clicked. */
  anchor: Element | { getBoundingClientRect(): DOMRect } | null;
  /** Where focus goes back to when it closes. */
  returnTo: HTMLElement | null;
  /** A bottom sheet, for a long press on a touch screen. */
  sheet: boolean;
}

export const workMenu = $state<{ open: boolean; request: WorkMenuRequest | null }>({ open: false, request: null });

export function openWorkMenu(request: WorkMenuRequest): void {
  workMenu.request = request;
  workMenu.open = true;
}

/** A zero-size anchor at a point, for a menu opened where the pointer is. */
export function pointAnchor(x: number, y: number): { getBoundingClientRect(): DOMRect } {
  return { getBoundingClientRect: () => new DOMRect(x, y, 0, 0) };
}

/**
 * The title an administrator is managing from a menu (Edit details…), for the
 * one `ManageSheet` the layout mounts: music's albums, artists and tracks have
 * no detail page of their own to hold the sheet.
 */
export const managed = $state<{ id: string | null }>({ id: null });
