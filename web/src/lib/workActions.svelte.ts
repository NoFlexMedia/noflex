// SPDX-License-Identifier: AGPL-3.0-only
//
// What a viewer can do to a title, shared by the title page's action bar and
// the menu on every card, so the two never drift apart.

import { goto } from "$app/navigation";
import {
  cache,
  CachePolicy,
  CreateCollectionStore,
  CreateExportJobStore,
  CreatePlaylistStore,
  CreateWatchRoomStore,
  MarkForSmartTranscodingStore,
  MarkPlayedStore,
  MarkUnplayedStore,
  SetFavoriteStore,
  AddToPlaylistStore,
  MediaFilesStore,
  UnmarkForSmartTranscodingStore,
  WorkDetailStore,
} from "$houdini";
import type { CachePolicies } from "houdini/runtime";
import { clientCapabilities } from "$codecs";
import { versionLabel } from "$format";
import { listen } from "$lib/audiobook.svelte.js";
import { isMusic, playWork as playMusicWork } from "$lib/music/player.svelte.js";
import { markWords } from "$lib/books.js";
import { openReport, reporting } from "$lib/reports.svelte.js";
import { addToCollection } from "$lib/collections.js";
import { request, writeUserData, writeWatchState } from "$lib/graphql.js";
import { fetchChildren, player, playWork, type PlayOptions } from "$lib/playback.svelte.js";
import { activateServer, deactivateServer } from "$lib/servers.svelte.js";
import { attempt, toast } from "$lib/ui.svelte.js";

export const CONTAINER_KINDS = ["SERIES", "SEASON", "ARTIST", "ALBUM"];
export const isContainer = (work: any): boolean => CONTAINER_KINDS.includes(work?.kind);
/** Below this, Play still resumes, but nothing offers to start over. */
export const RESUME_AFTER_MS = 30_000;

/** Where Play picks up, in ms: nowhere for a title already watched. */
export const resumeAt = (userData: any): number => (userData && !userData.played ? userData.positionMs ?? 0 : 0);
/** Watched, or partway through: either way "Mark unwatched" is what undoes it. */
export const started = (userData: any): boolean => !!userData && (!!userData.played || (userData.positionMs ?? 0) > 0 || (userData.bookProgress ?? 0) > 0);

/**
 * Bumped whenever titles are marked watched or not. Lists the server orders by
 * watch state (Continue watching) read themselves again; cards follow the cache.
 */
export const watchMarks = $state({ version: 0 });

/** Flip a favorite now and settle on the server's answer. Resolves the new value. */
export async function toggleFavorite(work: any): Promise<boolean> {
  const before = work.userData ?? {};
  const favorite = !before.favorite;
  writeWatchState(work.id, { ...before, favorite });
  const result = await attempt(() => request(new SetFavoriteStore(), { id: work.id, favorite }));
  if (result) writeUserData(work.id, result.setFavorite); else writeWatchState(work.id, before);
  return result ? favorite : !!before.favorite;
}

/**
 * Mark a title (with everything under it) watched, or unwatched, which also
 * forgets where the viewer was: it starts over and leaves Continue watching.
 * Optimistic like favorites. Resolves the server's user data, or null.
 */
export async function setWatched(work: any, played: boolean, message = played ? markWords(work).doneToast : markWords(work).undoToast): Promise<any | null> {
  const before = work.userData ?? {};
  writeWatchState(work.id, played ? { ...before, played } : { ...before, played, positionMs: 0 });
  const result = await attempt(() => request(new (played ? MarkPlayedStore : MarkUnplayedStore)(), { id: work.id }), message);
  if (!result) { writeWatchState(work.id, before); return null; }
  const after = played ? result.markPlayed : result.markUnplayed;
  writeUserData(work.id, after);
  watchMarks.version++;
  return after;
}

/**
 * The season and show an episode or a season belongs to, for Go to season and
 * Go to show. An episode filed straight under its show has no season.
 */
export function placeOf(work: any): { season: string | null; show: string | null } {
  const show = (["SEASON", "EPISODE"].includes(work?.kind) && work.seriesId) || null;
  const season = work?.kind === "EPISODE" && show && work.parentId && work.parentId !== show ? work.parentId : null;
  return { season, show };
}

