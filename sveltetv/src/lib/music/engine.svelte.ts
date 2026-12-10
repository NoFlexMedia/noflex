// SPDX-License-Identifier: AGPL-3.0-only
//
// The music player, as the web's engine works (`web/src/lib/music/engine.svelte.ts`):
// it works through the server's queue, follows its `playQueue` subscription,
// and reports `playQueuePosition` on every skip and every ten seconds, which is
// what refills radios and autoplay and lets the guest DJ pick.
//
// The next track's session opens while the one before plays, and some 25 s
// before a track ends the next is lined up: joined gaplessly on the same deck
// when the server's plan (`musicTransition`) says GAPLESS or PLAIN, or handed
// over on the other deck when it says SWEET. The decks (`decks.ts`) carry that
// out on whatever plays sound here.

import type { ClientCapabilities } from "$codecs";
import { formatLabel, formatsFor, gaplessPossible, outputLine, type AudioFormatSupport } from "$music/delivery";
import { maxBoostDb } from "$music/eq";
import type { TransitionPlan } from "$music/fades";
import { gainLabel, inAlbumOrder, level, needsLimiter, type Level } from "$music/leveling";
import { following, preceding, startingAt } from "$music/order";
import { SleepTimer, type MusicSleep, type MusicSleepChoice } from "$music/sleep";
import { closePlayer } from "$lib/playback.svelte.js";
import { stop as stopAudiobook } from "$lib/audiobook.svelte.js";
import {
  CAST_QUEUE_TO_DEVICE, CREATE_PLAY_QUEUE, MUSIC_ALBUMS_BY_ID, MUSIC_TRANSITION, PLAY_QUEUE, PLAY_QUEUE_POSITION, REPORT_PROGRESS, START_MUSIC_SESSION, STOP_PLAYBACK,
  TRACK_EDITIONS, TRACK_FILES, TRACK_TAGS, TRACK_WAVEFORM,
} from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { CachePolicy } from "houdini/runtime";
import { host } from "$lib/host.js";
import { pickImage, sized } from "$lib/images.js";
import { app, sessionOwner } from "$lib/session.svelte.js";
import { playbackUrl } from "$lib/tokens.js";
import { toast } from "$lib/ui.svelte.js";
import { setUserData } from "$lib/watch.svelte.js";
import type { DeckEvent, Decks, DeckTrack, Delivery } from "./decks.js";
import { ServerQueue, snapshotOf } from "./queue.js";
import { musicSettings } from "./settings.svelte.js";
import type { GuestDj, MusicSource, QueueInfo, QueueItem, QueueSnapshot, RadioInput, RepeatMode, StartOptions } from "./types.js";

class MusicState {
  queue = $state.raw<QueueInfo | null>(null);
  items = $state.raw<QueueItem[]>([]);
  current = $state.raw<QueueItem | null>(null);
  playing = $state(false);
  waiting = $state(false);
  positionMs = $state(0);
  durationMs = $state(0);
  /** Something is being lined up: the id of the work or source it's for. */
  preparing = $state<string | null>(null);
  /** Now playing is open. */
  expanded = $state(false);
  /** The output line: what's really playing, in words. */
  output = $state("");
  /** The format alone, for a badge. */
  format = $state("");
  /** A sweet fade is crossing two tracks now. */
  fading = $state(false);
  volume = $state(1);
  /** The album covers the queue's tracks show, by album id. */
  covers = $state.raw<Record<string, string | null>>({});
  /** Their albums' titles, by album id. */
  albums = $state.raw<Record<string, string>>({});
  /** The playing track's waveform, for the seek bar; null until it's read, or where there's none. */
  waveform = $state.raw<Waveform | null>(null);
  /** The sleep timer running, if one is. */
  sleep = $state.raw<MusicSleep | null>(null);
}

/** A track's amplitude along its length (`MusicWaveform`): 200 bins of peak and RMS, 0 to 255. */
export interface Waveform { peaks: readonly number[]; rms: readonly number[]; durationMs: number }

export const music = new MusicState();

/** How often the place is reported while playing; a skip or a pause reports at once. */
const REPORT_MS = 10_000;
/** How long before a track ends the next one is lined up and planned. */
const LEAD_S = 25;
/** How many tracks ahead have their sessions open. */
const AHEAD = 1;
/** Back this far, Previous starts the track again rather than going back. */
const RESTART_MS = 3_000;

// ---- the decks and what they're told ----------------------------------------------------

