// SPDX-License-Identifier: AGPL-3.0-only
//
// Changing the viewer's playlists from the TV: making one, adding to it,
// putting its entries in a new order or taking one out, and keeping the queue
// as one. The server holds a playlist as a whole list of targets, so a change
// of order or a removal sends every entry back (`setPlaylistItems`).

import {
  ADD_PLAYLIST_ITEMS, CREATE_MUSIC_PLAYLIST, MUSIC_QUEUE_PAGE, SET_PLAYLIST_ITEMS,
} from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { music } from "./engine.svelte.js";

import type { Entry } from "./playlistOrder.js";

export { moveEntry, reordered, type Entry } from "./playlistOrder.js";

/** Send a playlist's whole new list of entries. */
export async function setEntries(id: string, entries: readonly Entry[]): Promise<void> {
  await request(SET_PLAYLIST_ITEMS, { id, items: entries.map((entry) => ({ kind: entry.kind, id: entry.id })) });
}

/** Put works (tracks, albums, artists) at the end of a playlist. */
export async function addToPlaylist(id: string, works: readonly string[]): Promise<void> {
  await request(ADD_PLAYLIST_ITEMS, { id, items: works.map((work) => ({ kind: "WORK" as const, id: work })) });
}

/** Make an empty playlist, returning its id. */
export async function createPlaylist(title: string): Promise<string> {
  const data = await request(CREATE_MUSIC_PLAYLIST, { title, overview: null });
  return data.createPlaylist.id;
}

/** The queue's tracks, in its order, read whole when it holds more than the player has. */
async function queueTracks(): Promise<string[]> {
  const info = music.queue;
  if (!info) return [];
  let ids = music.items.flatMap((item) => (item.track ? [item.track.id] : []));
  if (info.length > music.items.length) {
    const PAGE = 200;
    const read: string[] = [];
    for (let offset = 0; offset < info.length; offset += PAGE) {
      const data: any = await request(MUSIC_QUEUE_PAGE, { id: info.id, offset, first: PAGE });
      const items = data.playQueue?.items ?? [];
      read.push(...items.flatMap((item: any) => (item.track ? [item.track.id] : [])));
      if (items.length < PAGE) break;
    }
    ids = read;
  }
  // A playlist holds a track once.
  return [...new Set(ids)];
}

/**
 * Keep what's queued as a new playlist named `title`, returning its id. One
 * call, so a server mutation that does it whole can take its place.
 */
export async function saveQueueAsPlaylist(title: string): Promise<string> {
  const tracks = await queueTracks();
  if (!tracks.length) throw new Error("There’s nothing in the queue to keep.");
  const id = await createPlaylist(title);
  await setEntries(id, tracks.map((track) => ({ id: track, kind: "WORK" })));
  return id;
}