/** Play a card's title on whichever server it came from: a book opens to read, an audiobook to listen. */
export async function playTitle(work: any, options: PlayOptions = {}): Promise<void> {
  if (work.kind === "BOOK") {
    await goto(work.server ? `/read/${work.id}?server=${work.server.id}` : `/read/${work.id}`);
    return;
  }
  if (work.kind === "AUDIO_BOOK" && !work.server) {
    await listen(work, { editionId: options.editionId, fromStart: options.fromStart, positionMs: options.positionMs });
    return;
  }
  // Tracks, albums and artists play through the music player, never the video player.
  if (isMusic(work) && !work.server) {
    await playMusicWork(work);
    return;
  }
  if (work.server) activateServer(work.server.id);
  await playWork(work, options);
  if (work.server && !player.current) deactivateServer();
}

export async function addToPlaylist(workId: string, playlist: { id: string; title: string }): Promise<void> {
  await attempt(() => request(new AddToPlaylistStore(), { id: playlist.id, items: [{ kind: "WORK", id: workId }] }), `Added to “${playlist.title}”`);
}

export async function addToLibraryCollection(workId: string, collection: { id: string; title: string }): Promise<void> {
  await attempt(() => addToCollection(collection.id, workId), `Added to “${collection.title}”`);
}

/** A new playlist, or a collection in the title's library, with the title in it. Resolves whether it worked. */
export async function createListWith(kind: "playlist" | "collection", title: string, work: any): Promise<boolean> {
  const done = await attempt(async () => {
    if (kind === "collection") {
      const library = work.libraryId;
      const data: any = await request(new CreateCollectionStore(), { library, title, overview: null });
      // Collection lists are per library; only that library's take the new one.
      const record = cache.get("Collection", { id: data.createCollection.id });
      for (const name of ["Collections", "CollectionMenu"] as const) cache.list(name).when({ must: { libraryId: library } } as never).append(record as never);
      await addToCollection(data.createCollection.id, work.id);
    } else {
      const data: any = await request(new CreatePlaylistStore(), { title, overview: null });
      await request(new AddToPlaylistStore(), { id: data.createPlaylist.id, items: [{ kind: "WORK", id: work.id }] });
    }
    return true;
  }, `Added to “${title}”`);
  return done !== null;
}

export async function exportEdition(editionId: string, format: "MP4" | "MKV"): Promise<void> {
  const result = await attempt(() => request(new CreateExportJobStore(), { edition: editionId, format }));
  if (result) toast("Making an offline copy — follow it under Account → Offline copies.", "success", { label: "View", run: () => goto("/account?tab=downloads") });
}

export async function startWatchRoom(editionId: string, mediaFileId: string | null = null): Promise<void> {
  const result = await attempt(() => request(new CreateWatchRoomStore(), { edition: editionId, media: mediaFileId }));
  if (result) goto(`/watch-rooms?room=${result.createWatchRoom.id}`);
}

export function copyLink(url: string): void {
  navigator.clipboard?.writeText(url).then(() => toast("Link copied", "success"), () => toast("Couldn’t access the clipboard", "error"));
}

// ---- problem reports -----------------------------------------------------------

/** Films, series and episodes on this server, for a viewer allowed to report. */
export const canReport = (work: any, elsewhere = false): boolean => reporting.allowed && !elsewhere && !work?.server && ["MOVIE", "SERIES", "EPISODE"].includes(work?.kind);

/** Report a problem with a title, about the version picked where one was. */
export function reportProblem(work: any, version: { editionId?: string | null; mediaFileId?: string | null; label?: string | null } = {}): void {
  openReport({ work, editionId: version.editionId ?? null, mediaFileId: version.mediaFileId ?? null, version: version.label ?? null });
}

// ---- smart transcoding marks ------------------------------------------------
// Marks live on the home server, like the devices they name.

export const MARKABLE_KINDS = ["MOVIE", "SERIES", "SEASON", "EPISODE"];
const MARK_STATE: Record<string, string> = { WAITING: "In the queue", READY: "Ready", NOT_NEEDED: "Plays as it is", TOO_LARGE: "Too large", NO_DEVICES: "No devices", NO_SPACE: "Waiting for space", FAILED: "Failed", DISABLED: "Off on this server" };
export const markState = (mark: any): string => (!mark ? "" : mark.state === "PREPARING" ? `Preparing ${Math.round(mark.progress * 100)}%` : MARK_STATE[mark.state] ?? "");

/**
 * Mark a title for smart transcoding, for every device with it on (`device`
 * null) or one; or take the mark back. `devices` are the viewer's, to say
 * whether marking for them reaches any. Resolves whether it changed.
 */
