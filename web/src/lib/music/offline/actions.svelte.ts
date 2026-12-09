// SPDX-License-Identifier: AGPL-3.0-only
//
// What pages and the shared menu do with kept music: whether something can be
// kept, how far it is, and keeping or letting it go, with the same words
// everywhere.

import { playMusic, type MusicSource, type StartOptions } from "$lib/music/player.svelte.js";
import { app } from "$lib/session.svelte.js";
import { servers } from "$lib/servers.svelte.js";
import { confirmAction } from "$lib/ui.svelte.js";
import { offline } from "./offline.svelte.js";
import { tracksOf, type KeptSource } from "./plan.js";

/** Whether music can be kept here now: someone's signed in to this page's own server, and it allows downloads. */
export const canKeep = (): boolean => !!offline.account && !offline.away && app.server?.downloadsAllowed !== false && !servers.active;

export type KeptState =
  | { kind: "none" }
  | { kind: "reading" }
  | { kind: "fetching"; done: number; total: number; failed: number }
  | { kind: "kept"; total: number; failed: number };

/** Where keeping a work or playlist stands. */
export function keptState(id: string): KeptState {
  const source = offline.sourceFor(id);
  if (!source) return offline.reading.some((key) => key.endsWith(`:${id}`)) ? { kind: "reading" } : { kind: "none" };
  const { done, failed, total } = offline.progressOf(source);
  return done + failed < total ? { kind: "fetching", done, total, failed } : { kind: "kept", total, failed };
}

/** A line saying how far it is, for a menu or a button's tooltip. */
export function keptLine(state: KeptState): string {
  if (state.kind === "reading") return "Getting ready…";
  if (state.kind === "fetching") return `${state.done} of ${state.total} downloaded`;
  if (state.kind === "kept") return state.failed ? `${state.failed} of ${state.total} didn’t download` : "On this device";
  return "";
}

/** Let a kept source go, once the listener says so. */
export async function removeKept(source: KeptSource): Promise<void> {
  const ok = await confirmAction({ title: `Remove “${source.title}” from this device?`, message: "It stays on your server; only this browser’s copy goes.", confirmLabel: "Remove", danger: true });
  if (ok) await offline.remove(source.key);
}

/** Keep a track, album or artist, or let it go if it's kept. */
export function toggleKeepWork(work: any): Promise<void> {
  const source = offline.sourceFor(work.id);
  return source ? removeKept(source) : offline.keepWork(work);
}

export function toggleKeepPlaylist(playlist: { id: string; title: string; smart?: boolean }): Promise<void> {
  const source = offline.sourceFor(playlist.id);
  return source ? removeKept(source) : offline.keepPlaylist(playlist);
}

/** What a queue of a kept source is made from: its own source, or (a station's, a mix's) the tracks it held. */
export function inputOf(source: KeptSource): MusicSource {
  if (source.kind === "playlist" && source.id) return { playlist: source.id };
  if (source.kind === "album" && source.id) return { album: source.id };
  if (source.kind === "artist" && source.id) return { artist: source.id };
  return { works: source.trackIds };
}

export const playKept = (source: KeptSource, options: StartOptions = {}): Promise<boolean> => playMusic(inputOf(source), { key: source.key, ...options });

/** A kept playlist, station or mix as `PlaylistCard` draws it. */
export function listCard(source: KeptSource): any {
  const art = tracksOf(offline.library, source).slice(0, 4).map((track) => ({ id: track.id, work: offline.row(track) }));
  return { id: source.id ?? source.key, title: source.title, smart: source.smart, items: { nodes: art } };
}

/** Where a kept list opens: a playlist's own page, else the kept list's. */
export const listHref = (source: KeptSource): string => `/music/playlists/${encodeURIComponent(source.id ?? source.key)}`;

/** The kept list a playlist page's id names: a playlist's id, or a station's or mix's key. */
export const keptList = (id: string): KeptSource | undefined => offline.sources.find((source) => (source.kind === "playlist" ? source.id === id : source.key === id) && (source.kind === "playlist" || source.kind === "station" || source.kind === "works"));
