// SPDX-License-Identifier: AGPL-3.0-only
//
// Where focus goes when no key put it there.
//
// - **Back returns to the card or row it left.** Anything worth coming back to carries a
//   `place`, naming it on its page (`work:<id>`, `grid:<index>`, `setting:<section>:…`),
//   and Shell keeps the last one per page. A page reached any other way starts at its top.
// - **What's taken away under focus hands it on**: a rail losing its last card, say.
// - **A page with nothing to focus gives it to the navigation**, the way on from there.

import { activeElement, type ElementNode } from "@solidtv/solid";

const KEPT = 32;
const places = new Map<string, string>();
// The pages Back would return through, mirroring the history.
const trail: string[] = [];
let page = "";
let pending: string | undefined;

const pathname = (path: string) => path.split("?")[0];

/**
 * Shell, as Back is pressed: look for the place focus last had on the page before. Set
 * now, as the route's page is built ahead of anything hearing that it changed. A page
 * kept alive still has its focus, which a place found again would only move.
 */
export function leaveBack(keptAlive: (path: string) => boolean): void {
  const to = trail[trail.length - 2];
  pending = to === undefined || keptAlive(pathname(to)) ? undefined : places.get(to);
}

/** Shell, as the route changes, by Back or otherwise. */
export function arrive(path: string, back: boolean): void {
  if (back) trail.pop();
  // The same page with other parameters (Search's text) replaces itself.
  else if (trail.length && pathname(trail[trail.length - 1]!) === pathname(path)) trail.pop();
  else pending = undefined;
  if (trail[trail.length - 1] !== path) trail.push(path);
  if (trail.length > KEPT) trail.shift();
  page = path;
}

/**
 * Shell, as focus moves on the page showing: the nearest `place` above it is where it
 * is. Somewhere without one forgets the page's place, unless it's `aside` from the page,
 * like a sheet over it.
 */
export function noteFocus(element: ElementNode): void {
  for (let node: ElementNode | undefined = element; node; node = node.parent) {
    if (node.aside) return;
    if (typeof node.place === "string") {
      places.delete(page);
      places.set(page, node.place);
      if (places.size > KEPT) places.delete(places.keys().next().value as string);
      return;
    }
  }
  places.delete(page);
}

export function focusInAside(): boolean {
  for (let node = activeElement() as ElementNode | undefined; node; node = node.parent) {
    if (node.aside) return true;
  }
  return false;
}

/** A key was pressed: the viewer has moved on, and nothing arriving late takes focus from them. */
export function settle(): void { pending = undefined; }

/** The place Back is looking for on this page, until it's found or the viewer moves. */
export const sought = (): string | undefined => pending;
/** Whether Back has brought the viewer here, to a place not yet found: what was on the page is wanted again. */
export const returning = (): boolean => pending !== undefined;

/** The place Back is looking for, if it starts with `prefix`, for whoever builds it there to take. */
export function claim(prefix: string): string | undefined {
  if (pending === undefined || pending.indexOf(prefix) !== 0) return undefined;
  const found = pending;
  pending = undefined;
  return found;
}

/** Call as something with a `place` mounts or changes it: focus goes there if it's the place Back is looking for. */
export function offer(node: ElementNode): void {
  if (pending === undefined) return;
  queueMicrotask(() => {
    if (pending === undefined || node.place !== pending || !attached(node)) return;
    pending = undefined;
    reveal(node);
  });
}

/** Focus `node` as the keys would have reached it: each row and column on the way up selects the way down and scrolls to it. */
export function reveal(node: ElementNode): void {
  for (let child = node, parent = node.parent; parent; child = parent, parent = parent.parent) {
    const scrollTo = parent.scrollToIndex as ((index: number, options?: { noFocus?: boolean }) => void) | undefined;
    const index = parent.children.indexOf(child);
    if (typeof scrollTo === "function" && index >= 0 && parent.selected !== index) scrollTo.call(parent, index, { noFocus: true });
  }
  node.setFocus();
}

function attached(node: ElementNode): boolean {
  for (let child = node, parent = node.parent; parent; child = parent, parent = parent.parent) {
    if (parent.children.indexOf(child) < 0) return false;
  }
  return true;
}

function holds(node: ElementNode, element: ElementNode | undefined): boolean {
  for (let at = element; at; at = at.parent) if (at === node) return true;
  return false;
}

/**
 * `onDestroy` for what can be taken away while it holds focus (a card, a rail): focus
 * moves to what's left nearby rather than staying on something gone, where no key reaches.
 */
export function handFocusOn(this: ElementNode): void {
  const gone = activeElement() as ElementNode | undefined;
  if (!holds(this, gone)) return;
  const from = this.parent;
  // After the rest of the change: a page being replaced focuses its successor first.
  queueMicrotask(() => {
    if (activeElement() !== gone) return;
    for (let node = from; node; node = node.parent) {
      if (!attached(node) || !node.children.length) continue;
      if ((node.selected ?? 0) >= node.children.length) node.selected = node.children.length - 1;
      node.setFocus();
      return;
    }
  });
}

let toNav: ((from: ElementNode) => boolean) | undefined;

/** Shell: how a page with nothing to focus hands it to the navigation. False when `from` isn't in a page. */
export function setNavigation(handler: (from: ElementNode) => boolean): void { toNav = handler; }

/** `forwardFocus` for a page with nothing on it to focus, like an empty state with no action. */
export function focusNavigation(this: ElementNode): boolean { return toNav?.(this) ?? false; }
