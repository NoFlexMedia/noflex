// SPDX-License-Identifier: AGPL-3.0-only
//
// Music kept in this browser, as plain data: what the listener chose to keep
// (an album, an artist's discography, a playlist, hours of a station), each
// track's facts for playing it as the engine would online, what was heard
// while the server was away (to tell it later, in order), and the playback
// cache's choice of what to let go. No browser or GraphQL here, so the node
// tests hold it; `offline.svelte.ts` stores and acts on it.

export type SourceKind = "album" | "artist" | "playlist" | "station" | "works";

/** Something kept, and the tracks it held when last read, in its order. */
export interface KeptSource {
  /** `album:<id>`, `artist:<id>`, `playlist:<id>`, `track:<id>`, or a station's own. */
  key: string;
  kind: SourceKind;
  /** The work or playlist it's made from; null for a station. */
  id: string | null;
  title: string;
  subtitle: string;
  /** `PlayQueueSourceInput`: what a queue of it is made from. */
  input: Record<string, unknown>;
  trackIds: string[];
  addedAt: number;
  refreshedAt: number | null;
  smart: boolean;
}

/** Whether a kept source follows its source as that changes: a station is kept as heard. */
export const follows = (source: Pick<KeptSource, "kind">): boolean => source.kind === "album" || source.kind === "artist" || source.kind === "playlist";

export type TrackState = "queued" | "done" | "failed";

/** A kept track: the row as the queue gave it, and what playing it offline as online takes. */
export interface StoredTrack {
  id: string;
  /** `MusicTrackRow`, as the server's queue held it. */
  track: any;
  /** Its album, for browsing what's kept by album and artist. */
  album: StoredAlbum | null;
  mediaFileId: string | null;
  /** The tier it was asked at (`AudioQuality`). */
  quality: string;
  /** The session's `audio`, less its URL: container, codec, the samples gapless joins trim. */
  delivery: any;
  loudness: any;
  tags: any;
  /** Its `MusicWaveform`, for the seek bar; null where the server had none. */
  waveform?: { peaks: number[]; rms: number[]; durationMs: number } | null;
  runtimeMs: number | null;
  state: TrackState;
  bytes: number;
  error?: string;
}

export interface StoredAlbum {
  id: string;
  title: string;
  artist: string;
  artistId: string | null;
  year: number | null;
  images: { kind: string; url: string }[];
}

/** A sweet fade the server planned between two files, kept for offline. */
export interface StoredTransition {
  mode: string;
  outgoingEndMs: number;
  fadeOutStartMs: number;
  incomingStartMs: number;
  fadeInMs: number;
  overlapMs: number;
}

export const transitionKey = (from: string, to: string, maxOverlapMs: number): string => `${from}>${to}@${maxOverlapMs}`;

// ---- following sources ---------------------------------------------------------------

export interface RefreshPlan {
  /** Tracks to fetch: new to a source, or failed before. */
  fetch: string[];
  /** Tracks no kept source holds any more. */
  drop: string[];
  sources: KeptSource[];
}

/**
 * Compares each kept source with what it holds now (`fresh`, by key; a source
 * missing from it couldn't be read and stays as it was) and with what's here
 * (`held`: kept tracks whatever their state, `failed` among them).
 */
export function planRefresh(sources: readonly KeptSource[], fresh: ReadonlyMap<string, string[]>, held: ReadonlySet<string>, failed: ReadonlySet<string> = new Set(), now = Date.now()): RefreshPlan {
  const next = sources.map((source) => {
    const tracks = fresh.get(source.key);
    return tracks && follows(source) ? { ...source, trackIds: tracks, refreshedAt: now } : source;
  });
  const wanted = wantedBy(next);
  return {
    fetch: [...wanted].filter((id) => !held.has(id) || failed.has(id)),
    drop: [...held].filter((id) => !wanted.has(id)),
    sources: next,
  };
}

/** Every track some kept source holds, in the sources' order. */
export function wantedBy(sources: readonly Pick<KeptSource, "trackIds">[]): Set<string> {
  const wanted = new Set<string>();
  for (const source of sources) for (const id of source.trackIds) wanted.add(id);
  return wanted;
}

/** A track of unknown length counts as a typical song's. */
const TYPICAL_MS = 210_000;

/** The tracks a station kept for `targetMs` of listening needs: the queue's tracks from the start until their lengths reach it. */
export function stationTracks<T extends { runtimeMs?: number | null }>(tracks: readonly T[], targetMs: number): T[] {
  const out: T[] = [];
  let total = 0;
  for (const track of tracks) {
    if (total >= targetMs) break;
    out.push(track);
    total += track.runtimeMs && track.runtimeMs > 0 ? track.runtimeMs : TYPICAL_MS;
  }
  return out;
}

/**
 * A playing station's queue `source` as `createPlayQueue` takes it again, to
 * keep hours of it: a radio is stored as the server's station (its kind in
 * lower case, with how far it got), the rest as they were sent. Null for
 * anything that isn't a station.
 */
