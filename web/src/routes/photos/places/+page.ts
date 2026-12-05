// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoPlacesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { places: await routeQuery(event, new PhotoPlacesStore()) };
}
