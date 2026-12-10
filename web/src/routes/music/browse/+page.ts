// SPDX-License-Identifier: AGPL-3.0-only

import { MusicBrowseChoicesStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

const store = new MusicBrowseChoicesStore();

export async function load(event) {
  return { choices: await routeQuery(event, store) };
}
