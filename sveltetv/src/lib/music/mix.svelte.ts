// SPDX-License-Identifier: AGPL-3.0-only
//
// The mix builder (DESIGN.md Music), as the web's (`web/src/lib/music/mix.svelte.ts`):
// artists, albums and tracks gathered as seeds, then played as the server's MIX
// station, a blend of them and what sounds like them. Seeds come from the
// builder's search or "Add to mix" in the shared menu, and stay while it's closed.
//
// A preview is the station itself: its queue is made and its first tracks
// listed, and Play picks that same queue up, so what was previewed is what
// plays. A preview left unplayed is deleted. A mix can be kept to one mood,
// style, genre or decade (`narrow`), sent as the MIX's `value`.

import { CREATE_PLAY_QUEUE, DELETE_PLAY_QUEUE } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { toast } from "$lib/ui.svelte.js";
import { mixValue, type MixNarrowing } from "$music/browse";
import { loadQueue, music, readAlbumCovers, startRadio } from "./engine.svelte.js";
import type { QueueTrack, RadioInput } from "./types.js";

/** A seed as its chip draws it. */
export interface Seed {
  id: string;
  kind: string;
  title: string;
  images?: readonly { kind: string; url: string }[] | null;
  parentId?: string | null;
  line?: string;
}

/** Past this, a blend stops sounding like any of them. */
export const MAX_SEEDS = 10;
const PREVIEW = 20;

export const mix = $state<{
  open: boolean;
  seeds: Seed[];
  /** The one mood, style, genre or decade the mix keeps to; null for anything. */
  narrow: MixNarrowing | null;
  /** The previewed station: its queue, title, first tracks, and the seeds it's of. */
  preview: { id: string; title: string; tracks: QueueTrack[]; seeds: string } | null;
  previewing: boolean;
}>({ open: false, seeds: [], narrow: null, preview: null, previewing: false });

/** What the mix is made of, as a preview is keyed: its seeds and what it keeps to. */
export const seedKey = (): string => `${mix.seeds.map((seed) => seed.id).join(",")}|${mixValue(mix.narrow) ?? ""}`;
export const mixInput = (): RadioInput => ({ kind: "MIX", seeds: mix.seeds.map((seed) => seed.id), value: mixValue(mix.narrow) });
/** The preview is of the seeds as they are now. */
export const previewCurrent = (): boolean => !!mix.preview && mix.preview.seeds === seedKey();

export function openMix(): void { mix.open = true; }

type Seedable = { id: string; kind: string; title: string; images?: Seed["images"]; parentId?: string | null;
  musicTrack?: { artistCredit?: string | null } | null; musicAlbum?: { artistCredit?: string | null } | null };

/** Add `work` as a seed, from anywhere; `open` shows the builder with it. */
export function addToMix(work: Seedable, open = true): boolean {
  if (!mix.seeds.some((seed) => seed.id === work.id)) {
    if (mix.seeds.length >= MAX_SEEDS) { toast(`A mix takes up to ${MAX_SEEDS} artists, albums and tracks.`, "error"); return false; }
    mix.seeds = [...mix.seeds, { id: work.id, kind: work.kind, title: work.title, images: work.images ?? null, parentId: work.parentId ?? null,
      line: work.musicTrack?.artistCredit ?? work.musicAlbum?.artistCredit ?? undefined }];
    readAlbumCovers([work]);
  }
  if (open) {
    // The builder opens over everything but Now playing, which it replaces.
    music.expanded = false;
    mix.open = true;
  }
  return true;
}

export function removeSeed(id: string): void {
  mix.seeds = mix.seeds.filter((seed) => seed.id !== id);
}

export function clearMix(): void {
  mix.seeds = [];
  mix.narrow = null;
  void dropPreview();
}

/** Make the station and list its first tracks. */
export async function previewMix(): Promise<void> {
  if (!mix.seeds.length || mix.previewing || previewCurrent()) return;
  const key = seedKey();
  mix.previewing = true;
  try {
    await dropPreview();
    const made = await request(CREATE_PLAY_QUEUE, { source: { radio: mixInput() } as never, start: null, startIndex: null, shuffle: false, repeat: "OFF", autoplay: false });
    const queue = made.createPlayQueue;
    // A small library's station can come round to a track again; the preview lists each once.
    const seen = new Set<string>();
    const tracks = queue.items.map((item) => item.track).filter((track): track is QueueTrack => !!track && !seen.has(track.id) && !!seen.add(track.id)).slice(0, PREVIEW);
    // The seeds changed while it was made: it's stale already.
    if (seedKey() !== key) { void request(DELETE_PLAY_QUEUE, { id: queue.id }).catch(() => {}); return; }
    readAlbumCovers(tracks);
    mix.preview = { id: queue.id, title: queue.title, tracks, seeds: key };
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
  } finally {
    mix.previewing = false;
  }
}

/** Play the mix: the previewed queue when it's of these seeds, else the station made now. */
export async function playMix(): Promise<boolean> {
  if (!mix.seeds.length) return false;
  const preview = mix.preview;
  if (preview && preview.seeds === seedKey()) {
    mix.preview = null;
    return loadQueue(preview.id);
  }
  await dropPreview();
  return startRadio(mixInput(), { key: "mix" });
}

/** Forget the preview, deleting its queue on the server. */
export async function dropPreview(): Promise<void> {
  const preview = mix.preview;
  mix.preview = null;
  if (preview) await request(DELETE_PLAY_QUEUE, { id: preview.id }).catch(() => { /* a queue nobody plays is no harm */ });
}
