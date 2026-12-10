// SPDX-License-Identifier: AGPL-3.0-only
//
// Writing playlists from Music: an edited order, and the queue kept as one.

import { SaveMusicQueueAsPlaylistStore, SetMusicPlaylistItemsStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { music } from "$lib/music/player.svelte.js";

/** What a playlist holds, in order: a work's id (a track, an album or an artist). */
export async function setPlaylistWorks(id: string, works: string[]): Promise<void> {
  await request(new SetMusicPlaylistItemsStore(), { id, items: works.map((work) => ({ kind: "WORK" as const, id: work })) });
}

/**
 * Keep the queue playing now as a new playlist named `title`, resolving its
 * id: the server writes every track it holds, past what's loaded here, in
 * order and each once.
 */
export async function saveQueueAsPlaylist(title: string): Promise<string> {
  const id = music.queue?.id;
  if (!id || !music.queue?.length) throw new Error("The queue is empty.");
  const made = await request(new SaveMusicQueueAsPlaylistStore(), { id, title });
  return made.savePlayQueueAsPlaylist.id;
}
