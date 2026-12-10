// SPDX-License-Identifier: AGPL-3.0-only
//
// The music engine: it works through the server's queue on two decks.
//
// - Tracks that hand over gaplessly (the server's plan says GAPLESS or PLAIN,
//   or sweet fades are off) and that a SourceBuffer takes play as one run
//   (`run.ts`) on one deck, so the join is sample-exact.
// - A sweet fade, or a track the run can't take, starts on the other deck on
//   the AudioContext's clock, the two crossing on equal-power curves as the
//   server planned (`fades.ts`).
// - Without Media Source Extensions every track is a whole file on alternate
//   decks, started as the last one ends: near-gapless, not sample-exact.
//
// The next tracks' sessions open, and their bytes are fetched, while the one
// before plays. Every skip, and every ten seconds, the position goes to the
// server, which is what refills a radio or autoplay and lets the guest DJ
// pick; the queue's subscription brings what they add.

import { CastQueueToDeviceStore, CreatePlayQueueStore, PlayQueueStore } from "$houdini";
import { request, writeUserData } from "$lib/graphql.js";
import { registerAudio, takeAudio } from "$lib/audioFocus.js";
import { cast } from "$lib/cast.svelte.js";
import { connect } from "$lib/connect.svelte.js";
import { sized } from "$lib/images.js";
import { albumTitle, coverOf } from "$lib/music/covers.svelte.js";
import { player } from "$lib/playback.svelte.js";
import { transport } from "$lib/transport.svelte.js";
import { attempt, toast } from "$lib/ui.svelte.js";
import { isConnectionError } from "$refresh";
import { audioOptions, formatsFor, gaplessPossible, networkOf, outputLine, type ConnectionInfo, type Delivered } from "$music/delivery";
import { maxBoostDb } from "$music/eq";
import { equalPower, handover, type TransitionPlan } from "$music/fades";
import { APPENDABLE, locate } from "$music/gapless";
import { gainLabel, inAlbumOrder, level, needsLimiter, type Level } from "$music/leveling";
import { playableUrl, prefetch, source, type Stream, type TrackFile, type Waveform } from "$lib/music/media.js";
import { following, preceding, sections, startingAt } from "$music/order";
import { Output, type Chain } from "$music/output";
import { LocalQueue, ServerQueue, snapshotOf, type QueueBackend, type QueueSnapshot } from "$lib/music/queue.js";
import { MseRun } from "$music/run";
import { SleepTimer, type MusicSleep, type MusicSleepChoice } from "$music/sleep";
import { musicSettings } from "$lib/music/settings.svelte.js";
import { probeSupport } from "$music/support";
import type { GuestDj, MusicSource, QueueInfo, QueueItem, RadioInput, RepeatMode, StartOptions } from "$lib/music/player.svelte.js";

export const music = $state<{
  queue: QueueInfo | null;
  items: QueueItem[];
  current: QueueItem | null;
  playing: boolean;
  waiting: boolean;
  positionMs: number;
  durationMs: number;
  /** Something is being lined up: the id of the work or source it's for. */
  preparing: string | null;
  /** Now playing is open. */
  expanded: boolean;
  /** The output line: what's really playing, in words. */
  output: string;
  /** A sweet fade is crossing two tracks now. */
  fading: boolean;
  volume: number;
  /** The browser holds sound back until the page is used: Play has to be pressed here. */
  blocked: boolean;
  /** The device playing this queue when it isn't this browser. */
  remote: string | null;
  /** How far into the current track is buffered here, ms. */
  bufferedMs: number;
  /** The current track's waveform, for the seek bar; null until it's read, or where there's none. */
  waveform: Waveform | null;
  /** The sleep timer, while one runs. */
  sleep: MusicSleep | null;
}>({ queue: null, items: [], current: null, playing: false, waiting: false, positionMs: 0, durationMs: 0, preparing: null, expanded: false, output: "", fading: false, volume: 1, blocked: false, remote: null, bufferedMs: 0, waveform: null, sleep: null });

/** How often the place is reported while playing; a skip or a pause reports at once. */
const REPORT_MS = 10_000;
/** How long before a track ends the next one is lined up and planned. */
const LEAD_S = 25;
/** How many tracks ahead have their sessions open and bytes fetched. */
const AHEAD = 2;
/** Back this far, Previous starts the track again rather than going back. */
const RESTART_MS = 3_000;

// ---- the decks ---------------------------------------------------------------------------

interface Deck {
  chain: Chain;
  /** A gapless run, or null for a whole file (`file`). */
  run: MseRun | null;
  file: { key: number; release: () => void } | null;
  /** Where the deck's tracks start on its element's clock, for a whole file 0. */
  starts: Map<number, number>;
}

let output: Output | null = null;
let decks: [Deck, Deck] | null = null;
let live: 0 | 1 = 0;
const deck = (): Deck => decks![live];
const spare = (): Deck => decks![live === 0 ? 1 : 0];

/** The graph, made on the first play so the AudioContext starts inside the tap that asked for it. */
function ensureOutput(): Output {
  if (output) return output;
  output = new Output();
  decks = output.decks.map((chain): Deck => ({ chain, run: null, file: null, starts: new Map() })) as [Deck, Deck];
  for (const each of decks) wire(each);
  applySettings();
  return output;
}

function wire(target: Deck): void {
  const element = target.chain.element;
  const isLive = () => decks?.[live] === target;
  element.addEventListener("timeupdate", () => { if (isLive()) tick(); });
  element.addEventListener("playing", () => { if (isLive()) { music.waiting = false; music.playing = true; music.blocked = false; updateSession(); } });
  element.addEventListener("waiting", () => { if (isLive()) music.waiting = true; });
  element.addEventListener("pause", () => {
    // Paused by the system (a headset unplugged, another app's audio): follow it.
    if (isLive() && !element.ended && wanted && !switching) { wanted = false; music.playing = false; report("PAUSED"); }
  });
  element.addEventListener("ended", () => { if (isLive()) void ended(); });
  element.addEventListener("error", () => { if (isLive() && element.error) failed(new Error(element.error.message || "The track couldn’t be played.")); });
}

