// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoAlbumPageStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { album: await routeQuery(event, new PhotoAlbumPageStore(), { id: event.params.id }), id: event.params.id };
}
