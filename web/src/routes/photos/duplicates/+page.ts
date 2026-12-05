// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoDuplicatesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { duplicates: await routeQuery(event, new PhotoDuplicatesStore()) };
}