let decks: Decks | null = null;
let platform: Promise<{ decks: Decks; formats: () => AudioFormatSupport[] }> | null = null;

/** Android plays through the host's ExoPlayer; anything else through a browser engine. */
function ensureDecks(): Promise<{ decks: Decks; formats: () => AudioFormatSupport[] }> {
  platform ??= (async () => {
    const made = __TARGET__ === "android" && (globalThis as any).NoFlexHost?.musicStart
      ? await import("./exoDecks.js").then(({ ExoDecks, EXO_FORMATS }) => ({ decks: new ExoDecks() as Decks, formats: () => EXO_FORMATS }))
      : await Promise.all([import("./htmlDecks.js"), import("$music/support")]).then(([{ HtmlDecks }, { probeSupport }]) => ({
        decks: new HtmlDecks() as Decks,
        formats: () => { const support = probeSupport(); return formatsFor(support, gaplessPossible(support)); },
      }));
    made.decks.on(heard);
    decks = made.decks;
    applySettings();
    return made;
  })();
  return platform;
}

// ---- lining tracks up -------------------------------------------------------------------

interface Lined {
  item: QueueItem;
  editionId: string;
  mediaFileId: string;
  loudness: { trackGainDb: number; truePeakDb: number; albumGainDb?: number | null; albumTruePeakDb?: number | null } | null;
  tags: { trackGainDb?: number | null; trackPeak?: number | null; albumGainDb?: number | null; albumPeak?: number | null } | null;
  runtimeMs: number | null;
  sessionId: string | null;
  url: string;
  delivery: Delivery;
}

const lined = new Map<number, Promise<Lined>>();
let capabilities: Promise<ClientCapabilities> | null = null;

function line(item: QueueItem): Promise<Lined> {
  let pending = lined.get(item.itemId);
  if (!pending) {
    pending = (async () => {
      const track = item.track;
      if (!track) throw new Error("This track can’t be played here.");
      const { formats } = await ensureDecks();
      const { editions } = await request(TRACK_EDITIONS, { work: track.id }, { policy: CachePolicy.CacheOrNetwork });
      const edition = editions?.[0];
      if (!edition) throw new Error("This track has no recording attached.");
      const [{ mediaFiles }, tags] = await Promise.all([
        request(TRACK_FILES, { edition: edition.id }),
        request(TRACK_TAGS, { work: track.id }, { policy: CachePolicy.CacheOrNetwork }).catch(() => null),
      ]);
      const file = mediaFiles?.[0];
      if (!file) throw new Error("This track’s file isn’t on disk.");
      capabilities ??= host.capabilities();
      const data = await request(START_MUSIC_SESSION, {
        media: file.id,
        capabilities: await capabilities,
        audio: { quality: musicSettings.current.quality, formats: formats() as never },
      });
      const session = data.startPlaybackSession;
      const audio = session.audio;
      if (!audio) throw new Error("The server didn’t offer this track as audio.");
      return {
        item,
        editionId: edition.id,
        mediaFileId: file.id,
        loudness: file.loudness ?? null,
        tags: tags?.work?.musicTrack?.replayGain ?? null,
        runtimeMs: file.loudness?.durationMs ?? edition.runtimeMs ?? track.runtimeMs ?? null,
        sessionId: session.sessionId,
        url: playbackUrl(audio.url) as string,
        delivery: audio as unknown as Delivery,
      } satisfies Lined;
    })();
    lined.set(item.itemId, pending);
    pending.catch(() => lined.delete(item.itemId));
  }
  return pending;
}

/** Let go of every lined-up track but `keep`'s. */
function release(keep: Set<number>): void {
  for (const [key, pending] of lined) {
    if (keep.has(key)) continue;
    lined.delete(key);
    const owner = sessionOwner();
    pending.then((done) => {
      if (done.sessionId && owner?.()) void request(STOP_PLAYBACK, { session: done.sessionId }, { isCurrent: owner }).catch(() => {});
    }, () => {});
  }
}

/** Open the next track's session now, so its turn starts at once. */
function lineUpAhead(): void {
  const info = music.queue;
  const current = music.current;
  if (!info || !current) return;
  const keep = new Set([current.itemId]);
  for (let step = 1; step <= AHEAD; step++) {
    const item = following(music.items, current.itemId, info.repeat === "ONE" ? "OFF" : info.repeat, step);
    if (!item?.track || keep.has(item.itemId)) continue;
    keep.add(item.itemId);
    line(item).catch(() => {});
  }
  release(keep);
}