function clear(target: Deck): void {
  target.run?.dispose();
  target.run = null;
  target.file?.release();
  target.file = null;
  target.starts.clear();
  const element = target.chain.element;
  element.pause();
  if (element.getAttribute("src")) {
    element.removeAttribute("src");
    element.load();
  }
  target.chain.fade.gain.cancelScheduledValues(0);
  target.chain.fade.gain.value = 1;
}

// ---- lining tracks up ---------------------------------------------------------------------

interface Lined {
  item: QueueItem;
  file: TrackFile;
  stream: Stream;
}

/** Tracks with a session open (or opening), by queue item. */
const lined = new Map<number, Promise<Lined>>();

function line(item: QueueItem): Promise<Lined> {
  let pending = lined.get(item.itemId);
  if (!pending) {
    pending = (async () => {
      const file = await source().resolve(item.track);
      const stream = await source().open(file, sessionOptions());
      return { item, file, stream };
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
    pending.then((done) => source().close(done.stream), () => {});
  }
}

/** Open the next tracks' sessions now and fetch their bytes, so their turn starts at once. */
function lineUpAhead(): void {
  const info = music.queue;
  const current = music.current;
  // A device elsewhere lines up its own.
  if (!info || !current || music.remote) return;
  const keep = new Set([current.itemId]);
  for (let step = 1; step <= AHEAD; step++) {
    const item = following(music.items, current.itemId, info.repeat === "ONE" ? "OFF" : info.repeat, step);
    if (!item?.track || keep.has(item.itemId)) continue;
    keep.add(item.itemId);
    line(item).then((done) => prefetch(done.stream), () => {});
  }
  release(keep);
}

/** Whether a run can take this delivery here. */
function appendable(stream: Stream): boolean {
  return mseWanted && APPENDABLE.has(stream.delivery.container);
}

let mseWanted = false;

function sessionOptions() {
  const settings = musicSettings.current;
  const network = networkOf((navigator as unknown as { connection?: ConnectionInfo }).connection);
  const support = probeSupport();
  mseWanted = gaplessPossible(support);
  return audioOptions(network === "cellular" ? settings.qualityCellular : settings.qualityWifi, formatsFor(support, mseWanted));
}

// ---- leveling and the output line ----------------------------------------------------------

let levels = new Map<number, Level>();

function levelOf(done: Lined): Level {
  const items = music.items;
  const at = items.findIndex((item) => item.itemId === done.item.itemId);
  const album = done.item.track?.parentId ?? null;
  const neighbours = [items[at - 1]?.track?.parentId, items[at + 1]?.track?.parentId];
  const found = level(musicSettings.current.leveling, done.file.loudness, done.file.tags, inAlbumOrder(album, neighbours, !!music.queue?.shuffle));
  levels.set(done.item.itemId, found);
  return found;
}

function applyLevel(target: Deck, done: Lined, at?: number): void {
  const found = levelOf(done);
  output?.setLevel(target.chain, found.gainDb, at);
  output?.setLimiter(needsLimiter(found, maxBoostDb(musicSettings.current.equalizer, output.sampleRate)));
}

let delivered: Delivered | null = null;

function describe(): void {
  const current = music.current;
  const found = current ? levels.get(current.itemId) : null;
  const remote = music.remote ? connect.available.find((item) => item.device.id === music.remote) : null;
  music.output = outputLine(music.remote ? null : delivered, {
    outputRate: output?.sampleRate,
    sweetFade: music.fading,
    levelDb: !music.remote && found?.by ? gainLabel(found.gainDb) : null,
    equalizer: !music.remote && musicSettings.current.equalizer.enabled,
    device: remote?.device.name ?? null,
  });
}

/** Follow the settings: the equalizer and the limiter now, quality and fades from the next track. */
export function applySettings(): void {
  const settings = musicSettings.current;
  music.volume = settings.volume;
  cast.setEqualizer(settings.equalizer);
  if (!output) return;
  output.setEqualizer(settings.equalizer);
  output.setVolume(settings.volume * sleepGain);
  const current = music.current && lined.get(music.current.itemId);
  current?.then((done) => { if (decks) applyLevel(deck(), done); describe(); }, () => {});
  describe();
}

// ---- playing -----------------------------------------------------------------------------------

/** Whether the listener wants music playing; a track still loading starts only if this still says so. */
let wanted = false;
/** Bumped by every hard start, so a slower one that lost the race stands down. */
let generation = 0;
/** A deck change under way, whose pauses aren't the listener's. */
let switching = false;
/** The track whose successor is lined up (appended to the run or handed over to), and that successor (null: the end). */
let planned: number | null = null;
let plannedNext: number | null = null;
/** A handover scheduled and not begun: its timer, and the deck it fades out. */
let pending: { timer: ReturnType<typeof setTimeout>; from: Deck } | null = null;
/** A handover begun: when the outgoing deck stops. */
let finishing: ReturnType<typeof setTimeout> | null = null;
let backend: QueueBackend | null = null;
let unfollow: (() => void) | null = null;

/** Call off a handover that hasn't begun: the outgoing track's fade goes, and the spare deck empties. */
function cancelPending(): void {
  if (!pending) return;
  clearTimeout(pending.timer);
  const gain = pending.from.chain.fade.gain;
  gain.cancelScheduledValues(0);
  gain.value = 1;
  pending = null;
  switching = true;
  clear(spare());
  switching = false;
  planned = null;
  plannedNext = null;
}

/** Call off every handover, begun or not, for a hard start. */
function cancelHandover(): void {
  cancelPending();
  if (finishing) clearTimeout(finishing);
  finishing = null;
  if (music.fading) { music.fading = false; describe(); }
}

/** Play item `key` from `offsetMs`, cutting whatever plays now. */
async function start(key: number, offsetMs = 0): Promise<void> {
  const item = music.items.find((each) => each.itemId === key);
  if (!item?.track) return;
  const out = ensureOutput();
  const token = ++generation;
  cancelHandover();
  planned = null;
  plannedNext = null;
  switching = true;
  for (const each of decks!) clear(each);
  switching = false;
  music.current = item;
  music.positionMs = offsetMs;
  music.durationMs = item.track.runtimeMs ?? 0;
  music.waiting = true;
  updateSession();
  backend?.position(key, offsetMs);
  let done: Lined;
  try {
    done = await line(item);
  } catch (cause) {
    if (token === generation) failed(cause);
    return;
  }
  if (token !== generation) return;
  showWaveform(key);
  const target = deck();
  target.chain.fade.gain.value = 1;
  const element = target.chain.element;
  if (appendable(done.stream)) {
    const run = new MseRun(element, (error) => { if (target.run === run) failed(error); });
    target.run = run;
    run.append(key, done.stream.delivery, (signal) => source().bytes(done.stream, signal), { knownS: knownSeconds(done), skip: offsetMs / 1000 });
    target.starts.set(key, 0);
  } else {
    const playable = await playableUrl(done.stream);
    if (token !== generation) { playable.release(); return; }
    target.file = { key, release: playable.release };
    target.starts.set(key, 0);
    element.src = playable.url;
  }
  if (offsetMs) startAtOnceLoaded(element, offsetMs / 1000);
  delivered = done.stream.delivery;
  applyLevel(target, done);
  describe();
  lineUpAhead();
  if (wanted) await play(element, out);
  else music.waiting = false;
}

const knownSeconds = (done: Lined): number | null => (done.file.runtimeMs ? done.file.runtimeMs / 1000 : null);

/** The track whose waveform is shown or on its way. Queues number their items afresh, so it's the item and the track. */
let waveformOf: { key: number; track: string | undefined } | null = null;

/** Read the playing track's waveform: only what's playing has one drawn, so only it's asked for. */
function showWaveform(key: number): void {
  const track = music.items.find((item) => item.itemId === key)?.track?.id;
  if (waveformOf?.key === key && waveformOf.track === track) return;
  const mine = { key, track };
  waveformOf = mine;
  music.waveform = null;
  const pending = lined.get(key);
  pending?.then((done) => source().waveform(done.file)).then((found) => { if (waveformOf === mine) music.waveform = found; }, () => {});
}

/**
 * Chrome forgets a position set on a MediaSource before its metadata is in,
 * and again one set while `loadedmetadata` is dispatched, so it's set just
 * after.
 */
function startAtOnceLoaded(element: HTMLAudioElement, seconds: number): void {
  if (element.readyState >= HTMLMediaElement.HAVE_METADATA) { element.currentTime = seconds; return; }
  element.addEventListener("loadedmetadata", () => setTimeout(() => { element.currentTime = seconds; }), { once: true });
}

async function play(element: HTMLAudioElement, out: Output): Promise<void> {
  await out.resume();
  try {
    await element.play();
    music.blocked = !out.running;
    startReporting();
  } catch {
    // Held back until the page is used: Play here starts it.
    music.playing = false;
    music.waiting = false;
    music.blocked = true;
  }
}

/** Where `deck`'s element is, as a track and an offset into it. */
function whereIs(target: Deck): { key: number; offset: number } | null {
  const time = target.chain.element.currentTime;
  if (target.run) {
    const segments = target.run.segments;
    const index = locate(segments.map((segment) => segment.placement), time);
    const segment = segments[Math.max(0, index)];
    return segment ? { key: segment.key, offset: time - segment.placement.start } : null;
  }
  return target.file ? { key: target.file.key, offset: time } : null;
}

function tick(): void {
  if (!decks || !music.current) return;
  const at = whereIs(deck());
  if (!at) return;
  if (at.key !== music.current.itemId) advance(at.key);
  music.positionMs = Math.max(0, at.offset * 1000);
  const segment = deck().run?.segments.find((each) => each.key === at.key);
  const length = segment && Number.isFinite(segment.placement.end) ? segment.placement.end - segment.placement.start : deck().file ? deck().chain.element.duration : NaN;
  if (Number.isFinite(length) && length > 0) music.durationMs = length * 1000;
  music.bufferedMs = bufferedOf(deck(), segment ? segment.placement.start : 0, music.durationMs / 1000);
  const left = music.durationMs / 1000 - at.offset;
  // The spare deck is still fading the last track out until a crossfade finishes.
  if (planned !== music.current.itemId && left < LEAD_S && !finishing) void planNext();
  positionState();
}

/** How far past the playhead `target` has buffered, as ms into the track starting at `start` and lasting `length` s. */
function bufferedOf(target: Deck, start: number, length: number): number {
  const element = target.chain.element;
  const ranges = element.buffered;
  const now = element.currentTime;
  for (let index = 0; index < ranges.length; index++) {
    if (now >= ranges.start(index) - 0.05 && now <= ranges.end(index) + 0.05) return Math.max(0, Math.min(length, ranges.end(index) - start)) * 1000;
  }
  return 0;
}

/** A gapless run moved on to its next track, or a handover landed. */
function advance(key: number): void {
  const previous = music.current;
  const item = music.items.find((each) => each.itemId === key);
  if (!item) return;
  if (previous && previous.itemId !== key) reportTrack(previous, "STOPPED", music.durationMs);
  music.current = item;
  music.positionMs = 0;
  music.bufferedMs = 0;
  music.durationMs = item.track?.runtimeMs ?? 0;
  showWaveform(key);
  const done = lined.get(key);
  done?.then((each) => { delivered = each.stream.delivery; describe(); }, () => {});
  backend?.position(key, 0);
  lastReport = Date.now();
  planned = null;
  plannedNext = null;
  updateSession();
  lineUpAhead();
}

/** Line the next track up behind this one: appended to the run, or handed over on the other deck. */
async function planNext(): Promise<void> {
  const current = music.current;
  const info = music.queue;
  if (!current || !info || !decks) return;
  planned = current.itemId;
  const next = following(music.items, current.itemId, info.repeat);
  plannedNext = next?.itemId ?? null;
  const live = deck();
  if (!next?.track) {
    live.run?.finish();
    return;
  }
  const token = generation;
  let pair: [Lined, Lined];
  try {
    pair = await Promise.all([line(current), line(next)]);
  } catch {
    // The next track can't be had: the run ends, and `ended` moves past it.
    live.run?.finish();
    return;
  }
  if (token !== generation || music.current?.itemId !== current.itemId) return;
  const [outgoing, incoming] = pair;
  const settings = musicSettings.current;
  let plan: TransitionPlan | null = null;
  if (settings.sweetFades && next.itemId !== current.itemId) {
    plan = await source().transition(outgoing.file.mediaFileId, incoming.file.mediaFileId, settings.maxOverlapMs).catch(() => null);
    if (token !== generation || music.current?.itemId !== current.itemId) return;
  }
  const run = live.run;
  if (run && (!plan || plan.mode !== "SWEET") && appendable(incoming.stream) && run.takes(incoming.stream.delivery) && next.itemId !== current.itemId) {
    const segment = run.append(next.itemId, incoming.stream.delivery, (signal) => source().bytes(incoming.stream, signal), { knownS: knownSeconds(incoming) });
    live.starts.set(next.itemId, segment.placement.start);
    // The next track's level takes over exactly at the join.
    const now = output!.now;
    const into = segment.placement.start - live.chain.element.currentTime;
    applyLevel(live, incoming, now + Math.max(0, into));
    return;
  }
  await scheduleHandover(outgoing, incoming, plan);
}

/** Start `incoming` on the spare deck as `plan` says (or as soon as `outgoing` ends). */
async function scheduleHandover(outgoing: Lined, incoming: Lined, plan: TransitionPlan | null): Promise<void> {
  const out = output!;
  const from = deck();
  const to = spare();
  const token = generation;
  const endMs = music.durationMs || (outgoing.file.runtimeMs ?? 0);
  const effective: TransitionPlan = plan && plan.mode === "SWEET"
    ? plan
    : { mode: "PLAIN", outgoingEndMs: endMs, fadeOutStartMs: endMs, incomingStartMs: 0, fadeInMs: 0, overlapMs: 0 };
  clear(to);
  const element = to.chain.element;
  const key = incoming.item.itemId;
  if (appendable(incoming.stream)) {
    const run = new MseRun(element, (error) => { if (to.run === run && decks?.[live] === to) failed(error); });
    to.run = run;
    run.append(key, incoming.stream.delivery, (signal) => source().bytes(incoming.stream, signal), { knownS: knownSeconds(incoming) });
  } else {
    const playable = await playableUrl(incoming.stream);
    to.file = { key, release: playable.release };
    element.src = playable.url;
  }
  to.starts.set(key, 0);
  if (effective.incomingStartMs) startAtOnceLoaded(element, effective.incomingStartMs / 1000);
  applyLevel(to, incoming);
  if (token !== generation) return;
  const position = from.chain.element.currentTime - (from.starts.get(outgoing.item.itemId) ?? 0);
  const steps = handover(effective, out.now, position);
  const sweet = effective.mode === "SWEET";
  const fade = to.chain.fade.gain;
  fade.cancelScheduledValues(0);
  fade.value = steps.fadeIn ? 0 : 1;
  const msUntil = (at: number) => Math.max(0, (at - out.now) * 1000);
  if (steps.fadeOut) {
    const gain = from.chain.fade.gain;
    gain.cancelScheduledValues(steps.fadeOut.at);
    gain.setValueCurveAtTime(equalPower("out", steps.fadeOut.from), steps.fadeOut.at, steps.fadeOut.duration);
  }
  const begin = (): void => {
    if (token !== generation || !pending) return;
    clearTimeout(pending.timer);
    pending = null;
    // A whole file seeks only once it can; it starts from where the plan says.
    if (Math.abs(element.currentTime - steps.incomingFrom) > 0.25) element.currentTime = steps.incomingFrom;
    if (steps.fadeIn) {
      const begin = out.now;
      fade.cancelScheduledValues(begin);
      fade.setValueCurveAtTime(equalPower("in", steps.fadeIn.from), begin, steps.fadeIn.duration);
    }
    if (sweet) { music.fading = true; describe(); }
    switching = true;
    live = live === 0 ? 1 : 0;
    switching = false;
    if (wanted) void play(element, out);
    advance(key);
    finishing = setTimeout(() => {
      finishing = null;
      if (token !== generation) return;
      switching = true;
      clear(from);
      switching = false;
      if (music.fading) { music.fading = false; describe(); }
    }, msUntil(steps.outgoingStopAt) + 50);
  };
  pending = { timer: setTimeout(begin, msUntil(steps.incomingAt)), from };
  starter = begin;
}

/** Begins the handover scheduled now, for an outgoing track that ended before its timer. */
let starter: (() => void) | null = null;

/** The live deck played to its end: the next track was never lined up behind it. */
async function ended(): Promise<void> {
  const current = music.current;
  const info = music.queue;
  if (!current || !info) return;
  // A handover still waiting begins now rather than leave a gap.
  if (pending && starter) { starter(); return; }
  const next = following(music.items, current.itemId, info.repeat);
  reportTrack(current, "STOPPED", music.durationMs);
  if (next) { await start(next.itemId); return; }
  wanted = false;
  music.playing = false;
  music.positionMs = 0;
  stopReporting();
  updateSession();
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

// ---- the queue -------------------------------------------------------------------------------------

/** Take `snapshot` as the queue, following its changes from here on. */
function adopt(snapshot: QueueSnapshot, queue: QueueBackend): void {
  unfollow?.();
  backend = queue;
  apply(snapshot);
  unfollow = queue.follow(apply);
}

/** A newer copy of the queue: from this tab's own change or another device's. */
function apply(snapshot: QueueSnapshot): void {
  music.queue = snapshot.info;
  music.items = snapshot.items;
  const current = music.current;
  if (current) {
    const still = snapshot.items.find((item) => item.itemId === current.itemId);
    if (still) music.current = still;
  }
  replan();
}

/** The queue changed: if what's lined up after the current track isn't next any more, line up again. */
function replan(): void {
  lineUpAhead();
  const current = music.current;
  const info = music.queue;
  if (!current || !info || !decks || planned !== current.itemId) return;
  const next = following(music.items, current.itemId, info.repeat)?.itemId ?? null;
  if (next === plannedNext) return;
  const run = deck().run;
  if (plannedNext != null && run?.segments.some((segment) => segment.key === plannedNext)) void run.truncateAfter(current.itemId);
  cancelPending();
  planned = null;
  plannedNext = null;
}

/** Stop the video and audiobook, and claim the lock screen. */
function takeOver(): void {
  if (player.current) transport.current?.stop();
  takeAudio("music");
}

/** Make a queue of `source` and play it here, or on the device chosen to play on. */
export async function playMusic(from: MusicSource, options: StartOptions = {}): Promise<boolean> {
  const first = Object.values(from)[0];
  const key = options.key ?? options.startWorkId ?? (typeof first === "string" ? first : "music");
  if (music.preparing) return false;
  music.preparing = key;
  // The AudioContext starts inside the tap that asked for music, before anything is awaited.
  if (!connect.target) void ensureOutput().resume();
  try {
    if (!connect.target && (await playKept(from, options, false))) return true;
    const data = await request(new CreatePlayQueueStore(), {
      source: from,
      start: options.startWorkId ?? null,
      startIndex: options.startIndex ?? null,
      shuffle: !!options.shuffle,
      repeat: "OFF",
      autoplay: musicSettings.current.autoplay,
    });
    const snapshot = snapshotOf(data.createPlayQueue);
    if (!snapshot.items.length) throw new Error("There’s nothing to play here yet.");
    if (connect.target) return await handOver(snapshot, connect.target.device.id);
    const first = chosen(snapshot, options);
    if (!first) throw new Error("You’ve hidden every track here: pick one to play it anyway.");
    await load(snapshot, new ServerQueue(snapshot), first.itemId, 0);
    return true;
  } catch (cause) {
    const message = cause instanceof Error ? cause.message : String(cause);
    // The server went away just now: what's kept here plays.
    if (isConnectionError(message) && (await playKept(from, options, true))) return true;
    toast(message, "error");
    return false;
  } finally {
    music.preparing = null;
  }
}

/**
 * While the server is away (`source().local` answers), play what of `from` is
 * on the device as a local queue. `asked` says the server was tried and
 * couldn't be reached, so having nothing here is worth saying.
 */
async function playKept(from: MusicSource, options: StartOptions, asked: boolean): Promise<boolean> {
  const kept = await source().local?.(from);
  if (!kept) return false;
  if (!kept.tracks.length) {
    if (asked) toast("None of this is downloaded, and your server can’t be reached.", "error");
    return asked;
  }
  let tracks = kept.tracks;
  let start = options.startWorkId ? Math.max(0, tracks.findIndex((track) => track.id === options.startWorkId)) : Math.min(options.startIndex ?? 0, tracks.length - 1);
  if (options.shuffle) {
    // Shuffled, the start track (or any) plays first and the rest follow in any order.
    const first = options.startWorkId ? start : Math.floor(Math.random() * tracks.length);
    tracks = [tracks[first], ...tracks.filter((_, index) => index !== first)];
    start = 0;
  }
  const queue = new LocalQueue(kept.title, tracks, start);
  if (options.shuffle) await queue.setShuffle(true);
  const first = chosen(queue.snapshot, options);
  if (!first) { toast("You’ve hidden every track here: pick one to play it anyway.", "error"); return true; }
  await load(queue.snapshot, queue, first.itemId, 0);
  return true;
}

/**
 * Where a new queue starts: the track the listener named, hidden or not, or,
 * when they named none (Play on an album, a shuffle), the first that isn't
 * hidden from there.
 */
function chosen(snapshot: QueueSnapshot, options: StartOptions): QueueItem | null {
  const named = options.startWorkId != null || options.startIndex != null;
  const current = snapshot.items.find((item) => item.itemId === snapshot.currentItemId) ?? snapshot.items[0] ?? null;
  return named ? current : startingAt(snapshot.items, current?.itemId ?? null);
}

/**
 * The listener hid a track, or let it play again: the queue here marks it at
 * once (a server queue's next push says the same), so moving on passes over
 * it from now on.
 */
export function markHidden(trackId: string, hidden: boolean): void {
  if (!music.items.some((item) => item.track?.id === trackId && !!item.hidden !== hidden)) return;
  const mark = (item: QueueItem): QueueItem => (item.track?.id === trackId ? { ...item, hidden, track: { ...item.track, userData: { ...item.track.userData, hidden } } } : item);
  music.items = music.items.map(mark);
  if (music.current) music.current = music.items.find((item) => item.itemId === music.current!.itemId) ?? music.current;
  if (backend instanceof LocalQueue) backend.markHidden(trackId, hidden);
  replan();
}

/** Play a list of tracks without asking the server for a queue: for tracks the server isn't to be asked about. */
export async function playLocal(title: string, tracks: any[], start = 0): Promise<void> {
  const queue = new LocalQueue(title, tracks, start);
  await load(queue.snapshot, queue, queue.snapshot.currentItemId, 0);
}

async function load(snapshot: QueueSnapshot, queue: QueueBackend, startAt: number | null, offsetMs: number): Promise<void> {
  takeOver();
  music.remote = null;
  if (music.current) reportTrack(music.current, "STOPPED", music.positionMs);
  release(new Set());
  levels = new Map();
  adopt(snapshot, queue);
  wanted = true;
  const first = startAt ?? snapshot.items[0]?.itemId;
  if (first != null) await start(first, offsetMs);
}

/** Play a track, album or artist from wherever it's shown. */
export function playWork(work: any, options: StartOptions = {}): Promise<boolean> {
  if (work.kind === "ALBUM") return playMusic({ album: work.id }, options);
  if (work.kind === "ARTIST") return playMusic({ artist: work.id }, options);
  // A track plays within its album, from that track.
  if (work.parentId) return playMusic({ album: work.parentId }, { ...options, startWorkId: work.id });
  return playMusic({ works: [work.id] }, options);
}

export function startRadio(radio: RadioInput, options: StartOptions = {}): Promise<boolean> {
  return playMusic({ radio }, { key: radio.seed ?? radio.value ?? radio.kind, ...options });
}

/** Pick one of the viewer's queues up where it was left, here or on another device. */
export async function resumeQueue(id: string): Promise<boolean> {
  if (music.preparing) return false;
  music.preparing = id;
  if (!connect.target) void ensureOutput().resume();
  try {
    const data = await request(new PlayQueueStore(), { id });
    if (!data.playQueue) throw new Error("This queue is gone.");
    const snapshot = snapshotOf(data.playQueue);
    if (connect.target) return await handOver(snapshot, connect.target.device.id, snapshot.positionMs);
    await load(snapshot, new ServerQueue(snapshot), snapshot.currentItemId, snapshot.positionMs);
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
  const queue = backend;
  // A local queue takes tracks only: what of an album or artist is kept here.
  if (queue instanceof LocalQueue && !("works" in from)) {
    const kept = await source().local?.(from);
    if (!kept?.tracks.length) { toast("None of this is downloaded.", "error"); return; }
    apply(queue.addTracks(kept.tracks, placement));
    toast(placement === "NEXT" ? "Playing next" : "Added to the queue");
    return;
  }
  const snapshot = await attempt(() => queue.add(from, placement), placement === "NEXT" ? "Playing next" : "Added to the queue");
  if (snapshot && backend === queue) apply(snapshot);
}

async function change(task: (queue: QueueBackend) => Promise<QueueSnapshot>, message?: string): Promise<void> {
  const queue = backend;
  if (!queue) return;
  const snapshot = await attempt(() => task(queue), message);
  if (snapshot && backend === queue) apply(snapshot);
}

export const setShuffle = (on: boolean): void => void change((queue) => queue.setShuffle(on));
export const setAutoplay = (on: boolean): void => void change((queue) => queue.setAutoplay(on));
export const setDj = (dj: GuestDj | null): void => void change((queue) => queue.setDj(dj));
export const removeItems = (ids: number[]): void => void change((queue) => queue.remove(ids));
export const moveItem = (id: number, after: number | null): void => void change((queue) => queue.move(id, after));
export const clearUpcoming = (): void => void change((queue) => queue.clearUpcoming());

/** Drop what's left of the source after the current track, keeping what the listener put on next. */
export function clearSource(): void {
  const { next, rest } = sections(music.items, music.current?.itemId ?? null);
  const unseen = (music.queue?.length ?? 0) > music.items.length;
  void change(async (queue) => {
    if (!next.length) return queue.clearUpcoming();
    if (!unseen) return queue.remove(rest.map((item) => item.itemId));
    // Past what's loaded only clearing reaches the end, so clear, then put back what was next.
    await queue.clearUpcoming();
    return queue.add({ works: next.flatMap((item) => (item.track?.id ? [item.track.id] : [])) }, "NEXT");
  });
}

const REPEAT_CYCLE: Record<RepeatMode, RepeatMode> = { OFF: "ALL", ALL: "ONE", ONE: "OFF" };
export function cycleRepeat(): void {
  const repeat = REPEAT_CYCLE[music.queue?.repeat ?? "OFF"];
  void change((queue) => queue.setRepeat(repeat));
}

// ---- transport -----------------------------------------------------------------------------------

/** On a device elsewhere, a control goes there; here it acts on the decks. */
function remoteControl(action: "PLAY" | "PAUSE" | "SEEK" | "STOP" | "NEXT" | "PREVIOUS" | "SKIP_TO" | "SET_VOLUME", extra: { positionMs?: number; item?: number; volume?: number } = {}): boolean {
  if (!music.remote) return false;
  const device = connect.available.find((item) => item.device.id === music.remote);
  if (device) void connect.control(device, action, extra.positionMs, extra.item, extra.volume);
  return true;
}

export function resume(): void {
  if (remoteControl("PLAY")) return;
  if (!music.current) return;
  takeOver();
  wanted = true;
  const out = ensureOutput();
  const element = deck().chain.element;
  if (!element.getAttribute("src") && !deck().run) { void start(music.current.itemId, music.positionMs); return; }
  void play(element, out);
  // A crossfade paused halfway carries on together.
  if (finishing && music.fading) void spare().chain.element.play().catch(() => {});
}

export function pause(): void {
  if (remoteControl("PAUSE")) return;
  wanted = false;
  if (!decks) return;
  for (const each of decks) each.chain.element.pause();
  // A handover timed for a clock that stopped would begin early.
  cancelPending();
  music.playing = false;
  report("PAUSED");
  updateSession();
}

export const toggle = (): void => (music.playing || (music.remote && remotePlaying()) ? pause() : resume());

function remotePlaying(): boolean {
  return connect.available.find((item) => item.device.id === music.remote)?.playback?.state === "PLAYING";
}

export function seek(ms: number): void {
  if (remoteControl("SEEK", { positionMs: Math.round(ms) })) return;
  const current = music.current;
  if (!current || !decks) return;
  const to = Math.max(0, Math.min(ms, Math.max(0, music.durationMs - 250)));
  const live = deck();
  // Whatever was timed for the old position is timed again from the new one.
  cancelPending();
  const start = live.starts.get(current.itemId) ?? 0;
  const time = start + to / 1000;
  if (live.run && !live.run.buffered(time)) { void startAt(current.itemId, to); return; }
  live.chain.element.currentTime = time;
  music.positionMs = to;
  backend?.position(current.itemId, to);
  positionState();
}

/** A seek past what's buffered: the track starts again there. */
function startAt(key: number, ms: number): Promise<void> {
  return start(key, ms);
}

export function next(): void {
  if (remoteControl("NEXT")) return;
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
  if (remoteControl("PREVIOUS")) return;
  const current = music.current;
  const info = music.queue;
  if (!current || !info) return;
  const item = preceding(music.items, current.itemId, info.repeat);
  if (music.positionMs > RESTART_MS || !item) { seek(0); return; }
  reportTrack(current, "STOPPED", music.positionMs);
  void start(item.itemId);
}

export function playItem(itemId: number): void {
  if (remoteControl("SKIP_TO", { item: itemId })) return;
  if (music.current) reportTrack(music.current, "STOPPED", music.positionMs);
  wanted = true;
  takeOver();
  void start(itemId);
}

/** The spectrum of what plays here, for drawing; null before anything has. Release it with `releaseSpectrum` once it isn't drawn. */
export function spectrum(): AnalyserNode | null {
  return output && !music.remote ? output.spectrum() : null;
}

export function releaseSpectrum(): void {
  output?.releaseSpectrum();
}

export function setVolume(volume: number): void {
  const value = Math.min(1, Math.max(0, volume));
  if (remoteControl("SET_VOLUME", { volume: value })) { music.volume = value; return; }
  music.volume = value;
  musicSettings.update({ volume: value });
  output?.setVolume(value * sleepGain);
}

// ---- the sleep timer ------------------------------------------------------------------------------

/** How far the sleep timer has faded the volume, on top of the listener's own. */
let sleepGain = 1;
const sleepTimer = new SleepTimer({
  playing: () => music.playing && !music.remote,
  track: () => (music.current ? { itemId: music.current.itemId, leftMs: music.durationMs - music.positionMs } : null),
  fade: (gain) => {
    if (gain === sleepGain) return;
    sleepGain = gain;
    output?.setVolume(music.volume * gain);
  },
  expire: () => { pause(); toast("The sleep timer paused the music"); },
  changed: (sleep) => { music.sleep = sleep; },
});

/** Pause after some minutes or at the end of this track, fading out first; null turns it off. */
export function setSleep(choice: MusicSleepChoice | null): void {
  sleepTimer.set(choice);
}

/** End the music: its place is saved, nothing stays loaded, and the queue stays on the server to resume. */
export async function stopMusic(): Promise<void> {
  sleepTimer.set(null);
  if (music.remote) { remoteControl("STOP"); music.remote = null; }
  if (music.current) reportTrack(music.current, "STOPPED", music.positionMs);
  wanted = false;
  generation++;
  cancelHandover();
  if (decks) for (const each of decks) clear(each);
  release(new Set());
  unfollow?.();
  unfollow = null;
  backend = null;
  stopReporting();
  waveformOf = null;
  Object.assign(music, { queue: null, items: [], current: null, playing: false, waiting: false, positionMs: 0, durationMs: 0, expanded: false, output: "", fading: false, blocked: false, bufferedMs: 0, waveform: null });
  if ("mediaSession" in navigator) {
    navigator.mediaSession.metadata = null;
    navigator.mediaSession.playbackState = "none";
  }
}

// ---- Connect: playing elsewhere ------------------------------------------------------------------

/** Hand `snapshot`'s queue to `device`, which plays it from `positionMs`; this browser follows it. */
async function handOver(snapshot: QueueSnapshot, device: string, positionMs?: number): Promise<boolean> {
  // A Cast session is reached from this browser, not through the server (`cast.svelte.ts`).
  const viaCast = connect.available.find((item) => item.device.id === device)?.via === "cast";
  const sent = viaCast
    ? await cast.castQueue(snapshot, positionMs ?? 0)
    : await attempt(() => request(new CastQueueToDeviceStore(), { device, queue: snapshot.info.id, position: positionMs ?? null }));
  if (!sent) return false;
  // The fade is this browser's; a device elsewhere keeps its own time.
  sleepTimer.set(null);
  if (music.current && !music.remote) reportTrack(music.current, "STOPPED", music.positionMs);
  generation++;
  wanted = false;
  cancelHandover();
  if (decks) for (const each of decks) clear(each);
  release(new Set());
  stopReporting();
  music.playing = false;
  music.remote = device;
  // The device elsewhere has the track; here the bar is plain.
  waveformOf = null;
  music.waveform = null;
  music.bufferedMs = 0;
  adopt(snapshot, new ServerQueue(snapshot));
  music.current = snapshot.items.find((item) => item.itemId === snapshot.currentItemId) ?? snapshot.items[0] ?? null;
  describe();
  return true;
}

/** Move what plays here to `device`, from where it is now. */
export async function moveTo(device: string): Promise<boolean> {
  const info = music.queue;
  if (!info?.id || !music.current) return false;
  backend?.position(music.current.itemId, music.positionMs);
  return handOver({ info, items: music.items, currentItemId: music.current.itemId, positionMs: music.positionMs }, device, Math.round(music.positionMs));
}

/** Bring a queue playing elsewhere back to this browser, from where it is there. */
export async function bringHere(): Promise<void> {
  const remote = music.remote;
  const info = music.queue;
  if (!remote || !info?.id) return;
  const device = connect.available.find((item) => item.device.id === remote);
  const at = device ? connect.position(device) : 0;
  const itemId = device?.playback?.queueItemId ?? music.current?.itemId ?? null;
  if (device) void connect.control(device, "STOP");
  void ensureOutput().resume();
  const queue = new ServerQueue({ info, items: music.items, currentItemId: itemId, positionMs: at });
  await load({ info, items: music.items, currentItemId: itemId, positionMs: at }, queue, itemId, at);
}

/** Keep a remote queue's current track and position in step with what its device reports. */
export function followRemote(): void {
  const remote = music.remote;
  if (!remote) return;
  const device = connect.available.find((item) => item.device.id === remote);
  const playback = device?.playback;
  if (!device?.online || !playback) return;
  const item = music.items.find((each) => each.itemId === playback.queueItemId);
  if (item && item.itemId !== music.current?.itemId) music.current = item;
  music.positionMs = connect.position(device);
  music.durationMs = playback.durationMs ?? music.durationMs;
  music.playing = playback.state === "PLAYING";
  if (playback.volume != null) music.volume = playback.volume;
}

/** What this browser says it's playing to the viewer's other devices, while music plays here. */
export function deviceState(): { workId: string; state: "PLAYING" | "PAUSED" | "BUFFERING"; positionMs: number; durationMs: number | null; queueId?: string | null; queueItemId?: number | null; volume?: number | null } | null {
  const current = music.current;
  if (!current?.track || music.remote) return null;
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

/** Load a queue another device handed this browser, and play it from `positionMs`. */
export async function loadQueue(id: string, positionMs: number | null): Promise<boolean> {
  const data = await request(new PlayQueueStore(), { id }).catch(() => null);
  if (!data?.playQueue) return false;
  const snapshot = snapshotOf(data.playQueue);
  if (!snapshot.items.length) return false;
  await load(snapshot, new ServerQueue(snapshot), snapshot.currentItemId, positionMs ?? snapshot.positionMs);
  return true;
}

// ---- the server's copy of the place ------------------------------------------------------------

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

/** The current track's progress, as every player reports it: what plays, and played counts once it's done. */
function report(state: "PLAYING" | "PAUSED"): void {
  const current = music.current;
  if (!current?.track) return;
  if (state === "PLAYING" && Date.now() - lastReport < REPORT_MS / 2) return;
  lastReport = Date.now();
  reportTrack(current, state, music.positionMs);
}

function reportTrack(item: QueueItem, state: "PLAYING" | "PAUSED" | "STOPPED", positionMs: number): void {
  const work = item.track?.id;
  if (!work) return;
  source().report(work, positionMs, state).then((userData) => {
    if (userData) writeUserData(work, userData);
  }, () => {});
}

if (typeof window !== "undefined") {
  addEventListener("pagehide", () => {
    if (!music.current || music.remote) return;
    report("PAUSED");
    backend?.position(music.current.itemId, music.positionMs);
  });
}

// ---- the lock screen and hardware keys -----------------------------------------------------------

/** What the lock screen shows, so it's set again only when that changes (an album's cover arriving, say). */
let shown = "";

function updateSession(): void {
  if (!("mediaSession" in navigator)) return;
  const session = navigator.mediaSession;
  const current = music.current;
  if (!current?.track) return;
  const track = current.track;
  const art = coverOf(track);
  const album = albumTitle(track) ?? music.queue?.title ?? "";
  const key = [current.itemId, art, album].join("|");
  if (key !== shown || !session.metadata) {
    shown = key;
    session.metadata = new MediaMetadata({
      title: track.title,
      artist: track.musicTrack?.artistCredit ?? "",
      album,
      artwork: art ? [{ src: new URL(sized(art, 512), location.origin).href, sizes: "512x512" }] : [],
    });
  }
  session.playbackState = music.playing ? "playing" : "paused";
}

let lastPositionState = 0;
function positionState(): void {
  if (!("mediaSession" in navigator) || Date.now() - lastPositionState < 1000) return;
  lastPositionState = Date.now();
  // The cover and album title come a moment after the track does.
  updateSession();
  const duration = music.durationMs / 1000;
  if (!(duration > 0)) return;
  try { navigator.mediaSession.setPositionState({ duration, position: Math.min(duration, music.positionMs / 1000), playbackRate: 1 }); } catch { /* an old browser's stricter checks */ }
}

function claimMediaSession(): void {
  if (typeof navigator === "undefined" || !("mediaSession" in navigator)) return;
  const handlers: [MediaSessionAction, MediaSessionActionHandler][] = [
    ["play", () => resume()],
    ["pause", () => pause()],
    ["stop", () => void stopMusic()],
    ["nexttrack", () => next()],
    ["previoustrack", () => previous()],
    ["seekto", (details) => seek((details.seekTime ?? 0) * 1000)],
    ["seekbackward", (details) => seek(music.positionMs - (details.seekOffset ?? 10) * 1000)],
    ["seekforward", (details) => seek(music.positionMs + (details.seekOffset ?? 10) * 1000)],
  ];
  for (const [action, handler] of handlers) {
    try { navigator.mediaSession.setActionHandler(action, (details) => { if (music.current) handler(details); }); } catch { /* not offered here */ }
  }
  shown = "";
  updateSession();
}

registerAudio("music", { pause: () => { if (wanted || music.playing) pause(); }, claim: claimMediaSession });

// The decks and graph, for checking joins and fades from a dev server's console; left out of builds.
if (import.meta.env.DEV && typeof window !== "undefined") {
  Object.assign(window, { __music: { decks: () => decks, output: () => output, live: () => live, music, settings: musicSettings, applySettings, playMusic, enqueue, seek, next, previous, pause, resume, playItem, setVolume, moveItem, removeItems } });
}
