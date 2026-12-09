// SPDX-License-Identifier: AGPL-3.0-only
//
// Moving through a queue in play order, as repeat has it. Pure, so the node
// tests hold it.

import type { QueueItem, RepeatMode } from "./player.svelte.js";

/** The item after `current` in play order, as repeat has it; null at the end. */
export function following(items: readonly QueueItem[], current: number | null, repeat: RepeatMode, steps = 1): QueueItem | null {
  if (!items.length) return null;
  if (repeat === "ONE" && current != null) return items.find((item) => item.itemId === current) ?? null;
  const at = items.findIndex((item) => item.itemId === current);
  const index = at + steps;
  if (index < items.length) return items[index] ?? null;
  return repeat === "ALL" ? items[index % items.length] ?? null : null;
}

/** The item before `current`; the first item has none unless the queue repeats. */
export function preceding(items: readonly QueueItem[], current: number | null, repeat: RepeatMode): QueueItem | null {
  const at = items.findIndex((item) => item.itemId === current);
  if (at > 0) return items[at - 1] ?? null;
  return repeat === "ALL" && items.length ? items.at(-1) ?? null : null;
}

/**
 * Where the queue reads as Now playing's sections: what played, what the
 * listener added to play next, and the rest of the source.
 */
export function sections(items: readonly QueueItem[], current: number | null): { played: QueueItem[]; next: QueueItem[]; rest: QueueItem[] } {
  const at = items.findIndex((item) => item.itemId === current);
  const played = at > 0 ? items.slice(0, at) : [];
  const upcoming = items.slice(at + 1);
  let split = 0;
  while (upcoming[split]?.origin === "ADDED") split++;
  return { played, next: upcoming.slice(0, split), rest: upcoming.slice(split) };
}