// ---- leveling and the output line ------------------------------------------------------

const levels = new Map<number, Level>();

function levelOf(done: Lined): Level {
  const items = music.items;
  const at = items.findIndex((item) => item.itemId === done.item.itemId);
  const album = done.item.track?.parentId ?? null;
  const neighbours = [items[at - 1]?.track?.parentId, items[at + 1]?.track?.parentId];
  const found = level(musicSettings.current.leveling, done.loudness, done.tags, inAlbumOrder(album, neighbours, !!music.queue?.shuffle));
  levels.set(done.item.itemId, found);
  return found;
}

function deckTrack(done: Lined): DeckTrack {
  const found = levelOf(done);
  const eq = musicSettings.current.equalizer;
  return {
    key: done.item.itemId,
    url: done.url,
    delivery: done.delivery,
    knownS: done.runtimeMs ? done.runtimeMs / 1000 : null,
    gainDb: found.gainDb,
    limiter: needsLimiter(found, maxBoostDb(eq, decks?.outputRate ?? 48_000)),
  };
}

let delivered: Delivery | null = null;

function describe(): void {
  const current = music.current;
  const found = current ? levels.get(current.itemId) : null;
  music.format = delivered ? formatLabel(delivered) : "";
  music.output = outputLine(delivered, {
    sweetFade: music.fading,
    levelDb: found?.by ? gainLabel(found.gainDb) : null,
    equalizer: musicSettings.current.equalizer.enabled,
  });
}

/** Follow the settings: the equalizer, volume and the playing track's leveling now; quality and fades from the next track. */
export function applySettings(): void {
  const settings = musicSettings.current;
  music.volume = settings.volume;
  if (!decks) return;
  decks.setEqualizer(settings.equalizer);
  decks.setVolume(settings.volume * sleepGain);
  const current = music.current && lined.get(music.current.itemId);
  current?.then((done) => {
    const track = deckTrack(done);
    decks?.setLevel(track.key, track.gainDb, track.limiter);
    describe();
  }, () => {});
  describe();
}

// ---- playing ---------------------------------------------------------------------------

/** Whether the listener wants music playing; a track still loading starts only if this still says so. */
let wanted = false;
/** Bumped by every hard start, so a slower one that lost the race stands down. */
let generation = 0;
/** The track whose successor is lined up, and that successor (null: the end). */
let planned: number | null = null;
let plannedNext: number | null = null;
let backend: ServerQueue | null = null;
let unfollow: (() => void) | null = null;
let owner: (() => boolean) | null = null;

const isViewer = () => app.phase === "app" && owner?.() === true;

/** Play item `key` from `offsetMs`, cutting whatever plays now. */
async function start(key: number, offsetMs = 0): Promise<void> {
  const item = music.items.find((each) => each.itemId === key);
  if (!item?.track) return;
  const token = ++generation;
  planned = null;
  plannedNext = null;
  music.current = item;
  music.positionMs = offsetMs;
  music.durationMs = item.track.runtimeMs ?? 0;
  music.waiting = true;
  music.fading = false;
  backend?.position(key, offsetMs);
  let done: Lined;
  try {
    const [made, found] = await Promise.all([ensureDecks(), line(item)]);
    done = found;
    if (token !== generation) return;
    showWaveform(key);
    delivered = done.delivery;
    await made.decks.start(deckTrack(done), offsetMs, wanted);
  } catch (cause) {
    if (token === generation) failed(cause);
    return;
  }
  if (token !== generation) return;
  if (!wanted) music.waiting = false;
  describe();
  lineUpAhead();
  updateNowPlaying();
}

/** What the decks say. */
function heard(event: DeckEvent): void {
  switch (event.type) {
    case "time": tick(event.key, event.positionMs, event.durationMs); break;
    case "advanced": advance(event.key); break;
    case "playing": music.playing = true; music.waiting = false; startReporting(); updateNowPlaying(); break;
    case "paused":
      if (music.playing) report("PAUSED");
      music.playing = false;
      music.waiting = false;
      updateNowPlaying();
      break;
    case "waiting": if (wanted) music.waiting = true; break;
    case "ended": void ended(); break;
    case "fading": if (music.fading !== event.on) { music.fading = event.on; describe(); } break;
    case "error": failed(new Error(event.message)); break;
    case "command": command(event.action, event.positionMs); break;
  }
}

