// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoClusterPageStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { cluster: await routeQuery(event, new PhotoClusterPageStore(), { id: event.params.id }), id: event.params.id };
}
