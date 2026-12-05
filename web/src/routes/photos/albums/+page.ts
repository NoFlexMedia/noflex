// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoAlbumsStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { albums: await routeQuery(event, new PhotoAlbumsStore()) };
}
