// SPDX-License-Identifier: AGPL-3.0-only

import { MusicPlaylistStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

export async function load(event) {
  return { playlist: await routeQuery(event, new MusicPlaylistStore(), { id: event.params.id }) };
}
