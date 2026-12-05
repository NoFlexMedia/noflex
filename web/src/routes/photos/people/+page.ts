// SPDX-License-Identifier: AGPL-3.0-only

import { PhotoPeopleStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { people: await routeQuery(event, new PhotoPeopleStore()) };
}
