// SPDX-License-Identifier: AGPL-3.0-only
//
// A track's cover is its album's: tracks carry no art of their own, so the
// player, the queue, the lock screen and every card or row drawing a track
// read the albums of the tracks on screen, a batch at a time, and keep them
// for the session.

import { CachePolicy, MusicAlbumCoversStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { pickImage } from "$lib/images.js";

type Album = { cover: string | null; title: string; images: { kind: string; url: string }[] };

const albums = $state<Record<string, Album | null>>({});
const asked = new Set<string>();
let batch: string[] = [];
let timer: ReturnType<typeof setTimeout> | null = null;

/** The most ids `worksById` takes at once. */
const BATCH = 60;

function flush(): void {
  timer = null;
  const pending = batch;
  batch = [];
  for (let at = 0; at < pending.length; at += BATCH) {
    const ids = pending.slice(at, at + BATCH);
    request(new MusicAlbumCoversStore(), { ids }, { policy: CachePolicy.CacheOrNetwork }).then((data: any) => {
      for (const id of ids) albums[id] = null;
      for (const work of data.worksById ?? []) albums[work.id] = { cover: pickImage(work.images, "poster"), title: work.title, images: work.images ?? [] };
    }, () => { for (const id of ids) asked.delete(id); });
  }
}

/** A track's album as read so far: undefined until it's in. */
function albumOf(work: any): Album | null | undefined {
  const id = work.parentId as string;
  if (id in albums) return albums[id];
  if (!asked.has(id)) {
    asked.add(id);
    batch.push(id);
    timer ??= setTimeout(flush, 30);
  }
  return undefined;
}

/** The cover for a track, album or artist: its own art, else (for a track) its album's once read. */
export function coverOf(work: any): string | null {
  if (!work) return null;
  const own = pickImage(work.images, "poster");
  if (own || work.kind !== "TRACK" || !work.parentId) return own;
  return albumOf(work)?.cover ?? null;
}

/** The title of a track's album, once read. */
export function albumTitle(work: any): string | null {
  if (!work?.parentId || work.kind !== "TRACK") return null;
  return albumOf(work)?.title ?? null;
}

/** A track's album's images, once read, for art drawn as the album's would be; empty for anything else. */
export function albumImagesOf(work: any): { kind: string; url: string }[] {
  if (!work?.parentId || work.kind !== "TRACK" || work.images?.length) return [];
  return albumOf(work)?.images ?? [];
}