export async function toggleSmartMark(workId: string, device: string | null, marked: boolean, devices: { smartTranscode: boolean }[]): Promise<boolean> {
  const store = marked ? new UnmarkForSmartTranscodingStore() : new MarkForSmartTranscodingStore();
  if ((await attempt(() => request(store, { work: workId, device }))) === null) return false;
  if (marked) { toast("Unmarked", "success"); return true; }
  const view = { label: "View", run: () => goto("/account?tab=smart") };
  if (device) toast("It’ll be ready for this device next", "success", view);
  else if (devices.some((known) => known.smartTranscode)) toast("Marked. It’ll be ready next on your devices with smart transcoding on", "success", view);
  else toast("Marked, but none of your devices has smart transcoding on yet", "info", { label: "Choose devices", run: () => goto("/account?tab=devices") });
  return true;
}

// ---- versions -----------------------------------------------------------------

/** Files sharing a part index are alternate versions (1080p vs 4K); distinct indexes are parts of one long cut. */
export const isMultiPart = (files: any[]): boolean => new Set(files.map((file) => file.partIndex)).size > 1;
/** Every file is its own part, so there is nothing to choose between, only parts to name. */
export const onlyParts = (files: any[]): boolean => isMultiPart(files) && files.length === new Set(files.map((file) => file.partIndex)).size;

/**
 * A title's editions, each with its versions best for this browser first, as
 * the title page lists them. Read when asked for, never per card.
 */
export async function versionsOf(workId: string): Promise<{ edition: any; files: any[] }[]> {
  const detail: any = await request(new WorkDetailStore(), { id: workId }, { policy: CachePolicy.CacheOrNetwork });
  const bestFor = await clientCapabilities().catch(() => undefined);
  return Promise.all((detail.editions ?? []).map(async (edition: any) => {
    const media: any = await request(new MediaFilesStore(), { edition: edition.id, bestFor }, { policy: CachePolicy.CacheOrNetwork });
    return { edition, files: media.mediaFiles };
  }));
}

/** The edition a title plays unless told otherwise. Throws what to tell the viewer when it has none. */
export async function firstEdition(work: any): Promise<any> {
  const detail: any = await request(new WorkDetailStore(), { id: work.id }, { policy: CachePolicy.CacheOrNetwork });
  const edition = detail.editions?.[0];
  if (!edition) throw new Error(`“${work.title}” has nothing playable attached yet.`);
  return edition;
}

/** How a version is named wherever one is picked. */
export function fileLabel(file: any, files: any[]): string {
  const multiPart = isMultiPart(files);
  return [multiPart ? `Part ${file.partIndex + 1}` : "", versionLabel(file.probe) ?? (multiPart ? "" : file.path.split("/").pop())].filter(Boolean).join(" · ");
}

// ---- up next ------------------------------------------------------------------

export interface UpNext { work: any; resume?: boolean; rewatch?: boolean }

/**
 * For a show or season, the episode a Play starts from: in progress first,
 * then the first unwatched, else the very first (a rewatch). Also counts each
 * season's episodes and how many are watched, for the season tiles.
 */
export async function findUpNext(libraryId: string, workId: string, policy: CachePolicies = CachePolicy.CacheAndNetwork): Promise<{ upNext: UpNext | null; seasonStats: Record<string, { total: number; watched: number }> }> {
  const top = await fetchChildren(libraryId, workId, policy);
  const seasons = top.filter((item) => item.kind === "SEASON");
  const groups = seasons.length ? await Promise.all(seasons.map((season) => fetchChildren(libraryId, season.id, policy))) : [top];
  const seasonStats = Object.fromEntries(seasons.map((season, index) => {
    const episodes = groups[index] ?? [];
    return [season.id, { total: episodes.length, watched: episodes.filter((item) => item.userData?.played).length }];
  }));
  const episodes = groups.flat();
  const inProgress = episodes.find((item) => !item.userData?.played && item.userData?.positionMs > 0);
  const next = inProgress ?? episodes.find((item) => !item.userData?.played);
  const upNext = next ? { work: next, resume: !!inProgress } : episodes[0] ? { work: episodes[0], rewatch: true } : null;
  return { upNext, seasonStats };
}

/** The label a Play for `upNext` carries, as the title page shows it. */
export const upNextVerb = (upNext: UpNext): string => (upNext.rewatch ? "Watch again" : upNext.resume ? "Resume" : "Play");
