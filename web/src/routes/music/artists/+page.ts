// SPDX-License-Identifier: AGPL-3.0-only

import { MusicArtistsStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

const store = new MusicArtistsStore();

export async function load(event) {
  return { artists: await routeQuery(event, store, { sort: (event.url.searchParams.get("sort") ?? "TITLE_ASC") as never }) };
}
