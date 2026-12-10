// SPDX-License-Identifier: AGPL-3.0-only

import { error } from "@sveltejs/kit";
import { MusicAlbumsStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";
import { browseFacet, browseFilter, type BrowseKey } from "$music/browse";

const store = new MusicAlbumsStore();

export async function load(event) {
  const key = event.params.facet;
  if (!browseFacet(key)) error(404, "Music can’t be browsed by that.");
  const sort = (event.url.searchParams.get("sort") ?? "TITLE_ASC") as never;
  return { albums: await routeQuery(event, store, { sort, filter: browseFilter(key as BrowseKey, event.params.value) as never }) };
}
