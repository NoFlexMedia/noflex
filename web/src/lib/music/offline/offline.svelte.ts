// SPDX-License-Identifier: AGPL-3.0-only
//
// Music kept in this browser, PlexAmp's way: albums, discographies, playlists
// and hours of a station kept at the downloads' quality and following their
// source as it changes; recently streamed tracks kept to play again; and
// listens, favorites and ratings made while the server was away, told to it in
// order once it's back. It plays what's here by standing in for the engine's
// `source()` (`media.ts`), so the engine never knows where bytes come from.
//
// - A source's tracks are what the server's queue of it holds: a queue is
//   made, read whole and deleted, so an album, an artist or a smart playlist
//   is kept in exactly the order it plays.
// - A kept track stores its session's delivery, its loudness, its waveform
//   and the sweet fades between it and its neighbours, so it plays offline as
//   it streams.
// - Kept sources are read again on start, when the server comes back and
//   every half hour; a station is kept as it was heard.
// - Downloads run here, outside any component, a few at a time; what was
//   still to fetch when the page closed carries on when it opens again.

import { CachePolicy, CreatePlayQueueStore, DeletePlayQueueStore, MusicAlbumsByIdStore, MusicQueuePageStore, PlayQueuePositionStore, ServerInfoStore, SetFavoriteStore, SetRatingStore } from "$houdini";
import { request, writeUserData, writeWatchState } from "$lib/graphql.js";
import { pickImage, sized } from "$lib/images.js";
import { server, useTrackSource, type Stream, type TrackFile, type TrackSource } from "$lib/music/media.js";
import { musicSettings } from "$lib/music/settings.svelte.js";
import { onReach } from "$lib/reach.js";
import { toast } from "$lib/ui.svelte.js";
import { audioOptions, formatsFor, gaplessPossible, type AudioQuality } from "$music/delivery";
import type { TransitionPlan } from "$music/fades";
import { probeSupport } from "$music/support";
import { isConnectionError } from "$refresh";
import {
  appendToJournal,
  evictions,
  offlineLibrary,
  planRefresh,
  replayJournal,
  rowOf,
  servesQuality,
  stationTracks,
  tracksOf,
  transitionKey,
  wantedBy,
  type JournalEntry,
  type KeptSource,
  type OfflineLibrary,
  type SourceKind,
  type StoredTrack,
  type StoredTransition,
} from "./plan.js";
import { registerShell, unregisterShell } from "./shell.js";
import { AccountDb, artKey, audioKey, cachedKey, forgetAccount, forgetAccountEntry, keptAccounts, keptCacheName, playedCacheName, rememberAccount, type KeptAccount } from "./store.js";

/** How often kept music is compared with its sources while the server's there. */
const REFRESH_MS = 30 * 60_000;
/** How often an away server is asked whether it's back. */
const PROBE_MS = 8_000;
/** Tracks fetched at once. */
const PARALLEL = 3;
/** A streamed track larger than this isn't held to cache: it would sit in memory whole. */
const CACHE_MAX_BYTES = 160 * 1024 * 1024;
/** The lengths of a station offered to keep, hours. */
export const STATION_HOURS = [1, 2, 4, 8];

/** A copy the playback cache holds, with what playing it as it streamed takes. */
interface CachedCopy {
  id: string;
  track: any;
  mediaFileId: string;
  quality: string;
  delivery: any;
  loudness: any;
  tags: any;
  runtimeMs: number | null;
  bytes: number;
  usedAt: number;
}

const message = (cause: unknown): string => (cause instanceof Error ? cause.message : String(cause));
const unreachable = (cause: unknown): boolean => isConnectionError(message(cause)) || (cause instanceof TypeError && /fetch/i.test(cause.message));
/** A delivery as kept: its URL carries a session's token and means nothing later. */
const kept = (delivery: any): any => { const { url: _url, ...rest } = delivery ?? {}; return rest; };

class Offline {
  /** `<server id>:<user id>`, while someone is signed in (or listening to what they kept). */
  account = $state<string | null>(null);
  /** The server isn't answering. */
  away = $state(false);
  /** The page opened while the server was away, as `identity`. */
  booted = $state(false);
  /** Music shows only what's kept here: the Downloaded filter. */
  filter = $state(false);
  sources = $state<KeptSource[]>([]);
  tracks = $state<Record<string, StoredTrack>>({});
  /** Sources being read to keep, by key. */
  reading = $state<string[]>([]);
  /** Tracks on their way: bytes so far, and of how many when the server says. */
  fetching = $state<Record<string, { received: number; total: number }>>({});
  /** Object URLs of kept art, by album or artist. */
  art = $state<Record<string, string>>({});
  /** What the playback cache holds, bytes. */
  cachedBytes = $state(0);
  /** Reports and changes waiting for the server. */
  waiting = $state(0);

