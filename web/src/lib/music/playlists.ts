// SPDX-License-Identifier: AGPL-3.0-only
//
// Writing playlists from Music: an edited order, and the queue kept as one.

import { CreateMusicPlaylistStore, MusicQueuePageStore, SetMusicPlaylistItemsStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { music } from "$lib/music/player.svelte.js";

/** What a playlist holds, in order: a work's id (a track, an album or an artist). */
export async function setPlaylistWorks(id: string, works: string[]): Promise<void> {
  await request(new SetMusicPlaylistItemsStore(), { id, items: works.map((work) => ({ kind: "WORK" as const, id: work })) });
}

/** Every track in the queue playing now, in its order, read past what's loaded when it's longer. */
async function queueTracks(): Promise<string[]> {
  const id = music.queue?.id;
  const length = music.queue?.length ?? 0;
  const loaded = music.items.flatMap((item) => (item.track?.id ? [item.track.id] : []));
  if (!id || length <= music.items.length) return loaded;
  const all: string[] = [];
  for (let offset = 0; offset < length; offset += 200) {
    const page: any = await request(new MusicQueuePageStore(), { id, offset, first: 200 });
    const items = page.playQueue?.items ?? [];
    all.push(...items.flatMap((item: any) => (item.track?.id ? [item.track.id] : [])));
    if (items.length < 200) break;
  }
  return all;
}

/**
 * Keep the queue as a new playlist named `title`, resolving its id. The one
 * place the queue is saved, so a single server mutation for it can stand in here.
 */
export async function saveQueueAsPlaylist(title: string): Promise<string> {
  // A playlist holds a track once; a queue may play one twice.
  const tracks = [...new Set(await queueTracks())];
  if (!tracks.length) throw new Error("The queue is empty.");
  const made: any = await request(new CreateMusicPlaylistStore(), { title, overview: null });
  const id = made.createPlaylist.id as string;
  await setPlaylistWorks(id, tracks);
  return id;
}
