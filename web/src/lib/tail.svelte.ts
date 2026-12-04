// SPDX-License-Identifier: AGPL-3.0-only
//
// The newest end of a server ring (logs, plugin events) as it grows. A
// list's query reads a page, and its subscription pushes whatever arrives
// after the newest entry the view has, so following costs nothing while the
// ring is quiet. While the socket is down, or the server refuses, the view's
// own fallback (a refetch of its first page) runs on a timer instead.

import { untrack } from "svelte";
import { onLiveState, onReconnect } from "$lib/live.js";
import { poll } from "$lib/ui.svelte.js";

/** How long the socket may be down before polling takes over; a reconnect usually takes less. */
const GRACE_MS = 3000;
/** Pushed entries kept ahead of the page; a view that's been open all day drops the oldest. */
const KEEP = 1000;

interface Entry { id: string }

interface Pushed {
  subscribe(run: (result: { data: Record<string, unknown> | null; errors?: unknown[] | null }) => void): () => void;
  listen(variables?: Record<string, unknown>): unknown;
  unlisten(): unknown;
}

export class Tail<T extends Entry> {
  /** Pushed since the view started following, newest first. */
  fresh = $state.raw<T[]>([]);
  #store: Pushed;
  #field: string;

  /** `store` is the subscription; `field` its root field, a newest-first batch. */
  constructor(store: Pushed, field: string) {
    this.#store = store;
    this.#field = field;
  }

  /**
   * Follow the ring until the returned disposer runs; call from an `$effect`.
   * `variables` are the subscription's filters, `newest` the id of the newest
   * entry the view read, and `fallBack` refetches the view's first page:
   * every `pollMs` while pushes can't arrive, and once after a reconnect,
   * since the server may have restarted with a new ring.
   */
  follow(variables: Record<string, unknown>, newest: () => string | null, fallBack: () => void, pollMs: number): () => void {
    // Untracked, as `LiveQuery.start` is: the store calls back synchronously,
    // and a caller's effect reading `fresh` there would restart on every push.
    return untrack(() => this.#follow(variables, newest, fallBack, pollMs));
  }

  #follow(variables: Record<string, unknown>, newest: () => string | null, fallBack: () => void, pollMs: number): () => void {
    let polling: (() => void) | null = null;
    let grace: ReturnType<typeof setTimeout> | undefined;
    let listening = false;
    // A subscription the server refused won't come back by itself.
    let refused = false;
    const startPolling = () => {
      polling ??= poll(fallBack, pollMs);
      if (!document.hidden) fallBack();
    };
    const off = this.#store.subscribe((result) => {
      if (result.errors?.length) { refused = true; startPolling(); return; }
      const batch = result.data?.[this.#field] as T[] | undefined;
      if (batch?.length) this.#add(batch);
    });
    const listen = () => {
      const visible = !document.hidden;
      if (visible === listening) return;
      listening = visible;
      // Shown again, it catches up from the newest entry it has.
      if (visible) void this.#store.listen({ ...variables, after: this.fresh[0]?.id ?? newest() });
      else void this.#store.unlisten();
    };
    listen();
    document.addEventListener("visibilitychange", listen);
    const offState = onLiveState((connected) => {
      clearTimeout(grace);
      if (connected && !refused) {
        polling?.();
        polling = null;
        return;
      }
      if (!connected) grace = setTimeout(startPolling, GRACE_MS);
    });
    const offReconnect = onReconnect(() => { this.clear(); fallBack(); });
    return () => {
      clearTimeout(grace);
      offState();
      offReconnect();
      document.removeEventListener("visibilitychange", listen);
      off();
      if (listening) void this.#store.unlisten();
      polling?.();
    };
  }

  /** The pushed entries ahead of `page`, without repeats. */
  merged(page: T[]): T[] {
    if (!this.fresh.length) return page;
    const read = new Set(page.map((entry) => entry.id));
    return [...this.fresh.filter((entry) => !read.has(entry.id)), ...page];
  }

  /** Forget what was pushed, as when the view's filters change. */
  clear(): void { this.fresh = []; }

  #add(batch: T[]) {
    const known = new Set(this.fresh.map((entry) => entry.id));
    const added = batch.filter((entry) => !known.has(entry.id));
    if (added.length) this.fresh = [...added, ...this.fresh].slice(0, KEEP);
  }
}
