// SPDX-License-Identifier: AGPL-3.0-only
//
// Shared-element morph between a poster card and the title page. Names are
// handed out per navigation, one element on each side, since a name shared by
// two elements in a snapshot skips the whole transition. A card is
// `[data-morph=<key>][data-work=<id>]`; the title page's poster is
// `[data-morph=title]`. Either way the name goes on its `.art`.

const NAME = "poster";

/** The card opened last, so going back (or home) can morph into it again. */
let opened: { key: string; work: string } | null = null;
/** The card being opened right now. */
let source: Element | null = null;

export function markMorph(key: string, work: string, card: Element | null): void {
  opened = { key, work };
  source = card;
}

/** Forget the card once browsing has moved on to pages that aren't titles. */
export function forgetMorph(): void {
  opened = null;
}

function art(node: Element | null | undefined): HTMLElement | null {
  return node?.querySelector<HTMLElement>(".art") ?? null;
}

function onScreen(node: Element): boolean {
  const rect = node.getBoundingClientRect();
  return rect.width > 0 && rect.bottom > 0 && rect.top < innerHeight && rect.right > 0 && rect.left < innerWidth;
}

function clear(): void {
  for (const node of document.querySelectorAll<HTMLElement>("[data-morph] .art")) node.style.removeProperty("view-transition-name");
}

function give(node: HTMLElement | null): boolean {
  clear();
  node?.style.setProperty("view-transition-name", NAME);
  return !!node;
}

/** Names what the old snapshot morphs from: the card just tapped, else this title's poster. */
export function nameSource(): boolean {
  const card = source?.isConnected ? source : null;
  source = null;
  const title = document.querySelector("[data-morph=title]");
  return give(art(card ?? (title && onScreen(title) ? title : null)));
}

function findTarget(): Element | null {
  const title = document.querySelector("[data-morph=title]");
  if (title || !opened) return title;
  const { key, work } = opened;
  const cards = [...document.querySelectorAll(`[data-morph][data-work="${CSS.escape(work)}"]`)];
  return cards.find((card) => card.getAttribute("data-morph") === key) ?? cards.find(onScreen) ?? null;
}

/**
 * Names what the new snapshot morphs into: a title's poster, or the card that
 * opened it, or failing that the same title anywhere on screen. A page's data
 * can land a moment after the navigation does, so it waits a few frames for one
 * (timers, as animation frames don't run while a transition holds rendering).
 * With none, the poster fades out where it stands (`html[data-morph=out]`).
 */
export async function nameTarget(): Promise<boolean> {
  for (let waited = 0; ; waited += 20) {
    const target = findTarget();
    if (target || waited >= 120) {
      // A rail rebuilt on Back is rolling in: the poster would land in a half-faded slot.
      const slot = target?.closest<HTMLElement>(".stagger > *");
      if (slot) slot.style.animation = "none";
      return give(art(target));
    }
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
}

/** Runs once the transition is over, so no stale name collides with the next one. */
export function settleMorph(): void {
  clear();
  delete document.documentElement.dataset.morph;
}
