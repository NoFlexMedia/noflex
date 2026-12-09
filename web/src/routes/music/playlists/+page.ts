// SPDX-License-Identifier: AGPL-3.0-only

import { MusicPlaylistsStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

const store = new MusicPlaylistsStore();

export async function load(event) {
  return { playlists: await routeQuery(event, store) };
}
