// SPDX-License-Identifier: AGPL-3.0-only
//
// What the shared menu does for a track, album or artist (DESIGN.md Music:
// Play next, Add to queue, Start radio, Go to album, Go to artist), so cards,
// rows and Now playing act the same.

import { goto } from "$app/navigation";
import { CachePolicy, SetTrackHiddenStore, WorkCrumbStore } from "$houdini";
import { request, writeUserData } from "$lib/graphql.js";
import { attempt, toast } from "$lib/ui.svelte.js";
import { enqueue, markHidden, playMusic, startRadio, type MusicSource, type RadioKind } from "$lib/music/player.svelte.js";

/** What a queue made from `work` holds: an album's or artist's tracks, or the track. */
export function sourceOf(work: { id: string; kind: string }): MusicSource {
  if (work.kind === "ALBUM") return { album: work.id };
  if (work.kind === "ARTIST") return { artist: work.id };
  return { works: [work.id] };
}

export const playNext = (work: { id: string; kind: string }): Promise<void> => enqueue(sourceOf(work), "NEXT");
export const addToQueue = (work: { id: string; kind: string }): Promise<void> => enqueue(sourceOf(work), "LAST");
export const shuffle = (work: { id: string; kind: string }): Promise<boolean> => playMusic(sourceOf(work), { shuffle: true, key: work.id });

/** A station seeded from `work`: its artist's, its album's or its own sound. */
export function radioFrom(work: { id: string; kind: string }): Promise<boolean> {
  const kind: RadioKind = work.kind === "ARTIST" ? "ARTIST" : work.kind === "ALBUM" ? "ALBUM" : "TRACK";
  return startRadio({ kind, seed: work.id }, { key: work.id });
}

/**
 * "Don't play this", or "Play this again": nothing picked for the listener
 * chooses a hidden track, and a play-through passes over it. The queue playing
 * here marks it at once. Resolves whether it took.
 */
export async function setHidden(work: { id: string }, hidden: boolean): Promise<boolean> {
  const data = await attempt(() => request(new SetTrackHiddenStore(), { id: work.id, hidden }), hidden ? "Hidden from autoplay. It still plays when you pick it." : "It plays again");
  if (!data) return false;
  writeUserData(work.id, data.setTrackHidden);
  markHidden(work.id, hidden);
  return true;
}

/** The album a track is on. */
export function goToAlbum(work: { id: string; kind: string; parentId?: string | null }): void {
  const album = work.kind === "TRACK" ? work.parentId : work.kind === "ALBUM" ? work.id : null;
  if (album) void goto(`/works/${album}`);
}

/**
 * The artist a track or album is by: a track's first main performer, else
 * the artist its album sits under, read when it isn't on the card.
 */
export async function goToArtist(work: any): Promise<void> {
  const credited = work.musicTrack?.artists?.find((credit: any) => credit.role === "MAIN")?.artist?.id;
  if (credited) { await goto(`/works/${credited}`); return; }
  try {
    let album = work.kind === "ALBUM" ? work : null;
    if (work.kind === "TRACK" && work.parentId) album = (await request(new WorkCrumbStore(), { id: work.parentId }, { policy: CachePolicy.CacheOrNetwork })).work;
    if (album?.parentId) await goto(`/works/${album.parentId}`);
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
  }
}
