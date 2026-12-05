// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoMapViewStore, PhotoPlacesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  const [places, map] = await Promise.all([
    routeQuery(event, new PhotoPlacesStore()),
    routeQuery(event, new PhotoMapViewStore()),
  ]);
  return { places, map };
}