function command(action: Extract<DeckEvent, { type: "command" }>["action"], positionMs?: number): void {
  if (!music.current) return;
  switch (action) {
    case "play": resume(); break;
    case "pause": pause(); break;
    case "next": next(); break;
    case "previous": previous(); break;
    case "stop": stopMusic(); break;
    case "seek": if (positionMs != null) seek(positionMs); break;
  }
}

function tick(key: number, positionMs: number, durationMs: number): void {
  const current = music.current;
  if (!current) return;
  if (key !== current.itemId) advance(key);
  music.positionMs = positionMs;
  if (durationMs > 0) music.durationMs = durationMs;
  const left = (music.durationMs - positionMs) / 1000;
  if (planned !== music.current?.itemId && left < LEAD_S && !music.fading) void planNext();
  positionState();
}

/** A gapless run moved on to its next track, or a handover landed. */
function advance(key: number): void {
  const previous = music.current;
  const item = music.items.find((each) => each.itemId === key);
  if (!item || previous?.itemId === key) return;
  if (previous) reportTrack(previous, "STOPPED", music.durationMs);
  music.current = item;
  music.positionMs = 0;
  music.durationMs = item.track?.runtimeMs ?? 0;
  lined.get(key)?.then((each) => { delivered = each.delivery; describe(); }, () => {});
  showWaveform(key);
  backend?.position(key, 0);
  lastReport = Date.now();
  planned = null;
  plannedNext = null;
  lineUpAhead();
  updateNowPlaying();
}

/** Line the next track up behind this one: joined on the same deck, or handed over on the other. */
async function planNext(): Promise<void> {
  const current = music.current;
  const info = music.queue;
  if (!current || !info || !decks) return;
  planned = current.itemId;
  const next = following(music.items, current.itemId, info.repeat);
  plannedNext = next?.itemId ?? null;
  if (!next?.track) return;
  const token = generation;
  let pair: [Lined, Lined];
  try {
    pair = await Promise.all([line(current), line(next)]);
  } catch {
    // The next track can't be had: `ended` moves past it.
    return;
  }
  if (token !== generation || music.current?.itemId !== current.itemId || !decks) return;
  const [outgoing, incoming] = pair;
  const settings = musicSettings.current;
  let plan: TransitionPlan | null = null;
  if (settings.sweetFades && next.itemId !== current.itemId) {
    plan = await request(MUSIC_TRANSITION, { from: outgoing.mediaFileId, to: incoming.mediaFileId, maxOverlap: settings.maxOverlapMs }, { policy: CachePolicy.CacheOrNetwork })
      .then((data) => data.musicTransition as TransitionPlan | null, () => null);
    if (token !== generation || music.current?.itemId !== current.itemId || !decks) return;
  }
  const track = deckTrack(incoming);
  if ((!plan || plan.mode !== "SWEET") && next.itemId !== current.itemId && decks.append(track)) return;
  const endMs = music.durationMs || (outgoing.runtimeMs ?? 0);
  const effective: TransitionPlan = plan && plan.mode === "SWEET"
    ? plan
    : { mode: "PLAIN", outgoingEndMs: endMs, fadeOutStartMs: endMs, incomingStartMs: 0, fadeInMs: 0, overlapMs: 0 };
  await decks.handover(track, effective, music.positionMs);
}

// ---- the seek bar's waveform -------------------------------------------------------------

/** How long the server takes to read a waveform it hadn't: well under this for a five-minute track. */
const WAVEFORM_RETRY_MS = 1_500;
/** The track whose waveform is shown or on its way. Queues number their items afresh, so it's the item and the track. */
let waveformOf: { key: number; track: string | undefined } | null = null;

/** Read the playing track's waveform: only what's playing has one drawn, so only it's asked for, never a list's. */
function showWaveform(key: number): void {
  const track = music.items.find((item) => item.itemId === key)?.track?.id;
  if (waveformOf?.key === key && waveformOf.track === track) return;
  const mine = { key, track };
  waveformOf = mine;
  music.waveform = null;
  const read = async (edition: string, file: string): Promise<Waveform | null> => {
    const { mediaFiles } = await request(TRACK_WAVEFORM, { edition });
    const found = mediaFiles?.find((each) => each.id === file) ?? mediaFiles?.[0];
    const wave = found?.waveform;
    return wave && wave.peaks.length && wave.peaks.length === wave.rms.length ? wave : null;
  };
  lined.get(key)?.then(async (done) => {
    // The first ask starts the read and answers null; one more once it's had time, then the plain bar stands.
    let found = await read(done.editionId, done.mediaFileId);
    if (!found && waveformOf === mine) {
      await new Promise((resolve) => setTimeout(resolve, WAVEFORM_RETRY_MS));
      if (waveformOf === mine) found = await read(done.editionId, done.mediaFileId);
    }
    if (waveformOf === mine) music.waveform = found;
  }).catch(() => {});
}

