// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoSharingStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { sharing: await routeQuery(event, new PhotoSharingStore()) };
}
