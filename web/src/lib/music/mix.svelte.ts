// SPDX-License-Identifier: AGPL-3.0-only
//
// The mix builder (DESIGN.md Music): artists, albums and tracks gathered as
// seeds, then played as the server's MIX station, a blend of them and what
// sounds like them. Seeds are gathered from anywhere (the shared menu's "Add
// to mix") and kept for the tab, so a mix can be built while browsing.
//
// A preview is the station itself: its queue is made and its first tracks
// read, and Play picks that same queue up, so what was previewed is what
// plays. A preview left unplayed is deleted. A mix can be kept to one mood,
// style, genre or decade (`narrow`), which the server reads from the MIX's
// `value`.

import { CreatePlayQueueStore, DeletePlayQueueStore, MusicQueuePageStore } from "$houdini";
import { request } from "$lib/graphql.js";
import { toast } from "$lib/ui.svelte.js";
import { resumeQueue, startRadio, type RadioInput } from "$lib/music/player.svelte.js";
import { mixValue, type MixNarrowing } from "$music/browse";

/** A seed as the builder draws it: enough of a work for its chip. */
export interface Seed { id: string; kind: string; title: string; images?: unknown; parentId?: string | null; line?: string }

/** How many seeds a mix takes: past this, a blend stops sounding like any of them. */
export const MAX_SEEDS = 10;
const PREVIEW = 20;

export const mix = $state<{
  open: boolean;
  seeds: Seed[];
  /** The one mood, style, genre or decade the mix keeps to; null for anything. */
  narrow: MixNarrowing | null;
  /** The previewed station: its queue, title and first tracks; null until asked for. */
  preview: { id: string; title: string; tracks: any[]; seeds: string } | null;
  previewing: boolean;
}>({ open: false, seeds: [], narrow: null, preview: null, previewing: false });

/** What the mix is made of, as a preview is keyed: its seeds and what it keeps to. */
export const seedKey = (): string => `${mix.seeds.map((seed) => seed.id).join(",")}|${mixValue(mix.narrow) ?? ""}`;

/** The station the seeds make. */
export const mixInput = (): RadioInput => ({ kind: "MIX", seeds: mix.seeds.map((seed) => seed.id), value: mixValue(mix.narrow) });

export function openMix(): void { mix.open = true; }

/** Add `work` as a seed, from anywhere; the builder opens to show it. */
export function addToMix(work: any): void {
  if (!mix.seeds.some((seed) => seed.id === work.id)) {
    if (mix.seeds.length >= MAX_SEEDS) { toast(`A mix takes up to ${MAX_SEEDS} artists, albums and tracks.`, "error"); return; }
    mix.seeds.push({ id: work.id, kind: work.kind, title: work.title, images: work.images, parentId: work.parentId ?? null, line: work.musicTrack?.artistCredit ?? work.musicAlbum?.artistCredit ?? undefined });
  }
  mix.open = true;
}

export function removeSeed(id: string): void {
  mix.seeds = mix.seeds.filter((seed) => seed.id !== id);
}

export function clearMix(): void {
  mix.seeds = [];
  mix.narrow = null;
  void dropPreview();
}

/** Make the station and read its first tracks. */
export async function previewMix(): Promise<void> {
  if (!mix.seeds.length || mix.previewing) return;
  const key = seedKey();
  if (mix.preview?.seeds === key) return;
  mix.previewing = true;
  try {
    await dropPreview();
    const made = await request(new CreatePlayQueueStore(), { source: { radio: mixInput() }, start: null, startIndex: null, shuffle: false, repeat: "OFF", autoplay: false });
    const id = made.createPlayQueue.id;
    const page = await request(new MusicQueuePageStore(), { id, offset: 0, first: PREVIEW });
    // A small library's station can come round to a track again; the preview lists each once.
    const seen = new Set<string>();
    const tracks = (page.playQueue?.items ?? []).map((item: any) => item.track).filter((track: any) => track && !seen.has(track.id) && !!seen.add(track.id));
    // The seeds changed while it was made: this preview is already stale.
    if (seedKey() !== key) { void request(new DeletePlayQueueStore(), { id }).catch(() => {}); return; }
    mix.preview = { id, title: made.createPlayQueue.title, tracks, seeds: key };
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
    return resumeQueue(preview.id);
  }
  await dropPreview();
  return startRadio(mixInput(), { key: "mix" });
}

/** Forget the preview, deleting its queue on the server. */
export async function dropPreview(): Promise<void> {
  const preview = mix.preview;
  mix.preview = null;
  if (preview) await request(new DeletePlayQueueStore(), { id: preview.id }).catch(() => { /* a queue nobody plays is no harm */ });
}