/** The live deck played to its end with nothing lined up behind it. */
async function ended(): Promise<void> {
  const current = music.current;
  const info = music.queue;
  if (!current || !info) return;
  const next = following(music.items, current.itemId, info.repeat);
  reportTrack(current, "STOPPED", music.durationMs);
  if (next) { await start(next.itemId); return; }
  wanted = false;
  music.playing = false;
  music.positionMs = 0;
  stopReporting();
  updateNowPlaying();
}

function failed(cause: unknown): void {
  const message = cause instanceof Error ? cause.message : String(cause);
  toast(message || "This track couldn’t be played", "error");
  music.waiting = false;
  const current = music.current;
  const next = current && music.queue ? following(music.items, current.itemId, music.queue.repeat === "ONE" ? "OFF" : music.queue.repeat) : null;
  if (next && wanted) void start(next.itemId);
  else { music.playing = false; wanted = false; }
}

// ---- the queue -------------------------------------------------------------------------

function adopt(snapshot: QueueSnapshot, queue: ServerQueue): void {
  unfollow?.();
  backend = queue;
  apply(snapshot);
  unfollow = queue.follow(apply);
}

/** A newer copy of the queue: from this TV's own change or another device's. */
function apply(snapshot: QueueSnapshot): void {
  music.queue = snapshot.info;
  music.items = snapshot.items;
  const current = music.current;
  if (current) {
    const still = snapshot.items.find((item) => item.itemId === current.itemId);
    if (still) music.current = still;
  }
  readCovers(snapshot.items);
  replan();
  updateNowPlaying();
}

/** The queue changed: if what's lined up after the current track isn't next any more, line up again. */
function replan(): void {
  lineUpAhead();
  const current = music.current;
  const info = music.queue;
  if (!current || !info || !decks || planned !== current.itemId) return;
  const next = following(music.items, current.itemId, info.repeat)?.itemId ?? null;
  if (next === plannedNext) return;
  decks.cancelAfter(current.itemId);
  planned = null;
  plannedNext = null;
}

/** Tracks carry their album's id; their covers are the albums', read once each. */
function readCovers(items: readonly QueueItem[]): void {
  readAlbumCovers(items.map((item) => item.track));
}

/** Read the covers and titles of the albums `tracks` are on, once each, for rows that mix albums. */
export function readAlbumCovers(tracks: readonly ({ parentId?: string | null } | null | undefined)[]): void {
  const known = music.covers;
  const missing = [...new Set(tracks.map((track) => track?.parentId).filter((id): id is string => !!id && !(id in known)))];
  if (!missing.length) return;
  music.covers = { ...known, ...Object.fromEntries(missing.map((id) => [id, null])) };
  request(MUSIC_ALBUMS_BY_ID, { ids: missing }, { policy: CachePolicy.CacheOrNetwork }).then((data) => {
    const found = Object.fromEntries(data.worksById.map((album) => [album.id, pickImage(album.images, "poster")]));
    music.covers = { ...music.covers, ...found };
    music.albums = { ...music.albums, ...Object.fromEntries(data.worksById.map((album) => [album.id, album.title])) };
    updateNowPlaying();
  }, () => {});
}

/** The album a queued track is on, by title, once it's read. */
export const albumTitleOf = (track: QueueItem["track"] | null | undefined): string => (track?.parentId ? music.albums[track.parentId] ?? "" : "");

/** A queued track's cover: its own art, else its album's. */
export function coverOf(track: QueueItem["track"] | null | undefined): string | null {
  if (!track) return null;
  return pickImage(track.images, "poster") ?? (track.parentId ? music.covers[track.parentId] ?? null : null);
}

/** A video or a book starting stops music, and music starting stops them. */
function takeOver(): void {
  closePlayer();
  stopAudiobook();
}

