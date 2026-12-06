// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoPlacesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

// The place's photos are read by the page, a page at a time.
export async function load(event) {
  return { id: event.params.id, places: await routeQuery(event, new PhotoPlacesStore()) };
}
