// SPDX-License-Identifier: AGPL-3.0-only
//
// Writing playlists from Music: an edited order, the queue kept as one, and
// sharing (DESIGN.md Music, Playlists can be shared).

import {
  CopyPlaylistStore,
  SaveMusicQueueAsPlaylistStore,
  SetMusicPlaylistItemsStore,
  SharePlaylistStore,
  UnsharePlaylistStore,
} from "$houdini";
import { request } from "$lib/graphql.js";
import { music } from "$lib/music/player.svelte.js";
import { ApiError } from "$refresh";

/**
 * What a playlist holds, in order: a work's id (a track, an album or an
 * artist). With `version` (the one the list was read at), the server refuses
 * it when someone else changed the playlist since: see `changedSince`.
 */
export async function setPlaylistWorks(id: string, works: string[], version?: number | null): Promise<void> {
  await request(new SetMusicPlaylistItemsStore(), { id, items: works.map((work) => ({ kind: "WORK" as const, id: work })), version: version ?? null });
}

/** The write was refused because someone else's change to the playlist landed first. */
export const changedSince = (cause: unknown): boolean => cause instanceof ApiError && cause.codes.includes("CONFLICT");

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

/** Whose a playlist is, as a shared card and page say it: "Ana’s". */
export const whose = (playlist: { owner?: { name: string } | null }): string => (playlist.owner?.name ? `${playlist.owner.name}’s` : "Shared");

/** Share with someone, by the exact username they sign in with or by id (a contact, or someone who has it), to listen or to edit. */
export async function sharePlaylist(id: string, who: { username: string } | { userId: string }, canEdit: boolean): Promise<void> {
  await request(new SharePlaylistStore(), { id, username: null, userId: null, ...who, canEdit });
}

/** Take a playlist from someone, or (the viewer's own id) give up one shared with the viewer. */
export async function unsharePlaylist(id: string, userId: string): Promise<void> {
  await request(new UnsharePlaylistStore(), { id, userId });
}

/** "Save a copy": a playlist of the viewer's own, resolving its id. */
export async function copyPlaylist(id: string, title?: string): Promise<string> {
  const made = await request(new CopyPlaylistStore(), { id, title: title ?? null });
  return made.copyPlaylist.id;
}
