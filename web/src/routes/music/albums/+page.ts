// SPDX-License-Identifier: AGPL-3.0-only

import { MusicAlbumsStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";
import { albumsFilter } from "$music/browse";

const store = new MusicAlbumsStore();

export async function load(event) {
  const params = event.url.searchParams;
  return { albums: await routeQuery(event, store, { sort: (params.get("sort") ?? "DATE_ADDED_DESC") as never, filter: albumsFilter(params.get("type")) as never }) };
}
