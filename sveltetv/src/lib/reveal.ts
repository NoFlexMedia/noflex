// SPDX-License-Identifier: AGPL-3.0-only

import { isElementNode, renderer, type ElementNode, type NavigableElement } from "svelte-tv-native";

export interface Span {
  top: number;
  height: number;
}

/** Room around a card for its focus lift and ring. */
const LIFT = 24;

/**
 * Where a column at `position` (at rest at `rest`) moves to show `card`, the
 * focused card in `section`: nowhere while the card is on screen, else just far
 * enough to bring the whole section in. Card and section are in the column's
 * coordinates, `view` (the screen) in its parent's.
 */
export function revealPosition(position: number, rest: number, view: Span, card: Span, section: Span): number {
  const top = view.top - position;
  const bottom = top + view.height;
  const cardBottom = card.top + card.height + LIFT;
  if (card.top - LIFT < top) return Math.min(rest, rest - section.top);
  if (cardBottom <= bottom) return position;
  const needed = section.height <= view.height ? Math.max(section.top + section.height, cardBottom) : cardBottom;
  return Math.min(rest, view.top + view.height - needed);
}

function offsetWithin(node: ElementNode, ancestor?: ElementNode) {
  let y = 0;
  for (let part: ElementNode | undefined = node; part && part !== ancestor; part = part.parent) y += part.y ?? 0;
  return y;
}

/** What focus lands on inside `node`, following each level's selection. */
function focusTarget(node: ElementNode) {
  for (;;) {
    const index = node.selected ?? (typeof node.forwardFocus === "number" ? node.forwardFocus : -1);
    const next = node.children[index];
    if (!isElementNode(next)) return node;
    node = next;
  }
}

/**
 * For a column's `onSelectedChanged`: scrolls only as far as it takes to show
 * the focused card in the section just selected (see `revealPosition`), on the
 * column's own transition. Returns true, which stops the column's own scroll.
 */
export function revealSection(column: NavigableElement, section: ElementNode): true {
  const root = renderer?.root;
  const position = (column._targetPosition as number | undefined) ?? column.y ?? 0;
  // The column's own scrolling measures from where it rests, so keep that before moving it.
  const rest = (column.offset ??= position);
  if (!root || !column.parent) return true;
  const card = focusTarget(section);
  const view = { top: -offsetWithin(column.parent), height: root.h };
  const next = revealPosition(position, rest, view, { top: offsetWithin(card, column), height: card.height ?? 0 },
    { top: section.y ?? 0, height: section.height ?? 0 });
  if (next !== position) {
    column.y = next;
    column._targetPosition = next;
  }
  return true;
}