/** Make a queue of `source` and play it here. */
export async function playMusic(from: MusicSource, options: StartOptions = {}): Promise<boolean> {
  const first = Object.values(from)[0];
  const key = options.key ?? options.startWorkId ?? (typeof first === "string" ? first : "music");
  if (music.preparing) return false;
  const viewer = sessionOwner();
  if (!viewer) return false;
  music.preparing = key;
  try {
    const data = await request(CREATE_PLAY_QUEUE, {
      source: from as never,
      start: options.startWorkId ?? null,
      startIndex: null,
      shuffle: !!options.shuffle,
      repeat: "OFF",
      autoplay: musicSettings.current.autoplay,
    });
    const snapshot = snapshotOf(data.createPlayQueue);
    if (!snapshot.items.length) throw new Error("There’s nothing to play here yet.");
    // A track the listener named plays hidden or not; otherwise the queue begins on one that isn't.
    const first = options.startWorkId ? snapshot.items.find((item) => item.itemId === snapshot.currentItemId) ?? null : startingAt(snapshot.items, snapshot.currentItemId);
    if (!first) throw new Error("You’ve hidden every track here: pick one to play it anyway.");
    owner = viewer;
    await load(snapshot, first.itemId, 0);
    return true;
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  } finally {
    music.preparing = null;
  }
}

async function load(snapshot: QueueSnapshot, startAt: number | null, offsetMs: number): Promise<void> {
  takeOver();
  if (music.current) reportTrack(music.current, "STOPPED", music.positionMs);
  release(new Set());
  levels.clear();
  adopt(snapshot, new ServerQueue(snapshot));
  wanted = true;
  const first = startAt ?? snapshot.items[0]?.itemId;
  if (first != null) await start(first, offsetMs);
}

/**
 * The listener hid a track, or let it play again: the queue here marks it at
 * once (the server's next push says the same), so moving on passes over it.
 */
export function markHidden(trackId: string, hidden: boolean): void {
  if (!music.items.some((item) => item.track?.id === trackId && !!item.hidden !== hidden)) return;
  music.items = music.items.map((item) => (item.track?.id === trackId ? { ...item, hidden } : item));
  const current = music.current;
  if (current) music.current = music.items.find((item) => item.itemId === current.itemId) ?? current;
  replan();
}

/** Play a track, album or artist from wherever it's shown; a track plays within its album. */
export function playWork(work: { id: string; kind: string; parentId?: string | null }, options: StartOptions = {}): Promise<boolean> {
  if (work.kind === "ALBUM") return playMusic({ album: work.id }, options);
  if (work.kind === "ARTIST") return playMusic({ artist: work.id }, options);
  if (work.parentId) return playMusic({ album: work.parentId }, { ...options, startWorkId: work.id, key: options.key ?? work.id });
  return playMusic({ works: [work.id] }, options);
}

export function startRadio(radio: RadioInput, options: StartOptions = {}): Promise<boolean> {
  return playMusic({ radio }, { key: radio.seed ?? radio.value ?? radio.kind, ...options });
}

/** Pick one of the viewer's queues up where it was left, or load one another device handed this TV. */
export async function loadQueue(id: string, positionMs: number | null = null, itemId: number | null = null): Promise<boolean> {
  const viewer = sessionOwner();
  if (!viewer) return false;
  music.preparing = id;
  try {
    const data = await request(PLAY_QUEUE, { id });
    if (!data.playQueue) throw new Error("This queue is gone.");
    const snapshot = snapshotOf(data.playQueue);
    if (!snapshot.items.length) throw new Error("This queue is empty.");
    owner = viewer;
    const at = itemId != null && snapshot.items.some((item) => item.itemId === itemId) ? itemId : snapshot.currentItemId;
    await load(snapshot, at, positionMs ?? (at === snapshot.currentItemId ? snapshot.positionMs : 0));
    return true;
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  } finally {
    music.preparing = null;
  }
}

/** Put tracks next or last; with nothing queued, they start playing. */
export async function enqueue(from: MusicSource, placement: "NEXT" | "LAST"): Promise<void> {
  if (!backend) { await playMusic(from); return; }
  await change((queue) => queue.add(from, placement), placement === "NEXT" ? "Playing next" : "Added to the queue");
}

async function change(task: (queue: ServerQueue) => Promise<QueueSnapshot>, message?: string): Promise<void> {
  const queue = backend;
  if (!queue) return;
  try {
    const snapshot = await task(queue);
    if (backend === queue) apply(snapshot);
    if (message) toast(message);
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
  }
}

