// SPDX-License-Identifier: AGPL-3.0-only

import { flushSync } from "svelte";

export function mountQuery<T>(make: () => T): { query: T; dispose: () => void } {
  let query!: T;
  const dispose = $effect.root(() => { query = make(); });
  flushSync();
  return { query, dispose };
}

export function queryId(initial: string | null) {
  let id = $state(initial);
  return { get: () => id, set: (next: string | null) => { id = next; } };
}
