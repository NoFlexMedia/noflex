// SPDX-License-Identifier: AGPL-3.0-only
//
// Changing the viewer's playlists from the TV: making one, adding to it,
// putting its entries in a new order or taking one out, keeping the queue as
// one, and sharing (DESIGN.md Music, Playlists can be shared). The server
// holds a playlist as a whole list of targets, so a change of order or a
// removal sends every entry back (`setPlaylistItems`), against the version
// it was read at.

import {
  ADD_PLAYLIST_ITEMS, COPY_PLAYLIST, CREATE_MUSIC_PLAYLIST, SAVE_MUSIC_QUEUE_AS_PLAYLIST, SET_PLAYLIST_ITEMS, SHARE_PLAYLIST, UNSHARE_PLAYLIST,
} from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import type { Work } from "$lib/types.js";
import { ApiError } from "$refresh";
import { music } from "./engine.svelte.js";

import type { Entry } from "./playlistOrder.js";

export { moveEntry, redoMove, redoRemove, reordered, type Entry } from "./playlistOrder.js";

/**
 * Send a playlist's whole new list of entries, read at `version`, resolving
 * the version it's at now. Someone else's change since is refused: see
 * `changedSince`.
 */
export async function setEntries(id: string, entries: readonly Entry[], version: number | null): Promise<number> {
  const data = await request(SET_PLAYLIST_ITEMS, { id, items: entries.map((entry) => ({ kind: entry.kind, id: entry.id })), version });
  return data.setPlaylistItems.version;
}

/** The write was refused because someone else's change to the playlist landed first. */
export const changedSince = (cause: unknown): boolean => cause instanceof ApiError && cause.codes.indexOf("CONFLICT") >= 0;

/** Whose a playlist is, as a shared card and page say it: "Ana’s". */
export const whose = (playlist: { owner?: { name: string } | null }): string => (playlist.owner?.name ? `${playlist.owner.name}’s` : "Shared");

export interface PlaylistCardData {
  id: string; title: string; overview?: string | null; smart: boolean; coverUrl?: string | null;
  access?: "OWNER" | "EDIT" | "LISTEN" | null; owner?: { id: string; name: string } | null;
}

/**
 * A playlist as a card draws it, a work in shape (`id` prefixed `playlist:`
 * so the hero doesn't look it up): its cover, and whose it is under its name
 * when it's someone else's.
 */
export function playlistCard(playlist: PlaylistCardData): Work {
  const shared = !!playlist.access && playlist.access !== "OWNER" && !!playlist.owner;
  return {
    id: `playlist:${playlist.id}`, kind: "PLAYLIST", title: playlist.title, sortTitle: playlist.title,
    images: playlist.coverUrl ? [{ kind: "PRIMARY", url: playlist.coverUrl }] : [],
    overview: shared ? `${whose(playlist)} playlist, shared with you` : playlist.smart ? "Smart playlist" : playlist.overview ?? "",
    // What a card says under the name.
    musicAlbum: shared ? { artistCredit: whose(playlist) } : null,
    parentId: null, seriesId: null, libraryId: "", originalTitle: null, year: null, communityRating: null,
    indexNumber: null, indexEnd: null, parentIndex: null, runtimeMs: null, indexing: null, userData: null,
  } as unknown as Work;
}

/** Share with someone, by the exact username they sign in with or by id (a contact, or someone who has it), to listen or to edit. */
export async function sharePlaylist(id: string, who: { username: string } | { userId: string }, canEdit: boolean): Promise<void> {
  await request(SHARE_PLAYLIST, { id, username: null, userId: null, ...who, canEdit });
}

/** Take a playlist from someone, or (the viewer's own id) give up one shared with the viewer. */
export async function unsharePlaylist(id: string, userId: string): Promise<void> {
  await request(UNSHARE_PLAYLIST, { id, userId });
}

/** "Save a copy": a playlist of the viewer's own, resolving its id. */
export async function copyPlaylist(id: string): Promise<string> {
  const data = await request(COPY_PLAYLIST, { id, title: null });
  return data.copyPlaylist.id;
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
