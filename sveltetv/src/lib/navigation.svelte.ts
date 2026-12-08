// SPDX-License-Identifier: AGPL-3.0-only
//
// The TV's navigation destinations in the viewer's order (`navigationOrder.ts`),
// kept on the server so the TV, the web and the app agree. The sidebar and
// Settings → Navigation read `destinations()`.

import { CATEGORIES } from "$lib/categories.js";
import { SET_NAVIGATION_PREFERENCES } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import type { IconName } from "$lib/icons.generated.js";
import { arrange, HOME, moved } from "$lib/navigationOrder.js";
import { discovery } from "$lib/requests.svelte.js";
import { app } from "$lib/session.svelte.js";
import { toast } from "$lib/ui.svelte.js";

export interface Destination { id: string; href: string; label: string; icon: IconName; hidden: boolean }

const FIXED: Record<string, Omit<Destination, "id" | "hidden">> = {
  home: { href: "/", label: "Home", icon: "house" },
  search: { href: "/search", label: "Search", icon: "magnifying-glass" },
  discover: { href: "/discover", label: "Discover", icon: "compass" },
  collections: { href: "/collections", label: "Collections", icon: "cards-three" },
  "live-tv": { href: "/live-tv", label: "Live TV", icon: "television" },
};

function describe(id: string): Omit<Destination, "id" | "hidden"> | null {
  if (FIXED[id]) return FIXED[id];
  // Only the categories the TV draws: Books, ebooks alone, has no category here.
  const category = CATEGORIES.find((item) => `category:${item.value}` === id);
  return category ? { href: `/browse/${category.slug}`, label: category.label, icon: category.icon } : null;
}

/** Whether the viewer has anywhere to go at `id`; one they haven't is skipped, never shown empty. */
function available(id: string): boolean {
  if (id.startsWith("category:")) return app.categories.some((row) => `category:${row.category}` === id);
  if (id === "discover") return discovery.enabled;
  return true;
}

/** The viewer's destinations this TV draws, in their order, each saying whether they hid it. */
export function destinations(): Destination[] {
  return arrange(app.navigation.order).flatMap((id) => {
    const destination = available(id) ? describe(id) : null;
    return destination ? [{ id, ...destination, hidden: id !== HOME && app.navigation.hidden.includes(id) }] : [];
  });
}

let pending: ReturnType<typeof setTimeout> | undefined;
let saving: Promise<unknown> = Promise.resolve();

/** Show the arrangement at once and save it a moment later, so a run of moves is one write. */
function save(order: readonly string[], hidden: readonly string[]): void {
  app.navigation = { order: [...order], hidden: hidden.filter((id) => id !== HOME) };
  clearTimeout(pending);
  pending = setTimeout(() => {
    pending = undefined;
    const input = { order: [...app.navigation.order], hidden: [...app.navigation.hidden] };
    const viewer = app.viewer?.id;
    saving = saving.then(async () => {
      try {
        const saved = (await request(SET_NAVIGATION_PREFERENCES, { input })).setNavigationPreferences;
        if (!pending && app.viewer?.id === viewer) app.navigation = { order: [...saved.order], hidden: [...saved.hidden] };
      } catch (cause) {
        toast(cause instanceof Error ? cause.message : String(cause), "error");
      }
    });
  }, 400);
}

/** Move `id` one place up (`-1`) or down (`1`) among the destinations this TV draws. */
export function moveDestination(id: string, by: -1 | 1): boolean {
  const order = moved(app.navigation.order, destinations().map((item) => item.id), id, by);
  if (order) save(order, app.navigation.hidden);
  return !!order;
}

export function setDestinationHidden(id: string, hidden: boolean): void {
  if (id === HOME) return;
  const rest = app.navigation.hidden.filter((other) => other !== id);
  save(arrange(app.navigation.order), hidden ? [...rest, id] : rest);
}

export function resetNavigation(): void {
  save([], []);
}
