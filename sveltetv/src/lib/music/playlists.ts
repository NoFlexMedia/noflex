// SPDX-License-Identifier: AGPL-3.0-only
//
// Changing the viewer's playlists from the TV: making one, adding to it,
// putting its entries in a new order or taking one out, and keeping the queue
// as one. The server holds a playlist as a whole list of targets, so a change
// of order or a removal sends every entry back (`setPlaylistItems`).

import {
  ADD_PLAYLIST_ITEMS, CREATE_MUSIC_PLAYLIST, SAVE_MUSIC_QUEUE_AS_PLAYLIST, SET_PLAYLIST_ITEMS,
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

/**
 * Keep what's queued as a new playlist named `title`, returning its id: the
 * server writes every track the queue holds, past what's loaded here, in
 * order and each once.
 */
export async function saveQueueAsPlaylist(title: string): Promise<string> {
  const info = music.queue;
  if (!info?.id || !info.length) throw new Error("There’s nothing in the queue to keep.");
  const data = await request(SAVE_MUSIC_QUEUE_AS_PLAYLIST, { id: info.id, title });
  return data.savePlayQueueAsPlaylist.id;
}