export function stationInput(source: unknown): Record<string, unknown> | null {
  const stored = (typeof source === "string" ? JSON.parse(source) : source) as Record<string, any> | null;
  const radio = stored?.radio;
  if (radio?.kind) {
    return { radio: { kind: String(radio.kind).toUpperCase(), ...(radio.seed ? { seed: radio.seed } : {}), ...(radio.value ? { value: radio.value } : {}), ...(radio.seeds?.length ? { seeds: radio.seeds } : {}) } };
  }
  if (stored?.adventure?.from && stored.adventure.to) return { adventure: { from: stored.adventure.from, to: stored.adventure.to } };
  if (typeof stored?.sage === "string") return { sage: stored.sage };
  return null;
}

// ---- while the server is away -------------------------------------------------------------

export type JournalKind = "progress" | "favorite" | "rating";

export interface JournalEntry {
  kind: JournalKind;
  workId: string;
  at: number;
  /** A progress report's `PlaybackState`. */
  state?: "PLAYING" | "PAUSED" | "STOPPED";
  positionMs?: number;
  favorite?: boolean;
  /** Out of 10; null clears it. */
  rating?: number | null;
}

const stopped = (entry: JournalEntry): boolean => entry.kind === "progress" && entry.state === "STOPPED";
const sameListen = (before: JournalEntry, after: JournalEntry): boolean => before.kind === "progress" && before.workId === after.workId && !stopped(before);

/**
 * `journal` with `entry` after it. The server counts a listen from its first
 * report to its STOPPED, so within one listen only the first report, the
 * latest before the end and the STOPPED are worth keeping: a report after
 * another of the same listen replaces it unless that one opened the listen.
 * A favorite or rating replaces an earlier one of the same work that nothing
 * followed.
 */
export function appendToJournal(journal: readonly JournalEntry[], entry: JournalEntry): JournalEntry[] {
  const last = journal.at(-1);
  if (!last) return [entry];
  if (entry.kind === "progress") {
    if (last.kind === "progress" && sameListen(last, entry)) {
      const before = journal.at(-2);
      const opened = !before || !sameListen(before, last);
      if (!opened && !stopped(entry)) return [...journal.slice(0, -1), entry];
    }
    return [...journal, entry];
  }
  if (last.kind === entry.kind && last.workId === entry.workId) return [...journal.slice(0, -1), entry];
  return [...journal, entry];
}

/**
 * Tells the server what waited for it, oldest first: `next` gives the entry at
 * the head (null to stop), `send` says whether it's dealt with (sent, or
 * refused for good) or must wait, and `done` takes it off. The server counts a
 * listen again only when it began after the last one ended, by its clock, so a
 * STOPPED is followed by a gap.
 */
export async function replayJournal(next: () => JournalEntry | null, send: (entry: JournalEntry) => Promise<boolean>, done: (entry: JournalEntry) => Promise<void> | void, gapMs = 20): Promise<void> {
  for (;;) {
    const entry = next();
    if (!entry) return;
    if (!(await send(entry))) return;
    await done(entry);
    if (stopped(entry)) await new Promise((resolve) => setTimeout(resolve, gapMs));
  }
}

// ---- the playback cache ------------------------------------------------------------------

/** Tiers from best down; a copy at a better tier than asked serves as well. */
export const QUALITY_ORDER = ["ORIGINAL", "HIGH", "MEDIUM", "LOW", "MINIMUM"];

/** Whether a copy kept at `kept` serves a request for `asked`. */
export const servesQuality = (kept: string, asked: string): boolean => {
  const have = QUALITY_ORDER.indexOf(kept);
  const want = QUALITY_ORDER.indexOf(asked);
  return have >= 0 && want >= 0 && have <= want;
};

export interface CachedCopy {
  /** The track's work id. */
  id: string;
  bytes: number;
  /** When it last played, ms. */
  usedAt: number;
}

/** What to let go so the cache fits `budget`: least recently played first, never what's in `keep`. */
export function evictions(entries: readonly CachedCopy[], budget: number, keep: ReadonlySet<string> = new Set()): string[] {
  let total = entries.reduce((sum, entry) => sum + entry.bytes, 0);
  const out: string[] = [];
  for (const entry of [...entries].sort((a, b) => a.usedAt - b.usedAt)) {
    if (total <= budget) break;
    if (keep.has(entry.id)) continue;
    out.push(entry.id);
    total -= entry.bytes;
  }
  return out;
}

// ---- browsing what's kept -----------------------------------------------------------------

export interface OfflineAlbum {
  id: string;
  title: string;
  artist: string;
  artistId: string | null;
  year: number | null;
  images: { kind: string; url: string }[];
  /** By disc and number. */
  tracks: StoredTrack[];
}

export interface OfflineArtist {
  id: string | null;
  name: string;
  images: { kind: string; url: string }[];
  /** Newest first. */
  albums: OfflineAlbum[];
}