  library: OfflineLibrary = $derived(offlineLibrary(Object.values(this.tracks).map((track) => this.#withArt(track)), this.sources, this.#artistImages()));
  /** Anything kept, or on its way. */
  any = $derived(this.sources.length > 0);
  /** Music shows only what's here: the server's away, or the filter's on. */
  showing = $derived(!!this.account && (this.away || (this.filter && this.sources.length > 0)));

  #db: AccountDb | null = null;
  #identity: KeptAccount | null = null;
  #journal: JournalEntry[] = [];
  #transitions = new Map<string, StoredTransition>();
  #cached = new Map<string, CachedCopy>();
  #pending: string[] = [];
  #running = 0;
  #flushing = false;
  #refreshing = false;
  #probe: ReturnType<typeof setInterval> | null = null;
  #timer: ReturnType<typeof setInterval> | null = null;
  #albums = new Map<string, Promise<any | null>>();
  #persistAsked = false;
  /** Told when the server answers again after the page opened without it. */
  whenBack: (() => void) | null = null;

  constructor() {
    if (typeof window === "undefined") return;
    onReach((answered) => this.#setAway(!answered));
    addEventListener("offline", () => this.#setAway(true));
    addEventListener("online", () => void this.#ask());
  }

  // ---- whose music -------------------------------------------------------------------------

  /** Open `identity`'s kept music: the layout calls this once someone is signed in. */
  async attach(identity: KeptAccount, { booted = false } = {}): Promise<void> {
    if (this.account === identity.account) { this.booted = booted; return; }
    this.detach();
    this.account = identity.account;
    this.#identity = identity;
    this.booted = booted;
    let db: AccountDb;
    try {
      db = await AccountDb.open(identity.account);
    } catch {
      return;
    }
    if (this.account !== identity.account) { db.close(); return; }
    this.#db = db;
    const [sources, tracks, transitions, cached, journal] = await Promise.all([
      db.all<KeptSource>("sources"),
      db.all<StoredTrack>("tracks"),
      db.all<StoredTransition & { key: string }>("transitions"),
      db.all<CachedCopy>("cached"),
      db.get<JournalEntry[]>("meta", "journal"),
    ]);
    if (this.#db !== db) return;
    this.sources = sources.sort((a, b) => a.addedAt - b.addedAt);
    this.tracks = Object.fromEntries(tracks.map((track) => [track.id, track]));
    this.#transitions = new Map(transitions.map(({ key, ...plan }) => [key, plan]));
    this.#cached = new Map(cached.map((copy) => [copy.id, copy]));
    this.cachedBytes = cached.reduce((sum, copy) => sum + copy.bytes, 0);
    this.#journal = journal ?? [];
    this.waiting = this.#journal.length;
    useTrackSource(offlineSource);
    if (this.sources.length) {
      rememberAccount(identity);
      void registerShell();
    }
    void this.#loadArt();
    this.#pending = tracks.filter((track) => track.state === "queued").map((track) => track.id);
    this.#timer = setInterval(() => { if (!this.away) void this.#catchUp(); }, REFRESH_MS);
    if (booted) this.#setAway(true);
    else void this.#catchUp();
  }

  /** Let go of the account's music in this tab; what's kept stays. */
  detach(): void {
    this.#db?.close();
    this.#db = null;
    for (const url of Object.values(this.art)) URL.revokeObjectURL(url);
    if (this.#timer) clearInterval(this.#timer);
    this.#timer = null;
    this.#stopProbe();
    this.account = null;
    this.#identity = null;
    this.booted = false;
    this.away = false;
    this.filter = false;
    this.sources = [];
    this.tracks = {};
    this.fetching = {};
    this.reading = [];
    this.art = {};
    this.#pending = [];
    this.#journal = [];
    this.waiting = 0;
    this.#transitions.clear();
    this.#cached.clear();
    this.cachedBytes = 0;
    useTrackSource(null);
  }

  /**
   * Delete everything kept for the account in this browser, on signing out:
   * what's waiting is told first if the server's there to hear it.
   */
  async forget(): Promise<void> {
    const account = this.account;
    if (!account) return;
    if (this.#journal.length && !this.away) await Promise.race([this.flush(), new Promise((resolve) => setTimeout(resolve, 3000))]);
    this.detach();
    await forgetAccount(account);
    forgetAccountEntry(account);
    if (!keptAccounts().length) await unregisterShell();
  }

  /** Delete every download, keeping the cache and what's waiting for the server. */
  async removeAll(): Promise<void> {
    const db = this.#db;
    if (!db || !this.account) return;
    const account = this.account;
    this.#pending = [];
    await db.remove("sources", this.sources.map((source) => source.key));
    await db.remove("tracks", Object.keys(this.tracks));
    await db.remove("transitions", [...this.#transitions.keys()]);
    await caches.delete(keptCacheName(account));
    for (const url of Object.values(this.art)) URL.revokeObjectURL(url);
    this.sources = [];
    this.tracks = {};
    this.art = {};
    this.#transitions.clear();
    this.filter = false;
    forgetAccountEntry(account);
    if (!keptAccounts().length) await unregisterShell();
  }

  // ---- whether the server's there ----------------------------------------------------------

  #setAway(away: boolean): void {
    if (!this.account || this.away === away) return;
    this.away = away;
    if (away) {
      this.#startProbe();
      return;
    }
    this.#stopProbe();
    if (this.booted) this.whenBack?.();
    void this.#catchUp();
  }

  #startProbe(): void {
    if (this.#probe) return;
    this.#probe = setInterval(() => void this.#ask(), PROBE_MS);
  }

  #stopProbe(): void {
    if (this.#probe) clearInterval(this.#probe);
    this.#probe = null;
  }

  /** Whether the server answers; the answer itself reaches `#setAway` through `onReach`. */
  async #ask(): Promise<void> {
    if (!this.account) return;
    await request(new ServerInfoStore(), {}, { metadata: { noRefresh: true, ownServer: true } }).catch(() => {});
  }

  /** The server's there: tell it what waited, follow kept sources, and carry on fetching. */
  async #catchUp(): Promise<void> {
    await this.flush();
    await this.refresh();
    this.#pump();
  }

  // ---- keeping ----------------------------------------------------------------------------------

  /** The kept source made from a work or playlist. */
  sourceFor(id: string): KeptSource | undefined {
    return this.sources.find((source) => source.id === id);
  }

  /** How far a kept source is: tracks whole here, failed, and of how many. */
  progressOf(source: KeptSource): { done: number; failed: number; total: number } {
    let done = 0;
    let failed = 0;
    for (const id of source.trackIds) {
      const state = this.tracks[id]?.state;
      if (state === "done") done++;
      else if (state === "failed") failed++;
    }
    return { done, failed, total: source.trackIds.length };
  }

  /** Whether a track is whole here. */
  has(trackId: string): boolean {
    return this.tracks[trackId]?.state === "done";
  }

  /** Keep a track, an album or an artist's discography. */
  keepWork(work: { id: string; kind: string; title: string; musicTrack?: { artistCredit?: string } | null; images?: { kind: string; url: string }[] }): Promise<void> {
    const kind: SourceKind = work.kind === "ALBUM" ? "album" : work.kind === "ARTIST" ? "artist" : "works";
    const input = kind === "album" ? { album: work.id } : kind === "artist" ? { artist: work.id } : { works: [work.id] };
    const subtitle = kind === "album" ? "Album" : kind === "artist" ? "Discography" : work.musicTrack?.artistCredit ?? "Track";
    return this.#keep({ key: kind === "works" ? `track:${work.id}` : `${kind}:${work.id}`, kind, id: work.id, title: work.title, subtitle, input, images: kind === "artist" ? work.images ?? [] : [] });
  }

  /** Keep a playlist, following it as it's edited (or, a smart one, as it matches differently). */
  keepPlaylist(playlist: { id: string; title: string; smart?: boolean }): Promise<void> {
    return this.#keep({ key: `playlist:${playlist.id}`, kind: "playlist", id: playlist.id, title: playlist.title, subtitle: playlist.smart ? "Smart playlist" : "Playlist", input: { playlist: playlist.id }, smart: !!playlist.smart });
  }

  /** Keep `hours` of a station: its queue is made, then asked to go on, as a player nearing its end would, until it lasts that long. */
  keepStation(input: Record<string, unknown>, title: string, hours: number): Promise<void> {
    return this.#keep({ key: `station:${Date.now()}`, kind: "station", id: null, title, subtitle: hours === 1 ? "An hour of radio" : `${hours} hours of radio`, input, targetMs: hours * 3_600_000 });
  }

  async #keep(wanted: { key: string; kind: SourceKind; id: string | null; title: string; subtitle: string; input: Record<string, unknown>; smart?: boolean; targetMs?: number; images?: { kind: string; url: string }[] }): Promise<void> {
    const db = this.#db;
    if (!db || this.reading.includes(wanted.key)) return;
    if (this.away) { toast("Downloading needs your server, which can’t be reached.", "error"); return; }
    this.reading = [...this.reading, wanted.key];
    try {
      const tracks = wanted.targetMs ? await this.#stationTracks(wanted.input, wanted.targetMs) : await this.#tracksOf(wanted.input);
      if (!tracks.length) { toast(`There’s nothing in “${wanted.title}” to download yet.`); return; }
      const source: KeptSource & { images?: unknown } = {
        key: wanted.key,
        kind: wanted.kind,
        id: wanted.id,
        title: wanted.title,
        subtitle: wanted.subtitle,
        input: wanted.input,
        trackIds: tracks.map((track) => track.id),
        addedAt: Date.now(),
        refreshedAt: Date.now(),
        smart: !!wanted.smart,
        ...(wanted.images?.length ? { images: wanted.images } : {}),
      };
      await db.put("sources", [source]);
      this.sources = [...this.sources.filter((each) => each.key !== source.key), source];
      await this.#want(tracks);
      this.#firstKeep();
      if (wanted.kind === "artist" && wanted.id && wanted.images?.length) void this.#saveArt(wanted.id, wanted.images);
      toast(`Downloading “${wanted.title}”: ${tracks.length} ${tracks.length === 1 ? "track" : "tracks"}`);
    } catch (cause) {
      toast(`Couldn’t download “${wanted.title}”: ${message(cause)}`, "error");
    } finally {
      this.reading = this.reading.filter((key) => key !== wanted.key);
    }
  }

  /** The first download keeps its storage from the browser's clearing, and the app's pages here for offline. */
  #firstKeep(): void {
    if (this.#identity) rememberAccount(this.#identity);
    void registerShell();
    if (this.#persistAsked) return;
    this.#persistAsked = true;
    void navigator.storage?.persist?.().catch(() => false);
  }

  /** Queue `tracks` that aren't here yet (or failed) to be fetched. */
  async #want(tracks: any[]): Promise<void> {
    const fresh: StoredTrack[] = [];
    for (const track of tracks) {
      const known = this.tracks[track.id];
      if (known && known.state !== "failed") continue;
      fresh.push({ id: track.id, track, album: known?.album ?? null, mediaFileId: null, quality: musicSettings.current.downloadQuality, delivery: null, loudness: null, tags: null, runtimeMs: track.runtimeMs ?? null, state: "queued", bytes: 0 });
    }
    if (!fresh.length) return;
    await this.#db?.put("tracks", fresh);
    for (const track of fresh) {
      this.tracks[track.id] = track;
      if (!this.#pending.includes(track.id)) this.#pending.push(track.id);
    }
    this.#pump();
  }

  /** Try the failed tracks of `source` (or of everything) again. */
  retry(source?: KeptSource): void {
    const ids = source ? source.trackIds : Object.keys(this.tracks);
    for (const id of ids) {
      const track = this.tracks[id];
      if (track?.state !== "failed") continue;
      this.tracks[id] = { ...track, state: "queued", error: undefined };
      if (!this.#pending.includes(id)) this.#pending.push(id);
    }
    this.#pump();
  }

  /** Let go of a kept source, and the tracks nothing else kept holds. */
  async remove(key: string): Promise<void> {
    const db = this.#db;
    if (!db) return;
    await db.remove("sources", [key]);
    this.sources = this.sources.filter((source) => source.key !== key);
    await this.#dropOrphans();
  }

  /** Remove everything kept for a work or playlist. */
  async removeFor(id: string): Promise<void> {
    for (const source of this.sources.filter((each) => each.id === id)) await this.remove(source.key);
  }

  async #dropOrphans(): Promise<void> {
    const db = this.#db;
    if (!db || !this.account) return;
    const wanted = wantedBy(this.sources);
    const gone = Object.keys(this.tracks).filter((id) => !wanted.has(id));
    if (!gone.length) return;
    this.#pending = this.#pending.filter((id) => wanted.has(id));
    const cache = await caches.open(keptCacheName(this.account));
    const albums = new Set(gone.map((id) => this.tracks[id]?.album?.id).filter(Boolean) as string[]);
    await db.remove("tracks", gone);
    await Promise.all(gone.map((id) => cache.delete(audioKey(id))));
    for (const id of gone) delete this.tracks[id];
    // An album's art goes with its last track; an artist's with their source.
    const still = new Set(Object.values(this.tracks).map((track) => track.album?.id));
    const artists = new Set(this.sources.filter((source) => source.kind === "artist").map((source) => source.id));
    for (const album of albums) {
      if (still.has(album)) continue;
      await cache.delete(artKey(album));
      if (this.art[album]) { URL.revokeObjectURL(this.art[album]); delete this.art[album]; }
    }
    for (const id of Object.keys(this.art)) {
      if (still.has(id) || artists.has(id)) continue;
      await cache.delete(artKey(id));
      URL.revokeObjectURL(this.art[id]!);
      delete this.art[id];
    }
    if (!this.sources.length) {
      forgetAccountEntry(this.account);
      if (!keptAccounts().length) await unregisterShell();
    }
  }

  // ---- what a source holds -----------------------------------------------------------------------

  async #makeQueue(input: Record<string, unknown>): Promise<string> {
    const data = await request(new CreatePlayQueueStore(), { source: input, start: null, startIndex: null, shuffle: false, repeat: "OFF", autoplay: false });
    return data.createPlayQueue.id;
  }

  async #readQueue(id: string): Promise<any[]> {
    const tracks: any[] = [];
    for (let offset = 0; ;) {
      const data = await request(new MusicQueuePageStore(), { id, offset, first: 200 });
      const queue = data.playQueue;
      if (!queue) break;
      for (const item of queue.items) if (item.track) tracks.push(item.track);
      offset += queue.items.length;
      if (!queue.items.length || offset >= queue.length) break;
    }
    return tracks;
  }

  #forgetQueue(id: string): void {
    request(new DeletePlayQueueStore(), { id }).catch(() => { /* a queue nobody plays is no harm */ });
  }

  /** What `input` plays, as the server makes a queue of it: read whole, then let go. */
  async #tracksOf(input: Record<string, unknown>): Promise<any[]> {
    const id = await this.#makeQueue(input);
    try { return await this.#readQueue(id); } finally { this.#forgetQueue(id); }
  }

  /** A station's tracks until they last `targetMs`. The server adds to a station as its player nears the end, so this says it's there, waits, and reads again. */
  async #stationTracks(input: Record<string, unknown>, targetMs: number): Promise<any[]> {
    const id = await this.#makeQueue(input);
    try {
      let tracks = await this.#readQueue(id);
      let still = 0;
      for (let round = 0; round < 60 && still < 3; round++) {
        if (stationTracks(tracks, targetMs).length < tracks.length) break;
        const last = (await request(new MusicQueuePageStore(), { id, offset: Math.max(0, tracks.length - 1), first: 1 })).playQueue?.items.at(-1)?.itemId;
        if (last == null) break;
        await request(new PlayQueuePositionStore(), { id, item: last, position: 0 });
        await new Promise((resolve) => setTimeout(resolve, 1500));
        const more = await this.#readQueue(id);
        still = more.length > tracks.length ? 0 : still + 1;
        tracks = more;
      }
      return stationTracks(tracks, targetMs);
    } finally {
      this.#forgetQueue(id);
    }
  }

  // ---- fetching -------------------------------------------------------------------------------

  #pump(): void {
    while (this.#running < PARALLEL && this.#pending.length && !this.away && this.#db) {
      const id = this.#pending.shift()!;
      this.#running++;
      void this.#fetch(id).finally(() => {
        this.#running--;
        if (!this.#running && !this.#pending.length) void this.#planTransitions();
        this.#pump();
      });
    }
  }

  async #albumOf(id: string | null | undefined): Promise<any | null> {
    if (!id) return null;
    let found = this.#albums.get(id);
    if (!found) {
      found = request(new MusicAlbumsByIdStore(), { ids: [id] }, { policy: CachePolicy.CacheOrNetwork }).then((data) => data.worksById?.[0] ?? null, () => null);
      this.#albums.set(id, found);
    }
    return found;
  }

  /** One track at the downloads' quality: its delivery as a session gives it, and what playing it as online takes. */
  async #fetch(id: string): Promise<void> {
    const db = this.#db;
    const account = this.account;
    const stored = this.tracks[id];
    if (!db || !account || !stored || stored.state === "done") return;
    const quality = musicSettings.current.downloadQuality;
    this.fetching[id] = { received: 0, total: 0 };
    try {
      const file = await server.resolve({ id, runtimeMs: stored.track.runtimeMs });
      const albumWork = await this.#albumOf(stored.track.parentId);
      const support = probeSupport();
      const stream = await server.open(file, audioOptions(quality, formatsFor(support, gaplessPossible(support))));
      let bytes: number;
      try {
        bytes = await this.#save(keptCacheName(account), audioKey(id), stream.url, id);
      } finally {
        server.close(stream);
      }
      const album = albumWork ? { id: albumWork.id, title: albumWork.title, artist: albumWork.musicAlbum?.artistCredit ?? "", artistId: albumWork.parentId ?? null, year: albumWork.year ?? null, images: albumWork.images ?? [] } : null;
      // Its waveform goes with it, so the seek bar draws offline as online.
      const waveform = await server.waveform(file).catch(() => null);
      const done: StoredTrack = { ...stored, album, mediaFileId: file.mediaFileId, quality, delivery: kept(stream.delivery), loudness: file.loudness, tags: file.tags, waveform, runtimeMs: file.runtimeMs, state: "done", bytes, error: undefined };
      if (this.#db !== db || !this.tracks[id]) {
        // Removed while it was on its way.
        await caches.open(keptCacheName(account)).then((cache) => cache.delete(audioKey(id)));
        return;
      }
      await db.put("tracks", [done]);
      this.tracks[id] = done;
      if (album) void this.#saveArt(album.id, album.images);
    } catch (cause) {
      if (this.#db !== db || !this.tracks[id]) return;
      // The server went away: it carries on when it's back.
      if (unreachable(cause)) { this.#pending.unshift(id); return; }
      const failed: StoredTrack = { ...stored, state: "failed", error: message(cause) };
      this.tracks[id] = failed;
      await db.put("tracks", [failed]).catch(() => {});
    } finally {
      delete this.fetching[id];
    }
  }

  /** Stream `url` into `cacheName` under `key`, counting as it comes; resolves the bytes kept. */
  async #save(cacheName: string, key: string, url: string, id: string): Promise<number> {
    const response = await fetch(url);
    if (!response.ok || !response.body) throw new Error(`The server answered ${response.status}.`);
    const total = Number(response.headers.get("content-length")) || 0;
    let received = 0;
    let shown = 0;
    const counted = response.body.pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
      transform: (chunk, controller) => {
        received += chunk.byteLength;
        // A few updates a second are plenty for a progress bar.
        if (Date.now() - shown > 250) { shown = Date.now(); this.fetching[id] = { received, total }; }
        controller.enqueue(chunk);
      },
    }));
    const cache = await caches.open(cacheName);
    await cache.put(key, new Response(counted, { headers: { "content-type": response.headers.get("content-type") ?? "application/octet-stream" } }));
    return received;
  }

  /** Keep an album's or artist's art, for browsing what's here while the server is away. */
  async #saveArt(workId: string, images: { kind: string; url: string }[]): Promise<void> {
    const account = this.account;
    const url = pickImage(images, "poster");
    if (!account || !url) return;
    try {
      const cache = await caches.open(keptCacheName(account));
      if (!(await cache.match(artKey(workId)))) {
        const response = await fetch(sized(url, 600));
        if (!response.ok) return;
        await cache.put(artKey(workId), response);
      }
      await this.#loadArtOf(workId, cache);
    } catch { /* art is a nicety */ }
  }

  async #loadArtOf(workId: string, cache: Cache): Promise<void> {
    if (this.art[workId]) return;
    const response = await cache.match(artKey(workId));
    if (response) this.art[workId] = URL.createObjectURL(await response.blob());
  }

  async #loadArt(): Promise<void> {
    if (!this.account) return;
    const cache = await caches.open(keptCacheName(this.account));
    const ids = new Set<string>();
    for (const track of Object.values(this.tracks)) if (track.album?.id) ids.add(track.album.id);
    for (const source of this.sources) if (source.kind === "artist" && source.id) ids.add(source.id);
    await Promise.all([...ids].map((id) => this.#loadArtOf(id, cache).catch(() => {})));
  }

  #withArt(track: StoredTrack): StoredTrack {
    const id = track.album?.id;
    const url = id ? this.art[id] : null;
    return url && track.album ? { ...track, album: { ...track.album, images: [{ kind: "poster", url }] } } : track;
  }

  #artistImages(): Map<string, { kind: string; url: string }[]> {
    const map = new Map<string, { kind: string; url: string }[]>();
    for (const source of this.sources as (KeptSource & { images?: { kind: string; url: string }[] })[]) {
      if (source.kind !== "artist" || !source.id) continue;
      const local = this.art[source.id];
      map.set(source.id, local ? [{ kind: "poster", url: local }] : source.images ?? []);
    }
    return map;
  }

  // ---- sweet fades ---------------------------------------------------------------------------------

  /** The server's sweet fades between kept neighbours, so they fade offline as online. */
  async #planTransitions(): Promise<void> {
    const settings = musicSettings.current;
    if (!settings.sweetFades || this.away) return;
    for (const source of this.sources) {
      for (let index = 0; index + 1 < source.trackIds.length; index++) {
        const from = this.tracks[source.trackIds[index]!]?.mediaFileId;
        const to = this.tracks[source.trackIds[index + 1]!]?.mediaFileId;
        if (!from || !to || this.#transitions.has(transitionKey(from, to, settings.maxOverlapMs))) continue;
        try {
          const plan = await server.transition(from, to, settings.maxOverlapMs);
          if (plan) await this.#record(from, to, settings.maxOverlapMs, plan);
        } catch {
          return;
        }
      }
    }
  }

  /** Keep a join the server planned, between files kept here. */
  async #record(from: string, to: string, maxOverlapMs: number, plan: TransitionPlan): Promise<void> {
    const keptFiles = new Set(Object.values(this.tracks).map((track) => track.mediaFileId));
    if (!keptFiles.has(from) || !keptFiles.has(to)) return;
    const key = transitionKey(from, to, maxOverlapMs);
    const stored: StoredTransition = { mode: plan.mode, outgoingEndMs: plan.outgoingEndMs, fadeOutStartMs: plan.fadeOutStartMs, incomingStartMs: plan.incomingStartMs, fadeInMs: plan.fadeInMs, overlapMs: plan.overlapMs };
    this.#transitions.set(key, stored);
    await this.#db?.put("transitions", [{ key, ...stored }]).catch(() => {});
  }

  async transition(from: string, to: string, maxOverlapMs: number): Promise<TransitionPlan | null> {
    if (this.away) return (this.#transitions.get(transitionKey(from, to, maxOverlapMs)) as TransitionPlan | undefined) ?? null;
    const plan = await server.transition(from, to, maxOverlapMs);
    if (plan) void this.#record(from, to, maxOverlapMs, plan);
    return plan;
  }

  // ---- following sources -------------------------------------------------------------------------

  /** Compare each kept source with what it holds now: new tracks are fetched, lost ones go, failed ones are tried again. */
  async refresh(): Promise<void> {
    if (this.#refreshing || this.away || !this.#db || !this.sources.length) return;
    this.#refreshing = true;
    try {
      const fresh = new Map<string, string[]>();
      const found = new Map<string, any>();
      for (const source of this.sources) {
        if (source.kind !== "album" && source.kind !== "artist" && source.kind !== "playlist") continue;
        try {
          const tracks = await this.#tracksOf(source.input);
          fresh.set(source.key, tracks.map((track) => track.id));
          for (const track of tracks) found.set(track.id, track);
        } catch (cause) {
          if (unreachable(cause)) return;
          // A source that's gone holds nothing now.
          if (/not found/i.test(message(cause))) fresh.set(source.key, []);
        }
      }
      const held = new Set(Object.keys(this.tracks));
      const failed = new Set(Object.values(this.tracks).filter((track) => track.state === "failed").map((track) => track.id));
      const plan = planRefresh(this.sources, fresh, held, failed);
      const changed = plan.sources.filter((source, index) => source !== this.sources[index]);
      if (changed.length) await this.#db?.put("sources", changed);
      this.sources = plan.sources;
      if (plan.drop.length) await this.#dropOrphans();
      const wanted = plan.fetch.map((id) => found.get(id) ?? this.tracks[id]?.track).filter(Boolean);
      // A failed track starts over.
      for (const id of plan.fetch) if (this.tracks[id]?.state === "failed") delete this.tracks[id];
      if (wanted.length) await this.#want(wanted);
    } finally {
      this.#refreshing = false;
    }
  }

  // ---- while the server is away ----------------------------------------------------------------------

  async #keepForLater(entry: JournalEntry): Promise<void> {
    if (!this.#db) return;
    this.#journal = appendToJournal(this.#journal, entry);
    this.waiting = this.#journal.length;
    await this.#db.put("meta", [this.#journal], "journal").catch(() => {});
  }

  /** A listen's progress: sent, or kept in order for the server while it's away (or something earlier still waits). */
  async report(workId: string, positionMs: number, state: "PLAYING" | "PAUSED" | "STOPPED"): Promise<Record<string, unknown> | null> {
    const entry: JournalEntry = { kind: "progress", workId, at: Date.now(), state, positionMs: Math.max(0, Math.round(positionMs)) };
    if (!this.#journal.length && !this.away) {
      try {
        return await server.report(workId, positionMs, state);
      } catch (cause) {
        if (!unreachable(cause)) return null;
      }
    }
    await this.#keepForLater(entry);
    return null;
  }

  /** Favorite a work, or not; kept for the server while it's away. */
  async setFavorite(work: { id: string; userData?: any }, favorite: boolean): Promise<void> {
    const before = work.userData ?? {};
    writeWatchState(work.id, { ...before, favorite });
    await this.#change({ kind: "favorite", workId: work.id, at: Date.now(), favorite }, () => writeWatchState(work.id, before), favorite ? "Added to favorites" : "Removed from favorites");
  }

  /** Rate a work out of 10 (null clears it); kept for the server while it's away. */
  rate(work: { id: string }, rating: number | null): Promise<void> {
    return this.#change({ kind: "rating", workId: work.id, at: Date.now(), rating }, null, rating == null ? "Rating cleared" : "Rated");
  }

  async #change(entry: JournalEntry, undo: (() => void) | null, success: string): Promise<void> {
    if (!this.#journal.length && !this.away) {
      try {
        await this.#send(entry);
        toast(success, "success");
        return;
      } catch (cause) {
        if (!unreachable(cause)) { undo?.(); toast(message(cause), "error"); return; }
      }
    }
    if (!this.#db) { undo?.(); toast("Your server can’t be reached.", "error"); return; }
    await this.#keepForLater(entry);
    toast("Saved here. Your server hears of it once it’s back.");
  }

  async #send(entry: JournalEntry): Promise<void> {
    if (entry.kind === "progress") {
      const userData = await server.report(entry.workId, entry.positionMs ?? 0, entry.state ?? "STOPPED");
      if (userData) writeUserData(entry.workId, userData);
    } else if (entry.kind === "favorite") {
      writeUserData(entry.workId, (await request(new SetFavoriteStore(), { id: entry.workId, favorite: !!entry.favorite })).setFavorite);
    } else {
      writeUserData(entry.workId, (await request(new SetRatingStore(), { id: entry.workId, rating: entry.rating ?? null })).setRating);
    }
  }

  /**
   * Tell the server, in order, what happened while it was away. Each listen
   * goes as it was heard, PLAYING to STOPPED, so it counts as a play; one the
   * server refuses is let go, and one it can't hear yet waits with
   * everything after it.
   */
  async flush(): Promise<void> {
    if (this.#flushing || this.away || !this.#journal.length) return;
    this.#flushing = true;
    try {
      await replayJournal(
        () => (this.away ? null : this.#journal[0] ?? null),
        async (entry) => {
          try { await this.#send(entry); return true; } catch (cause) { return !unreachable(cause); }
        },
        async () => {
          this.#journal = this.#journal.slice(1);
          this.waiting = this.#journal.length;
          await this.#db?.put("meta", [this.#journal], "journal").catch(() => {});
        },
      );
    } finally {
      this.#flushing = false;
    }
  }

  // ---- playing what's here --------------------------------------------------------------------------

  /** A kept track's row as the queue and pages draw it, with its kept art. */
  row(track: StoredTrack): any {
    return rowOf(this.#withArt(track));
  }

  /** What of `from` is on the device, for playing while the server is away. */
  fallback(from: Record<string, unknown>): { title: string; tracks: any[] } {
    const library = this.library;
    const rows = (tracks: StoredTrack[]) => tracks.map((track) => rowOf(track));
    if (typeof from.album === "string") {
      const album = library.albums.find((each) => each.id === from.album);
      return { title: album?.title ?? "", tracks: rows(album?.tracks ?? []) };
    }
    if (typeof from.artist === "string") {
      const artist = library.artists.find((each) => each.id === from.artist);
      return { title: artist?.name ?? "", tracks: rows(artist?.albums.flatMap((album) => album.tracks) ?? []) };
    }
    if (typeof from.playlist === "string") {
      const kept = this.sources.find((source) => source.key === `playlist:${from.playlist}`);
      return { title: kept?.title ?? "", tracks: kept ? rows(tracksOf(library, kept)) : [] };
    }
    if (Array.isArray(from.works)) {
      const byId = new Map(library.tracks.map((track) => [track.id, track]));
      const tracks = (from.works as string[]).flatMap((id) => {
        const track = byId.get(id);
        if (track) return [track];
        return library.albums.find((album) => album.id === id)?.tracks ?? library.artists.find((artist) => artist.id === id)?.albums.flatMap((album) => album.tracks) ?? [];
      });
      return { title: tracks.length === 1 ? tracks[0]!.track.title : "Downloads", tracks: rows(tracks) };
    }
    return { title: "", tracks: [] };
  }

  // ---- the playback cache ------------------------------------------------------------------------

  /** A copy the cache holds of `trackId` that serves `quality`. */
  cachedFor(trackId: string, quality?: AudioQuality): CachedCopy | null {
    const copy = this.#cached.get(trackId);
    return copy && (!quality || servesQuality(copy.quality, quality)) ? copy : null;
  }

  /** Keep a streamed track's whole copy to play again, letting the least recently played go past the budget. */
  async cacheCopy(file: TrackFile, stream: Stream, quality: AudioQuality, body: Blob): Promise<void> {
    const account = this.account;
    const budget = musicSettings.current.cacheMb * 1024 * 1024;
    if (!account || !this.#db || budget <= 0 || body.size > budget || this.tracks[file.workId]?.state === "done") return;
    const current = this.#cached.get(file.workId);
    if (current && servesQuality(current.quality, quality)) return;
    const track = this.#rows.get(file.workId) ?? { id: file.workId };
    const copy: CachedCopy = { id: file.workId, track, mediaFileId: file.mediaFileId, quality, delivery: kept(stream.delivery), loudness: file.loudness, tags: file.tags, runtimeMs: file.runtimeMs, bytes: body.size, usedAt: Date.now() };
    try {
      const cache = await caches.open(playedCacheName(account));
      await cache.put(cachedKey(file.workId), new Response(body, { headers: { "content-type": body.type || "application/octet-stream" } }));
      await this.#db.put("cached", [copy]);
      this.#cached.set(copy.id, copy);
      await this.trimCache();
    } catch { /* over quota: it just isn't kept */ }
  }

  /** Rows of what's playing, for a cached copy to remember how it's drawn. */
  #rows = new Map<string, any>();
  rememberRow(track: any): void {
    if (track?.id) this.#rows.set(track.id, track);
  }

  async touch(trackId: string): Promise<void> {
    const copy = this.#cached.get(trackId);
    if (!copy) return;
    copy.usedAt = Date.now();
    await this.#db?.put("cached", [copy]).catch(() => {});
  }

  /** Let the cache down to its budget, as it's lowered. */
  async trimCache(keep: ReadonlySet<string> = new Set()): Promise<void> {
    const account = this.account;
    if (!account) return;
    const budget = musicSettings.current.cacheMb * 1024 * 1024;
    const gone = evictions([...this.#cached.values()], budget, keep);
    if (gone.length) {
      const cache = await caches.open(playedCacheName(account));
      await Promise.all(gone.map((id) => cache.delete(cachedKey(id))));
      await this.#db?.remove("cached", gone);
      for (const id of gone) this.#cached.delete(id);
    }
    this.cachedBytes = [...this.#cached.values()].reduce((sum, copy) => sum + copy.bytes, 0);
  }

  async clearCache(): Promise<void> {
    const account = this.account;
    if (!account) return;
    await caches.delete(playedCacheName(account));
    await this.#db?.remove("cached", [...this.#cached.keys()]);
    this.#cached.clear();
    this.cachedBytes = 0;
  }

  /** A kept or cached track's bytes, from the device. */
  async body(stream: Stream): Promise<ReadableStream<Uint8Array>> {
    const [, kind, id] = stream.url.split(":");
    const account = this.account;
    if (!account || !id) throw new Error("This track isn’t on the device.");
    const cache = await caches.open(kind === "download" ? keptCacheName(account) : playedCacheName(account));
    const response = await cache.match(kind === "download" ? audioKey(id) : cachedKey(id));
    if (!response?.body) throw new Error("This track’s download is missing. Download it again.");
    if (kind === "cache") void this.touch(id);
    return response.body;
  }
}

export const offline = new Offline();

// ---- the engine's source while someone's signed in -------------------------------------------------

/** The quality each open session was asked at, for the cache. */
const asked = new Map<string, { file: TrackFile; quality: AudioQuality }>();

/** `body` as it passes, handed whole to `done` once it's all through; a stream cut short hands nothing. */
function collect(body: ReadableStream<Uint8Array>, done: (blob: Blob) => void): ReadableStream<Uint8Array> {
  let parts: Uint8Array[] | null = [];
  let size = 0;
  return body.pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
    transform(chunk, controller) {
      if (parts) {
        parts.push(chunk);
        size += chunk.byteLength;
        if (size > CACHE_MAX_BYTES) parts = null;
      }
      controller.enqueue(chunk);
    },
    flush() { if (parts) done(new Blob(parts as BlobPart[])); },
  }));
}

/** A track's file as kept here. */
const fileOf = (track: { id: string; mediaFileId: string | null; loudness: any; tags: any; runtimeMs: number | null; quality: string }, kind: "download" | "cache"): TrackFile => ({
  workId: track.id,
  mediaFileId: track.mediaFileId ?? "",
  loudness: track.loudness,
  tags: track.tags,
  runtimeMs: track.runtimeMs,
  local: { kind, quality: track.quality as AudioQuality },
});

/** Tracks from the device first: a download, then a cached copy, then the server, whose copies are cached as they finish. */
const offlineSource: TrackSource = {
  async resolve(work) {
    const kept = offline.tracks[work.id];
    if (kept?.state === "done" && kept.delivery) return fileOf(kept, "download");
    offline.rememberRow(work);
    if (!offline.away) {
      try {
        return await server.resolve(work);
      } catch (cause) {
        if (!unreachable(cause)) throw cause;
      }
    }
    const cached = offline.cachedFor(work.id);
    if (cached) return fileOf(cached, "cache");
    throw new Error("This track isn’t downloaded, and your server can’t be reached.");
  },

  async open(file, options) {
    if (file.local?.kind === "download") {
      return { sessionId: null, url: `offline:download:${file.workId}`, delivery: offline.tracks[file.workId]!.delivery };
    }
    const cached = offline.cachedFor(file.workId, options.quality) ?? (file.local?.kind === "cache" ? offline.cachedFor(file.workId) : null);
    if (cached && (file.local?.kind === "cache" || cached.mediaFileId === file.mediaFileId)) {
      return { sessionId: null, url: `offline:cache:${file.workId}`, delivery: cached.delivery };
    }
    const stream = await server.open(file, options);
    asked.set(stream.url, { file, quality: options.quality });
    return stream;
  },

  async bytes(stream, signal) {
    if (stream.url.startsWith("offline:")) return offline.body(stream);
    const body = await server.bytes(stream, signal);
    const wanted = asked.get(stream.url);
    if (!wanted || musicSettings.current.cacheMb <= 0 || offline.has(wanted.file.workId)) return body;
    return collect(body, (blob) => void offline.cacheCopy(wanted.file, stream, wanted.quality, blob));
  },

  close(stream) {
    asked.delete(stream.url);
    if (stream.sessionId) server.close(stream);
  },

  transition: (from, to, maxOverlapMs) => offline.transition(from, to, maxOverlapMs),
  report: (workId, positionMs, state) => offline.report(workId, positionMs, state),
  // A download's waveform is kept with it; anything else is the server's to read, while it's there.
  async waveform(file) {
    const kept = offline.tracks[file.workId]?.waveform;
    if (kept) return kept;
    if (offline.away || !file.mediaFileId) return null;
    return server.waveform(file).catch(() => null);
  },
  local: async (from) => (offline.away ? offline.fallback(from) : null),
};
