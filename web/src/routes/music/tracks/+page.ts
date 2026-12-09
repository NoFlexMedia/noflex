// SPDX-License-Identifier: AGPL-3.0-only

import { MusicTracksStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

const store = new MusicTracksStore();

export async function load(event) {
  return { tracks: await routeQuery(event, store, { sort: (event.url.searchParams.get("sort") ?? "TITLE_ASC") as never }) };
}
