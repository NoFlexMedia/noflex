// SPDX-License-Identifier: AGPL-3.0-only
//
// A playlist's order as the remote changes it: a row carried a place at a
// time, then the whole list worked out to send back.

export interface Entry { id: string; kind: "WORK" | "EDITION" }

/** `order` with the entry `id` moved one place (`by` −1 or 1); the same list when it can't go further. */
export function moveEntry<T extends { id: string }>(order: readonly T[], id: string, by: -1 | 1): T[] {
  const from = order.findIndex((entry) => entry.id === id);
  const to = from + by;
  if (from < 0 || to < 0 || to >= order.length) return [...order];
  const next = [...order];
  [next[from], next[to]] = [next[to]!, next[from]!];
  return next;
}

/**
 * A single move made again on the playlist as it is now, after someone
 * else's change was refused against it: `id` goes just after `after` (first
 * without it, or where it was when `after` has gone). Null when `id` itself
 * has gone, so there's nothing to move.
 */
export function redoMove(fresh: readonly Entry[], id: string, after: string | null): Entry[] | null {
  const moved = fresh.find((entry) => entry.id === id);
  if (!moved) return null;
  const rest = fresh.filter((entry) => entry.id !== id);
  if (after != null && !rest.some((entry) => entry.id === after)) return [...fresh];
  const at = after == null ? 0 : rest.findIndex((entry) => entry.id === after) + 1;
  return [...rest.slice(0, at), moved, ...rest.slice(at)];
}

/** A single removal made again on the playlist as it is now; null when it's gone already. */
export function redoRemove(fresh: readonly Entry[], id: string): Entry[] | null {
  return fresh.some((entry) => entry.id === id) ? fresh.filter((entry) => entry.id !== id) : null;
}

/**
 * The whole playlist with `ids` (the shown entries, in their new order) put
 * where they were among every entry: what's past the loaded pages keeps its
 * place after them, and an entry missing from `ids` is taken out.
 */
export function reordered(all: readonly Entry[], ids: readonly string[], removed: readonly string[] = []): Entry[] {
  const byId = new Map(all.map((entry) => [entry.id, entry]));
  const shown = new Set(ids);
  const gone = new Set(removed);
  const head = ids.flatMap((id) => (byId.has(id) && !gone.has(id) ? [byId.get(id)!] : []));
  const tail = all.filter((entry) => !shown.has(entry.id) && !gone.has(entry.id));
  return [...head, ...tail];
}
