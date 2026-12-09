// SPDX-License-Identifier: AGPL-3.0-only
//
// Whether this page's own server answered its last request. The GraphQL
// client tells it every outcome, so whatever follows the server's presence
// (music kept for offline) hears of it as soon as any request fails, without
// a poll of its own while the server is there.

const listeners = new Set<(reached: boolean) => void>();

/** A request to this page's server got an answer (`true`), or no server answered it. */
export function reached(answered: boolean): void {
  for (const listener of listeners) listener(answered);
}

/** Hear every outcome. Returns the disposer. */
export function onReach(listener: (reached: boolean) => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}
