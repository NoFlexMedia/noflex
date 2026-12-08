// SPDX-License-Identifier: AGPL-3.0-only
//
// How a viewer's `navigationPreferences` order is read and changed. The web's
// `navigation.svelte.ts` and the app's `navigation.dart` keep the same ids,
// default order and filling in, so an order saved on one reads the same on
// every client, the destinations a TV doesn't have included.

export const HOME = "home";

/** Every destination any client has, in the order a viewer who hasn't arranged them sees. */
export const DEFAULT_ORDER: readonly string[] = [
  HOME,
  "search",
  ...["MOVIES", "SHOWS", "ANIME", "MUSIC", "BOOKS", "AUDIOBOOKS", "PHOTOS"].map((category) => `category:${category}`),
  "discover",
  "photos",
  "collections",
  "live-tv",
  "watch-together",
];

/**
 * Every destination in `saved`'s order: unknown ids and repeats dropped, and
 * one it leaves out (Discover turned on later, a new category) put in after
 * the nearest destination it follows by default, or first. Home leads.
 */
export function arrange(saved: readonly string[]): string[] {
  const out = saved.filter((id, index) => DEFAULT_ORDER.includes(id) && saved.indexOf(id) === index);
  DEFAULT_ORDER.forEach((id, index) => {
    if (out.includes(id)) return;
    let at = 0;
    for (let back = index - 1; back >= 0; back--) {
      const placed = out.indexOf(DEFAULT_ORDER[back]!);
      if (placed >= 0) { at = placed + 1; break; }
    }
    out.splice(at, 0, id);
  });
  out.splice(out.indexOf(HOME), 1);
  out.unshift(HOME);
  return out;
}

/**
 * `saved` with `id` moved one place up (`-1`) or down (`1`) past its neighbour
 * among `shown`, the destinations this client draws; null when it can't go
 * further, or it's Home. Destinations this client doesn't draw keep their place.
 */
export function moved(saved: readonly string[], shown: readonly string[], id: string, by: -1 | 1): string[] | null {
  const at = shown.indexOf(id);
  const to = at + by;
  if (id === HOME || at < 0 || to < 1 || to >= shown.length) return null;
  const order = arrange(saved).filter((other) => other !== id);
  const beside = order.indexOf(shown[to]!);
  order.splice(by < 0 ? beside : beside + 1, 0, id);
  return order;
}

/** Whether `saved` and `hidden` differ from what a viewer who arranged nothing sees. */
export function arranged(saved: readonly string[], hidden: readonly string[]): boolean {
  return hidden.some((id) => id !== HOME) || arrange(saved).join() !== DEFAULT_ORDER.join();
}