export interface OfflineLibrary {
  tracks: StoredTrack[];
  albums: OfflineAlbum[];
  artists: OfflineArtist[];
  /** Playlists, stations and mixes kept. */
  lists: KeptSource[];
}

const sortable = (title: string): string => title.toLowerCase().replace(/^(the|a|an)\s+/, "");
const byTitle = (a: string, b: string): number => sortable(a).localeCompare(sortable(b));
const inAlbum = (a: StoredTrack, b: StoredTrack): number => (a.track.parentIndex ?? 1) - (b.track.parentIndex ?? 1) || (a.track.indexNumber ?? 0) - (b.track.indexNumber ?? 0);
const mainArtist = (track: any): { id: string; title: string } | null => track.musicTrack?.artists?.find((credit: any) => credit.role === "MAIN")?.artist ?? null;

/**
 * What's on the device, laid out as Music's tabs lay out the library: the
 * kept tracks that are whole (`done`), grouped by album and by album artist.
 * `artistImages` lends each artist kept whole their portrait.
 */
export function offlineLibrary(stored: Iterable<StoredTrack>, sources: readonly KeptSource[], artistImages: ReadonlyMap<string, { kind: string; url: string }[]> = new Map()): OfflineLibrary {
  const tracks = [...stored].filter((track) => track.state === "done").sort((a, b) => byTitle(a.track.title ?? "", b.track.title ?? ""));
  const byAlbum = new Map<string, StoredTrack[]>();
  for (const track of tracks) {
    const key = track.album?.id ?? track.track.parentId ?? `single:${track.id}`;
    byAlbum.set(key, [...(byAlbum.get(key) ?? []), track]);
  }
  const albums: OfflineAlbum[] = [...byAlbum].map(([id, list]) => {
    const first = list[0]!;
    const lead = mainArtist(first.track);
    return {
      id,
      title: first.album?.title || first.track.title,
      artist: first.album?.artist || first.track.musicTrack?.artistCredit || "",
      artistId: first.album?.artistId ?? lead?.id ?? null,
      year: first.album?.year ?? first.track.year ?? null,
      images: first.album?.images ?? first.track.images ?? [],
      tracks: [...list].sort(inAlbum),
    };
  }).sort((a, b) => byTitle(a.title, b.title));
  const byArtist = new Map<string, OfflineAlbum[]>();
  for (const album of albums) {
    const key = album.artistId ?? album.artist.toLowerCase();
    byArtist.set(key, [...(byArtist.get(key) ?? []), album]);
  }
  const artists: OfflineArtist[] = [...byArtist.values()].map((list) => ({
    id: list[0]!.artistId,
    name: list[0]!.artist,
    images: (list[0]!.artistId && artistImages.get(list[0]!.artistId)) || [],
    albums: [...list].sort((a, b) => (b.year ?? 0) - (a.year ?? 0)),
  })).sort((a, b) => byTitle(a.name, b.name));
  const lists = sources.filter((source) => source.kind === "playlist" || source.kind === "station" || source.kind === "works").sort((a, b) => byTitle(a.title, b.title));
  return { tracks, albums, artists, lists };
}

/** `source`'s tracks that are on the device, in its order. */
export function tracksOf(library: OfflineLibrary, source: Pick<KeptSource, "trackIds">): StoredTrack[] {
  const byId = new Map(library.tracks.map((track) => [track.id, track]));
  return source.trackIds.flatMap((id) => byId.get(id) ?? []);
}

/** What matches `text` by title, artist or album, ignoring case. */
export function searchLibrary(library: OfflineLibrary, text: string): OfflineLibrary {
  const words = text.trim().toLowerCase();
  if (!words) return library;
  const has = (value: string | null | undefined) => !!value && value.toLowerCase().includes(words);
  return {
    tracks: library.tracks.filter((track) => has(track.track.title) || has(track.track.musicTrack?.artistCredit) || has(track.album?.title)),
    albums: library.albums.filter((album) => has(album.title) || has(album.artist)),
    artists: library.artists.filter((artist) => has(artist.name)),
    lists: library.lists.filter((list) => has(list.title)),
  };
}

/** A track's stored row, as pages and the queue draw it, with its album's art lent when it has none. */
export function rowOf(track: StoredTrack): any {
  const row = track.track;
  if (row.images?.length || !track.album?.images.length) return row;
  return { ...row, images: track.album.images };
}

/** An offline album or artist as a `MusicCard` draws it. */
export function albumCard(album: OfflineAlbum): any {
  return { id: album.id, kind: "ALBUM", title: album.title, year: album.year, parentId: album.artistId, images: album.images, musicAlbum: { artistCredit: album.artist, albumType: null, compilation: false }, userData: null };
}

export function artistCard(artist: OfflineArtist): any {
  return { id: artist.id ?? `name:${artist.name}`, kind: "ARTIST", title: artist.name, images: artist.images.length ? artist.images : artist.albums[0]?.images ?? [], userData: null };
}