export const setShuffle = (on: boolean): void => void change((queue) => queue.setShuffle(on));
export const setAutoplay = (on: boolean): void => void change((queue) => queue.setAutoplay(on));
export const setDj = (dj: GuestDj | null): void => void change((queue) => queue.setDj(dj));
export const removeItems = (ids: number[]): void => void change((queue) => queue.remove(ids));
export const moveItem = (id: number, after: number | null): void => void change((queue) => queue.move(id, after));
export const clearUpcoming = (): void => void change((queue) => queue.clearUpcoming());

const REPEAT_CYCLE: Record<RepeatMode, RepeatMode> = { OFF: "ALL", ALL: "ONE", ONE: "OFF" };
export function cycleRepeat(): void {
  const repeat = REPEAT_CYCLE[music.queue?.repeat ?? "OFF"];
  void change((queue) => queue.setRepeat(repeat));
}

// ---- transport -------------------------------------------------------------------------

export function resume(): void {
  if (!music.current || !decks) return;
  takeOver();
  wanted = true;
  void decks.play().then((started) => { if (!started) void start(music.current!.itemId, music.positionMs); });
}

export function pause(): void {
  wanted = false;
  decks?.pause();
  if (music.playing) report("PAUSED");
  music.playing = false;
  updateNowPlaying();
}

export const toggle = (): void => (music.playing || (wanted && music.waiting) ? pause() : resume());

export function seek(ms: number): void {
  const current = music.current;
  if (!current || !decks) return;
  const to = Math.max(0, Math.min(ms, Math.max(0, music.durationMs - 250)));
  // Whatever was timed for the old position is timed again from the new one.
  decks.cancelAfter(current.itemId);
  planned = null;
  plannedNext = null;
  if (!decks.seek(to)) { void start(current.itemId, to); return; }
  music.positionMs = to;
  backend?.position(current.itemId, to);
  positionState(true);
}

export function next(): void {
  const current = music.current;
  const info = music.queue;
  if (!current || !info) return;
  const item = following(music.items, current.itemId, info.repeat === "ONE" ? "OFF" : info.repeat);
  if (!item) return;
  reportTrack(current, "STOPPED", music.positionMs);
  wanted = true;
  void start(item.itemId);
}

export function previous(): void {
  const current = music.current;
  const info = music.queue;
  if (!current || !info) return;
  const item = preceding(music.items, current.itemId, info.repeat);
  if (music.positionMs > RESTART_MS || !item) { seek(0); return; }
  reportTrack(current, "STOPPED", music.positionMs);
  void start(item.itemId);
}

export function playItem(itemId: number): void {
  if (music.current) reportTrack(music.current, "STOPPED", music.positionMs);
  wanted = true;
  takeOver();
  void start(itemId);
}

export function setVolume(volume: number): void {
  const value = Math.min(1, Math.max(0, volume));
  music.volume = value;
  musicSettings.update({ volume: value });
  decks?.setVolume(value * sleepGain);
}

// ---- the sleep timer -------------------------------------------------------------------

/** What the sleep timer's fade leaves of the listener's volume, 0 to 1. */
let sleepGain = 1;
const sleepTimer = new SleepTimer({
  playing: () => music.playing,
  track: () => (music.current ? { itemId: music.current.itemId, leftMs: Math.max(0, music.durationMs - music.positionMs) } : null),
  fade: (gain) => {
    if (gain === sleepGain) return;
    sleepGain = gain;
    decks?.setVolume(music.volume * gain);
  },
  expire: () => { pause(); toast("Sleep timer paused the music"); },
  changed: (sleep) => { music.sleep = sleep; },
});

/** Start a sleep timer (some minutes, or the end of this track), or stop it with null. */
export function setSleep(choice: MusicSleepChoice | null): void { sleepTimer.set(choice); }

/** End the music: its place is saved, nothing stays loaded, and the queue stays on the server to resume. */
export function stopMusic(): void {
  if (!music.current && !music.queue) return;
  sleepTimer.set(null);
  if (music.current) {
    reportTrack(music.current, "STOPPED", music.positionMs);
    backend?.position(music.current.itemId, music.positionMs);
  }
  wanted = false;
  generation++;
  decks?.stop();
  decks?.nowPlaying?.(null);
  release(new Set());
  unfollow?.();
  unfollow = null;
  backend = null;
  stopReporting();
  music.queue = null;
  music.items = [];
  music.current = null;
  music.playing = false;
  music.waiting = false;
  music.positionMs = 0;
  music.durationMs = 0;
  music.expanded = false;
  music.output = "";
  music.format = "";
  music.fading = false;
  music.waveform = null;
  waveformOf = null;
}

