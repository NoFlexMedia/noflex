// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoPlaceAssetsStore, PhotoPlacesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  const id = event.params.id;
  const [assets, places] = await Promise.all([
    routeQuery(event, new PhotoPlaceAssetsStore(), { id }),
    routeQuery(event, new PhotoPlacesStore()),
  ]);
  return { id, assets, places };
}
