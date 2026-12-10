// SPDX-License-Identifier: AGPL-3.0-only
//
// Moving through a queue in play order, as repeat has it. Pure, so the node
// tests hold it.

export type RepeatMode = "OFF" | "ALL" | "ONE";

/**
 * As much of a queue item (`PlayQueueEntry`) as moving through a queue reads.
 * `hidden`: the listener hid its track ("Don't play this"), so moving on passes
 * over it; it plays only when it's current already or picked in the queue.
 */
export interface QueueItem { itemId: number; origin: string; hidden?: boolean }

/** The item after `current` in play order, as repeat has it, passing over hidden ones; null at the end. */
export function following<T extends QueueItem>(items: readonly T[], current: number | null, repeat: RepeatMode, steps = 1): T | null {
  if (!items.length) return null;
  if (repeat === "ONE" && current != null) return items.find((item) => item.itemId === current) ?? null;
  const at = items.findIndex((item) => item.itemId === current);
  // From just after the current item to the end, then round again from the top when the queue repeats.
  const ahead = [...items.slice(at + 1), ...(repeat === "ALL" ? items.slice(0, at + 1) : [])].filter((item) => !item.hidden);
  if (!ahead.length) return null;
  if (steps <= ahead.length) return ahead[steps - 1] ?? null;
  return repeat === "ALL" ? ahead[(steps - 1) % ahead.length] ?? null : null;
}

/** The item before `current`, passing over hidden ones; the first has none unless the queue repeats. */
export function preceding<T extends QueueItem>(items: readonly T[], current: number | null, repeat: RepeatMode): T | null {
  const at = items.findIndex((item) => item.itemId === current);
  const before = items.slice(0, Math.max(0, at)).filter((item) => !item.hidden);
  if (before.length) return before.at(-1) ?? null;
  if (repeat !== "ALL") return null;
  return items.slice(at + 1).filter((item) => !item.hidden).at(-1) ?? null;
}

/**
 * Where a queue the listener started without naming a track begins: its
 * current item, or the first after it that isn't hidden. A track they started
 * on plays whether hidden or not, so only call this when they named none.
 */
export function startingAt<T extends QueueItem>(items: readonly T[], current: number | null): T | null {
  const item = items.find((each) => each.itemId === current) ?? items[0] ?? null;
  if (!item?.hidden) return item;
  return following(items, item.itemId, "ALL");
}

/**
 * What a device that holds a window of the queue (a Cast device) is given:
 * `current` (or the first item) whether hidden or not, as the listener is
 * playing it, then the tracks after it that moving on plays, `size` in all.
 * Items with no track (gone from the listener's view) never go.
 */
export function deviceWindow<T extends QueueItem & { track?: unknown }>(items: readonly T[], current: number | null, size: number): T[] {
  const from = Math.max(0, items.findIndex((item) => item.itemId === current));
  return items.slice(from).filter((item, index) => item.track && (index === 0 || !item.hidden)).slice(0, size);
}

/**
 * What such a device should be given of `items` (the server's queue as it is
 * now) after the last of `loaded`, what it holds in order: the tracks after it
 * that moving on plays. A hidden one goes only when it's picked.
 */
export function toInsert<T extends QueueItem & { track?: unknown }>(items: readonly T[], loaded: readonly number[]): T[] {
  const last = items.findIndex((item) => item.itemId === loaded.at(-1));
  if (last < 0) return [];
  const have = new Set(loaded);
  return items.slice(last + 1).filter((item) => item.track && !item.hidden && !have.has(item.itemId));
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