// ---- Connect: this TV as a receiver ---------------------------------------------------

/** What this TV says it's playing to the viewer's other devices, while music plays here. */
export function deviceState(): { workId: string; state: "PLAYING" | "PAUSED" | "BUFFERING"; positionMs: number; durationMs: number | null; queueId: string | null; queueItemId: number | null; volume: number } | null {
  const current = music.current;
  if (!current?.track) return null;
  return {
    workId: current.track.id,
    state: music.waiting && wanted ? "BUFFERING" : music.playing ? "PLAYING" : "PAUSED",
    positionMs: Math.round(music.positionMs),
    durationMs: music.durationMs ? Math.round(music.durationMs) : null,
    queueId: music.queue?.id ?? null,
    queueItemId: current.itemId,
    volume: music.volume,
  };
}

// ---- Connect: sending the queue elsewhere -------------------------------------------

/**
 * Hand this queue to `device`, which plays it from where it is here; the TV
 * then stops, its place saved. The TV has no remote's controls of its own to
 * steer the device with, so it lets go rather than follow.
 */
export async function sendQueueTo(device: string): Promise<boolean> {
  const info = music.queue;
  const current = music.current;
  if (!info?.id || !current) return false;
  const positionMs = Math.round(music.positionMs);
  try {
    // The device starts from the queue's current item, so the server has to know it first.
    await request(PLAY_QUEUE_POSITION, { id: info.id, item: current.itemId, position: positionMs });
    await request(CAST_QUEUE_TO_DEVICE, { device, queue: info.id, position: positionMs });
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  }
  stopMusic();
  return true;
}

// ---- the server's copy of the place ----------------------------------------------------

let reportTimer: ReturnType<typeof setInterval> | null = null;
let lastReport = 0;

function startReporting(): void {
  if (reportTimer) return;
  reportTimer = setInterval(() => {
    if (!music.playing || !music.current) return;
    report("PLAYING");
    backend?.position(music.current.itemId, music.positionMs);
  }, REPORT_MS);
}

function stopReporting(): void {
  if (reportTimer) clearInterval(reportTimer);
  reportTimer = null;
}

function report(state: "PLAYING" | "PAUSED"): void {
  const current = music.current;
  if (!current?.track) return;
  if (state === "PLAYING" && Date.now() - lastReport < REPORT_MS / 2) return;
  lastReport = Date.now();
  reportTrack(current, state, music.positionMs);
}

function reportTrack(item: QueueItem, state: "PLAYING" | "PAUSED" | "STOPPED", positionMs: number): void {
  const work = item.track?.id;
  if (!work || !isViewer()) return;
  request(REPORT_PROGRESS, { id: work, position: Math.max(0, Math.round(positionMs)), state }, { isCurrent: isViewer })
    .then((data) => setUserData(work, data.reportProgress), () => {});
}

// ---- the system's now playing ----------------------------------------------------------

let lastPositionState = 0;
function positionState(now = false): void {
  if (!now && Date.now() - lastPositionState < 5000) return;
  lastPositionState = Date.now();
  updateNowPlaying();
}

function updateNowPlaying(): void {
  const current = music.current;
  const track = current?.track;
  if (!decks?.nowPlaying || !track || !music.queue) return;
  const art = coverOf(track);
  decks.nowPlaying({
    title: track.title,
    artist: track.musicTrack?.artistCredit ?? "",
    album: albumTitleOf(track) || music.queue.title,
    art: art ? sized(art, 512, 512) : null,
    durationMs: music.durationMs,
    positionMs: music.positionMs,
    playing: music.playing,
    hasNext: !!following(music.items, current.itemId, music.queue.repeat === "ONE" ? "OFF" : music.queue.repeat),
    hasPrevious: true,
  });
}

/** The spectrum of what plays here, for drawing behind the equalizer; null where it can't be measured cheaply. Each one wants a `releaseSpectrum()`. */
export function spectrum(): AnalyserNode | null { return decks?.spectrum?.() ?? null; }
export function releaseSpectrum(): void { decks?.releaseSpectrum?.(); }

// The engine, for driving and measuring it headlessly from a dev build; builds leave it out.
if (__DEV__ && typeof window !== "undefined") {
  Object.assign(window, { __music: { music, decks: () => decks, playMusic, playWork, startRadio, loadQueue, seek, next, previous, pause, resume, playItem, setVolume, moveItem, removeItems, stopMusic, setSleep, sleep: () => sleepTimer.leftMs() } });
}
