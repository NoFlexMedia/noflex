// SPDX-License-Identifier: AGPL-3.0-only
//
// Writing playlists from Music: an edited order, the queue kept as one,
// sharing (DESIGN.md Music, Playlists can be shared), and playlist files
// (M3U/M3U8) in and out.

import {
  CopyPlaylistStore,
  ImportPlaylistFileStore,
  PlaylistM3uStore,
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

/** What importing a playlist file made: the new playlist's id (null when nothing matched), and the entries that matched nothing. */
export type PlaylistImport = { id: string | null; title: string | null; matched: number; unmatched: number; unmatchedEntries: string[] };

async function base64(file: Blob): Promise<string> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  let binary = "";
  for (let at = 0; at < bytes.length; at += 0x8000) binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000));
  return btoa(binary);
}

/** The name a playlist file gives a playlist: its file name, less the extension. */
export const titleFromFileName = (name: string): string => name.replace(/\.m3u8?$/i, "").trim();

/**
 * Make a playlist of an `.m3u`/`.m3u8` file another player wrote: the server
 * reads it (UTF-8 or Latin-1) and matches each entry to a track by its path,
 * then by its `#EXTINF` artist, title and length.
 */
export async function importPlaylistFile(file: File): Promise<PlaylistImport> {
  if (file.size > 4 * 1024 * 1024) throw new Error("That playlist file is too large.");
  const made = await request(new ImportPlaylistFileStore(), { file: await base64(file), title: titleFromFileName(file.name) || null });
  const result = made.importPlaylist;
  return { id: result.playlist?.id ?? null, title: result.playlist?.title ?? null, matched: result.matched, unmatched: result.unmatched, unmatchedEntries: result.unmatchedEntries };
}

/** A file name safe on every system for a playlist titled `title`. */
export const playlistFileName = (title: string): string => `${title.replace(/[\\/:*?"<>|\u0000-\u001f]+/g, " ").replace(/\s+/g, " ").trim() || "Playlist"}.m3u8`;

/**
 * Save a playlist as an M3U8 file: each track's `#EXTINF` and its path
 * relative to its library's root, so it plays in another player saved at
 * that root and imports back here from anywhere.
 */
export async function exportPlaylistFile(id: string, title: string): Promise<void> {
  const read = await request(new PlaylistM3uStore(), { id });
  const href = URL.createObjectURL(new Blob([read.playlistM3u], { type: "audio/x-mpegurl" }));
  const link = document.createElement("a");
  link.href = href;
  link.download = playlistFileName(title);
  link.click();
  setTimeout(() => URL.revokeObjectURL(href), 60_000);
}
