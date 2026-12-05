// SPDX-License-Identifier: AGPL-3.0-only

import { createEffect, createSignal, on } from "solid-js";
import { returning } from "$lib/focus.js";
import { cached, cacheEpoch, request, store, type Document, type Vars } from "$lib/graphql.js";
import type { Connection, Work } from "$lib/types.js";

interface Paged { items: Work[]; cursor: string | null; more: boolean }
const kept = (input: Vars) => ({ ...input, pages: true });

/**
 * A grid's works, a page at a time as focus nears the end. Reset when `variables` change.
 * Back returns to what was there, however far it had paged, so the grid's place in it is.
 */
export function createPagedWorks(document: Document, variables: () => Vars | null) {
  const [items, setItems] = createSignal<Work[]>([]);
  const [error, setError] = createSignal("");
  const [fetching, setFetching] = createSignal(true);
  let cursor: string | null = null;
  let more = true;
  let ticket = 0;

  const load = async () => {
    const input = variables();
    if (!input || !more) return;
    const run = ++ticket;
    const epoch = cacheEpoch();
    setFetching(true);
    try {
      const data: { works: Connection<Work> } = await request(document, { ...input, after: cursor });
      if (run !== ticket) return;
      const all = items().concat(data.works.nodes);
      setItems(all);
      cursor = data.works.pageInfo?.endCursor ?? null;
      more = !!data.works.pageInfo?.hasNextPage;
      store(document, kept(input), { items: all, cursor, more } satisfies Paged, epoch);
      setError("");
    } catch (cause) {
      if (run === ticket) setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      if (run === ticket) setFetching(false);
    }
  };

  const reset = () => { cursor = null; more = true; setItems([]); return load(); };
  const resume = (input: Vars | null): boolean => {
    const known = input && returning() ? cached<Paged>(document, kept(input)) : undefined;
    if (!known) return false;
    ({ cursor, more } = known);
    setItems(known.items);
    setFetching(false);
    return true;
  };
  createEffect(on(() => JSON.stringify(variables()), (_key, previous) => { if (previous !== undefined || !resume(variables())) void reset(); }));
  return { items, error, fetching, loadMore: () => { if (!fetching()) void load(); }, retry: reset };
}
