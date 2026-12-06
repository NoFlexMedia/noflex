// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' places, grouped as Google Photos groups them (the timeline;
// collections; utilities; sharing), and where each page goes back to. The
// sidebar, the phone's Collections hub, the palette and `PhotosHeader` all
// read them from here.

import Archive from "phosphor-svelte/lib/Archive";
import Copy from "phosphor-svelte/lib/Copy";
import Heart from "phosphor-svelte/lib/Heart";
import Images from "phosphor-svelte/lib/Images";
import ImagesSquare from "phosphor-svelte/lib/ImagesSquare";
import LockSimple from "phosphor-svelte/lib/LockSimple";
import MapPin from "phosphor-svelte/lib/MapPin";
import ShareNetwork from "phosphor-svelte/lib/ShareNetwork";
import SquaresFour from "phosphor-svelte/lib/SquaresFour";
import Trash from "phosphor-svelte/lib/Trash";
import UserCircle from "phosphor-svelte/lib/UserCircle";
import type { AfterNavigate } from "@sveltejs/kit";
import { goto } from "$app/navigation";

export interface PhotosPlace {
  href: string;
  label: string;
  icon: any;
  group: "timeline" | "collections" | "sharing" | "utilities";
  /** Only for a viewer with a library of their own: there's nothing of anyone else's there. */
  own: boolean;
}

export const TIMELINE: PhotosPlace = { href: "/photos", label: "Photos", icon: Images, group: "timeline", own: false };
export const COLLECTIONS = { href: "/photos/collections", label: "Collections", icon: SquaresFour };
export const SETTINGS_HREF = "/account?tab=photos";

/** In the order the sidebar lists them. */
export const PLACES: readonly PhotosPlace[] = [
  { href: "/photos/people", label: "People & pets", icon: UserCircle, group: "collections", own: true },
  { href: "/photos/places", label: "Places", icon: MapPin, group: "collections", own: true },
  { href: "/photos/albums", label: "Albums", icon: ImagesSquare, group: "collections", own: false },
  { href: "/photos/sharing", label: "Sharing", icon: ShareNetwork, group: "sharing", own: false },
  { href: "/photos/favorites", label: "Favorites", icon: Heart, group: "collections", own: true },
  { href: "/photos/archive", label: "Archive", icon: Archive, group: "utilities", own: true },
  { href: "/photos/locked", label: "Locked Folder", icon: LockSimple, group: "utilities", own: true },
  { href: "/photos/trash", label: "Trash", icon: Trash, group: "utilities", own: true },
  { href: "/photos/duplicates", label: "Duplicates", icon: Copy, group: "utilities", own: true },
];

/** The places a viewer has: someone with only what others share sees albums and sharing. */
export const placesFor = (hasLibrary: boolean) => PLACES.filter((place) => hasLibrary || !place.own);

export const inPhotos = (path: string) => path === "/photos" || path.startsWith("/photos/");

/** Whether `path` is `href`'s page or one under it. A partner's photos are under Sharing. */
export function isHere(href: string, path: string): boolean {
  if (href === "/photos") return path === "/photos";
  if (href === "/photos/sharing") return path.startsWith(href) || path.startsWith("/photos/partners/");
  return path === href || path.startsWith(`${href}/`);
}

/** Where a page goes back to when there's nothing in Photos to go back through. */
export function parentOf(path: string): { href: string; label: string } {
  const [, , section, id] = path.split("/");
  const place = (href: string) => {
    const found = PLACES.find((each) => each.href === href);
    return { href, label: found?.label ?? "Photos" };
  };
  if (id && ["people", "places", "albums"].includes(section!)) return place(`/photos/${section}`);
  if (section === "partners") return place("/photos/sharing");
  if (!section || section === "collections" || section === "search") return { href: TIMELINE.href, label: TIMELINE.label };
  return { href: COLLECTIONS.href, label: COLLECTIONS.label };
}

// The page before this one, while it's known to be in Photos: then Back is
// the browser's own, which keeps that page's scroll and state. A page reached
// by going back has an unknown page before it, so it goes to its parent.
let previous: string | null = null;

/** Follows navigations; the Photos layout calls it from `afterNavigate`. */
export function track(navigation: AfterNavigate): void {
  const from = navigation.from?.url ?? null;
  const forward = navigation.type === "link" || navigation.type === "goto" || navigation.type === "form" || (navigation.type === "popstate" && navigation.delta === 1);
  previous = forward && from && inPhotos(from.pathname) && from.href !== navigation.to?.url.href ? from.pathname : null;
}

/** Back from `path`: through history when the page before is in Photos, else up to its parent. */
export function back(path: string): void {
  if (previous) history.back();
  else void goto(parentOf(path).href);
}
