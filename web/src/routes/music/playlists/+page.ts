// SPDX-License-Identifier: AGPL-3.0-only

import { MusicPlaylistsStore, MusicSharedPlaylistsStore } from "$houdini";
import { routeQuery } from "$lib/graphql.js";

const store = new MusicPlaylistsStore();
const sharedStore = new MusicSharedPlaylistsStore();

export async function load(event) {
  const [playlists, shared] = await Promise.all([routeQuery(event, store), routeQuery(event, sharedStore)]);
  return { playlists, shared };
}
