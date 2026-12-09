// SPDX-License-Identifier: AGPL-3.0-only
//
// Moving through a queue in play order, as repeat has it. Pure, so the node
// tests hold it.

export type RepeatMode = "OFF" | "ALL" | "ONE";

/** As much of a queue item (`PlayQueueEntry`) as moving through a queue reads. */
export interface QueueItem { itemId: number; origin: string }

/** The item after `current` in play order, as repeat has it; null at the end. */
export function following<T extends QueueItem>(items: readonly T[], current: number | null, repeat: RepeatMode, steps = 1): T | null {
  if (!items.length) return null;
  if (repeat === "ONE" && current != null) return items.find((item) => item.itemId === current) ?? null;
  const at = items.findIndex((item) => item.itemId === current);
  const index = at + steps;
  if (index < items.length) return items[index] ?? null;
  return repeat === "ALL" ? items[index % items.length] ?? null : null;
}

/** The item before `current`; the first item has none unless the queue repeats. */
export function preceding<T extends QueueItem>(items: readonly T[], current: number | null, repeat: RepeatMode): T | null {
  const at = items.findIndex((item) => item.itemId === current);
  if (at > 0) return items[at - 1] ?? null;
  return repeat === "ALL" && items.length ? items.at(-1) ?? null : null;
}

/**
 * Where the queue reads as Now playing's sections: what played, what the
 * listener added to play next, and the rest of the source.
 */
export function sections<T extends QueueItem>(items: readonly T[], current: number | null): { played: T[]; next: T[]; rest: T[] } {
  const at = items.findIndex((item) => item.itemId === current);
  const played = at > 0 ? items.slice(0, at) : [];
  const upcoming = items.slice(at + 1);
  let split = 0;
  while (upcoming[split]?.origin === "ADDED") split++;
  return { played, next: upcoming.slice(0, split), rest: upcoming.slice(split) };
}
