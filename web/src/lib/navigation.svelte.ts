// SPDX-License-Identifier: AGPL-3.0-only
//
// The navigation's destinations and the viewer's arrangement of them, kept on
// the server (`navigationPreferences`) so the web and the app agree. The
// sidebar, the phone bar, Browse (`browseMore`) and the editor all read
// `destinations()`.
// The app's `features/shell/navigation.dart` is a port: keep ids, default
// order and how an order is filled in the same.

import Broadcast from "phosphor-svelte/lib/Broadcast";
import CardsThree from "phosphor-svelte/lib/CardsThree";
import Compass from "phosphor-svelte/lib/Compass";
import House from "phosphor-svelte/lib/House";
import Images from "phosphor-svelte/lib/Images";
import MagnifyingGlass from "phosphor-svelte/lib/MagnifyingGlass";
import Television from "phosphor-svelte/lib/Television";
import { SetNavigationPreferencesStore } from "$houdini";
import { CATEGORIES } from "$lib/categories.js";
import { discovery } from "$lib/requests.svelte.js";
import { app } from "$lib/session.svelte.js";
import { toast } from "$lib/ui.svelte.js";

export interface Destination {
  /** Stable across clients and releases: what `navigationPreferences` stores. */
  id: string;
  href: string;
  label: string;
  icon: any;
}

const HOME = "home";
const categoryId = (value: string) => `category:${value}`;

const FIXED: Record<string, Omit<Destination, "id">> = {
  home: { href: "/", label: "Home", icon: House },
  search: { href: "/search", label: "Search", icon: MagnifyingGlass },
  discover: { href: "/discover", label: "Discover", icon: Compass },
  photos: { href: "/photos", label: "Photos", icon: Images },
  collections: { href: "/collections", label: "Collections", icon: CardsThree },
  "live-tv": { href: "/live-tv", label: "Live TV", icon: Television },
  "watch-together": { href: "/watch-rooms", label: "Watch together", icon: Broadcast },
};

/** Every destination, in the order a viewer who hasn't arranged them sees. */
export const DEFAULT_ORDER: readonly string[] = [
  HOME,
  "search",
  ...CATEGORIES.map((category) => categoryId(category.value)),
  "discover",
  "photos",
  "collections",
  "live-tv",
  "watch-together",
];

/** How many of the viewer's destinations the phone bar holds after Home; Browse holds the rest. */
export const PHONE_SLOTS = 2;

function describe(id: string): Destination | null {
  if (FIXED[id]) return { id, ...FIXED[id] };
  const category = CATEGORIES.find((item) => categoryId(item.value) === id);
  return category ? { id, href: `/browse/${category.slug}`, label: category.label, icon: category.icon } : null;
}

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

/** Whether the viewer has anywhere to go at `id`; one that hasn't is skipped, never shown empty. */
function available(id: string): boolean {
  if (id.startsWith("category:")) return app.categories.some((row) => categoryId(row.category) === id);
  if (id === "discover") return discovery.enabled;
  if (id === "photos") return !!(app.photos.libraryId || app.photos.canCreate || app.photos.shared);
  return true;
}

/** The viewer's available destinations in their order, each saying whether they hid it. */
export function destinations(): (Destination & { hidden: boolean })[] {
  return arrange(app.navigation.order).flatMap((id) => {
    const destination = describe(id);
    return destination && available(id) ? [{ ...destination, hidden: id !== HOME && app.navigation.hidden.includes(id) }] : [];
  });
}

/** What the navigation shows: [`destinations`] the viewer hasn't hidden. */
export function shown(): Destination[] {
  return destinations().filter((destination) => !destination.hidden);
}

/**
 * Browse's More: every available destination the phone bar has no room for,
 * hidden ones included, as hiding takes one out of the sidebar and the bar,
 * never out of reach. Each says whether the sidebar shows it, so a wide
 * screen lists only what it doesn't.
 */
export function browseMore(): (Destination & { hidden: boolean })[] {
  const bar = new Set(shown().slice(0, 1 + PHONE_SLOTS).map((destination) => destination.id));
  return destinations().filter((destination) => !bar.has(destination.id));
}

let pending: ReturnType<typeof setTimeout> | undefined;
let saving: Promise<unknown> = Promise.resolve();

/**
 * Show `order` and `hidden` at once, and keep them on the server a moment
 * later, so a run of moves is one write. A failed write says so and puts back
 * what the server holds.
 */
export function arrangeNavigation(order: readonly string[], hidden: readonly string[]): void {
  app.navigation = { order: [...order], hidden: hidden.filter((id) => id !== HOME) };
  clearTimeout(pending);
  pending = setTimeout(() => {
    const input = { order: [...app.navigation.order], hidden: [...app.navigation.hidden] };
    saving = saving.then(async () => {
      try {
        const result = await new SetNavigationPreferencesStore().mutate({ input });
        const saved = result.data?.setNavigationPreferences;
        if (saved && !pending) app.navigation = { order: [...saved.order], hidden: [...saved.hidden] };
      } catch (cause) {
        toast(cause instanceof Error ? cause.message : String(cause), "error");
      }
    });
    pending = undefined;
  }, 400);
}

/** Move the available destination `id` one place up (`-1`) or down (`1`) past its available neighbour. */
export function moveDestination(id: string, by: -1 | 1): void {
  const shownIds = destinations().map((destination) => destination.id);
  const at = shownIds.indexOf(id);
  const to = at + by;
  if (id === HOME || at < 0 || to < 1 || to >= shownIds.length) return;
  placeDestination(id, shownIds[to]!, by);
}

/** Put `id` just before (`-1`) or after (`1`) the destination `beside`. */
export function placeDestination(id: string, beside: string, side: -1 | 1): void {
  if (id === HOME || id === beside) return;
  const order = arrange(app.navigation.order).filter((other) => other !== id);
  const at = order.indexOf(beside);
  if (at < 0) return;
  order.splice(Math.max(1, side < 0 ? at : at + 1), 0, id);
  arrangeNavigation(order, app.navigation.hidden);
}

export function setDestinationHidden(id: string, hidden: boolean): void {
  if (id === HOME) return;
  const rest = app.navigation.hidden.filter((other) => other !== id);
  arrangeNavigation(arrange(app.navigation.order), hidden ? [...rest, id] : rest);
}

export function resetNavigation(): void {
  arrangeNavigation([], []);
}

/** Whether the viewer has arranged anything, so Reset has something to do. */
export function navigationArranged(): boolean {
  return app.navigation.hidden.length > 0 || arrange(app.navigation.order).join() !== DEFAULT_ORDER.join();
}
