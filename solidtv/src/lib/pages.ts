// SPDX-License-Identifier: AGPL-3.0-only

import { createEffect, createSignal, on } from "solid-js";
import { returning } from "$lib/focus.js";
import { cacheEpoch } from "$lib/graphql.js";
import type { Connection, Work } from "$lib/types.js";

interface Paged { items: Work[]; cursor: string | null; more: boolean; epoch: number }

// Every page a grid fetched, for Back to return to; the viewer's own, as the cache is.
const KEPT = 16;
const kept = new Map<string, Paged>();

function keep(key: string, paged: Paged): void {
  kept.delete(key);
  kept.set(key, paged);
  if (kept.size > KEPT) kept.delete(kept.keys().next().value as string);
}

/**
 * A grid's works, a page at a time as focus nears the end: `page` fetches the one after a
 * cursor of what `of` names (a library, a category), null until it's known. Reset when
 * `of` changes. Back returns to what was there, however far it had paged, so the grid's
 * place in it is.
 */
export function createPagedWorks<Of extends string>(of: () => Of | null, page: (of: Of, after: string | null) => Promise<{ works: Connection<Work> }>) {
  const [items, setItems] = createSignal<Work[]>([]);
  const [error, setError] = createSignal("");
  const [fetching, setFetching] = createSignal(true);
  let cursor: string | null = null;
  let more = true;
  let ticket = 0;

  const load = async () => {
    const input = of();
    if (!input || !more) return;
    const run = ++ticket;
    const epoch = cacheEpoch();
    setFetching(true);
    try {
      const data = await page(input, cursor);
      if (run !== ticket) return;
      const all = items().concat(data.works.nodes);
      setItems(all);
      cursor = data.works.pageInfo?.endCursor ?? null;
      more = !!data.works.pageInfo?.hasNextPage;
      if (epoch === cacheEpoch()) keep(input, { items: all, cursor, more, epoch });
      setError("");
    } catch (cause) {
      if (run === ticket) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (run === ticket) setFetching(false);
    }
  };

  const reset = () => { cursor = null; more = true; setItems([]); return load(); };
  const resume = (input: Of | null): boolean => {
    const known = input && returning() ? kept.get(input) : undefined;
    if (!known || known.epoch !== cacheEpoch()) return false;
    ({ cursor, more } = known);
    setItems(known.items);
    setFetching(false);
    return true;
  };
  createEffect(on(of, (input, previous) => { if (previous !== undefined || !resume(input)) void reset(); }));
  return { items, error, fetching, loadMore: () => { if (!fetching()) void load(); }, retry: reset };
}
