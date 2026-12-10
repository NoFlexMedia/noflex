// SPDX-License-Identifier: AGPL-3.0-only
//
// What the shared music menu does for a track, album or artist (DESIGN.md
// Music: Play next, Add to queue, Start radio, Go to album, Go to artist,
// Rate), so cards, rows and Now playing act the same.

import { CachePolicy } from "houdini/runtime";
import { showActions } from "$lib/actionSheet.svelte.js";
import { MUSIC_PLAYLISTS, MUSIC_SHARED_PLAYLISTS, MUSIC_SIMILAR_TRACKS, SET_RATING, SET_TRACK_HIDDEN, WORK_CRUMB } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { askText } from "$lib/textPrompt.svelte.js";
import { toast } from "$lib/ui.svelte.js";
import { setUserData } from "$lib/watch.svelte.js";
import { enqueue, markHidden, playMusic, startRadio } from "./engine.svelte.js";
import { addToPlaylist, createPlaylist, whose } from "./playlists.js";
import type { MusicSource, RadioKind } from "./types.js";

export interface MusicWork { id: string; kind: string; parentId?: string | null; musicTrack?: { artists?: readonly { role: string; artist: { id: string } }[] } | null }

/** What a queue made from `work` holds: an album's or artist's tracks, or the track. */
export function sourceOf(work: { id: string; kind: string }): MusicSource {
  if (work.kind === "ALBUM") return { album: work.id };
  if (work.kind === "ARTIST") return { artist: work.id };
  return { works: [work.id] };
}

export const playNext = (work: MusicWork): Promise<void> => enqueue(sourceOf(work), "NEXT");
export const addToQueue = (work: MusicWork): Promise<void> => enqueue(sourceOf(work), "LAST");
export const shuffle = (work: MusicWork): Promise<boolean> => playMusic(sourceOf(work), { shuffle: true, key: work.id });

/** A station seeded from `work`: its artist's, its album's or its own sound. */
export function radioFrom(work: MusicWork): Promise<boolean> {
  const kind: RadioKind = work.kind === "ARTIST" ? "ARTIST" : work.kind === "ALBUM" ? "ALBUM" : "TRACK";
  return startRadio({ kind, seed: work.id }, { key: work.id });
}

/** The album a track is on. */
export const albumOf = (work: MusicWork): string | null => (work.kind === "TRACK" ? work.parentId ?? null : work.kind === "ALBUM" ? work.id : null);

/**
 * The artist a track or album is by: a track's first main performer, else
 * the artist its album sits under, read when it isn't on the card.
 */
export async function artistOf(work: MusicWork): Promise<string | null> {
  if (work.kind === "ARTIST") return work.id;
  const credited = work.musicTrack?.artists?.find((credit) => credit.role === "MAIN")?.artist.id;
  if (credited) return credited;
  if (work.kind === "ALBUM") return work.parentId ?? null;
  if (!work.parentId) return null;
  const album = (await request(WORK_CRUMB, { id: work.parentId }, { policy: CachePolicy.CacheOrNetwork })).work;
  return album?.parentId ?? null;
}

/** Stars as the server keeps them: 0–10, two to a star; null clears. */
export async function rate(id: string, stars: number | null): Promise<void> {
  try {
    const data = await request(SET_RATING, { id, rating: stars == null ? null : stars * 2 });
    setUserData(id, data.setRating);
    toast(stars == null ? "Rating cleared" : `Rated ${stars} ${stars === 1 ? "star" : "stars"}`);
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
  }
}

/**
 * "Don't play this", or "Play this again": nothing picked for the listener
 * chooses a hidden track, and a play-through passes over it. The queue here
 * marks it at once. Resolves whether it took.
 */
export async function setHidden(work: { id: string }, hidden: boolean): Promise<boolean> {
  try {
    const data = await request(SET_TRACK_HIDDEN, { id: work.id, hidden });
    setUserData(work.id, data.setTrackHidden as never);
    markHidden(work.id, hidden);
    toast(hidden ? "Hidden from autoplay. It still plays when you pick it." : "It plays again", "success");
    return true;
  } catch (cause) {
    said(cause);
    return false;
  }
}

/** Errors as a toast says them. */
const said = (cause: unknown): void => toast(cause instanceof Error ? cause.message : String(cause), "error");

/**
 * Tracks that sound like `track`, in a sheet: picking one plays them all from
 * it. The list is the server's (`Work.similar`), so it's empty until the
 * library has been listened to.
 */
export async function similarTracks(track: { id: string; title: string }): Promise<void> {
  let found: { id: string; title: string; musicTrack?: { artistCredit?: string | null } | null }[];
  try {
    found = (await request(MUSIC_SIMILAR_TRACKS, { id: track.id })).work?.similar ?? [];
  } catch (cause) { said(cause); return; }
  if (!found.length) { toast("Nothing in the library sounds like this yet."); return; }
  const ids = found.map((each) => each.id);
  showActions({
    title: "Similar tracks", subtitle: `Like “${track.title}”`,
    choices: found.map((each) => ({ value: each.id, label: each.title, hint: each.musicTrack?.artistCredit ?? "" })),
    pick: (id) => void playMusic({ works: ids }, { startWorkId: id, key: id }),
  });
}

/**
 * "Add to playlist": one of the viewer's own (smart ones fill themselves),
 * one shared with them to edit, or a new one named here.
 */
export async function addToPlaylistMenu(work: { id: string; title: string }): Promise<void> {
  let lists: { id: string; title: string; smart: boolean; hint?: string }[];
  try {
    const [own, shared] = await Promise.all([request(MUSIC_PLAYLISTS, {}, { policy: CachePolicy.NetworkOnly }), request(MUSIC_SHARED_PLAYLISTS, {}, { policy: CachePolicy.NetworkOnly })]);
    lists = [
      ...own.playlists.edges.map(({ node }) => node),
      ...shared.sharedPlaylists.edges.map(({ node }) => node).filter((list) => list.access === "EDIT").map((list) => ({ ...list, hint: whose(list) })),
    ].filter((list) => !list.smart);
  } catch (cause) { said(cause); return; }
  const add = (id: string, title: string) => addToPlaylist(id, [work.id]).then(() => toast(`Added to “${title}”`, "success"), said);
  const named = () => askText({
    title: "New playlist", detail: `With “${work.title}” in it`, placeholder: "Playlist name",
    done: (title) => void createPlaylist(title).then((id) => add(id, title), said),
  });
  if (!lists.length) { named(); return; }
  showActions({
    title: "Add to playlist", subtitle: work.title,
    choices: [{ value: "new", label: "New playlist…" }, ...lists.map((list) => ({ value: list.id, label: list.title, hint: list.hint }))],
    pick: (value) => {
      if (value === "new") setTimeout(named);
      else void add(value, lists.find((list) => list.id === value)?.title ?? "the playlist");
    },
  });
}
