// SPDX-License-Identifier: AGPL-3.0-only
//
// How each query reads the cache, as the web's Houdini policies do: one table, so a
// change to it is deliberate (`graphql.test.ts` pins it). `createQuery` and `request`
// both follow it; mutations and subscriptions always go to the server.
//
// - `cache-and-network`: paint what the cache has, then refresh it. A `request`
//   answers from the cache when it can and refreshes it behind the caller.
// - `network-only`: live, session-bound or status-like; the cache can't know it.
// - `cache-first`: stable, and the cache's copy is kept current by mutations.
//
// `lookup` reads cache-first whatever the table says: what playing a title or a
// card's menu needs of its details, versions and children (`LOOKUPS`).

import type { RequestPolicy } from "@urql/core";

export const POLICIES = {
  // Status, asked before sign-in too: whether the server is there and set up.
  ServerInfo: "network-only",
  // The viewer's session, preferences and server, once per launch or switch.
  Bootstrap: "network-only",
  // Asked to refresh what Bootstrap loaded, after libraries change in a browser.
  Libraries: "network-only",
  // Whose sessions this TV still holds, as the server sees them now.
  RememberedProfiles: "network-only",
  // Settings another device can change.
  MyDevices: "network-only",
  // Polls titles still indexing: only the server's answer moves them on.
  WorksById: "network-only",
  // Smart transcoding's progress.
  MySmartMarks: "network-only",
  PreparedVersions: "network-only",
  SmartMarksForWork: "network-only",
  // What's on now.
  LiveGuide: "network-only",
  // The admin's status dot, between pushes.
  ServerActivity: "network-only",

  Home: "cache-and-network",
  CategoryShelves: "cache-and-network",
  CategoryWorks: "cache-and-network",
  LibraryWorks: "cache-and-network",
  Collections: "cache-and-network",
  Search: "cache-and-network",
  WorkDetail: "cache-and-network",
  // Versions best for this TV first: the capabilities are in the variables, so each
  // set of them is its own entry, and a rescan can still change the files.
  MediaFiles: "cache-and-network",
  ChildPage: "cache-and-network",
  LiveChannels: "cache-and-network",

  // A season's or episode's parent, for its art and name.
  WorkCrumb: "cache-first",
} as const satisfies Record<string, RequestPolicy>;

export type QueryName = keyof typeof POLICIES;

/** What `lookup` reads cache-first, for playing a title and a card's menu. */
export const LOOKUPS: readonly QueryName[] = ["WorkDetail", "MediaFiles", "ChildPage"];
