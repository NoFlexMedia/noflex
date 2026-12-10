// SPDX-License-Identifier: AGPL-3.0-only
//
// The audiobook that's playing, as the web plays one (`web/src/lib/audiobook.svelte.ts`):
// its parts stitched into one timeline, the chapter it's in, how fast and for
// how long it plays, and the whole-book position the server keeps. A part plays
// from its file as stored, through the host's own player; one this TV can't
// play goes through a session, which transcodes it.

import { clampSpeed, extendSleepEnd, SLEEP_CHAPTERS_MAX, SPEED_DEFAULT } from "$listening";
import { chapterIndex, chapterSpan, chapterStep, chaptersOf, chapterTitle, credited, locate, names, timeline, totalMs, type Chapter, type Part } from "$lib/books.js";
import { EDITION_CHAPTERS, MEDIA_FILES, REPORT_PROGRESS, SET_PLAYBACK_SPEED, START_PLAYBACK, STOP_PLAYBACK, WORK_DETAIL } from "$lib/graphql/documents.js";
import { request } from "$lib/graphql.svelte.js";
import { host } from "$lib/host.js";
import { pickImage } from "$lib/images.js";
// playback.svelte.ts imports this module too; closePlayer is only called once both have loaded.
import { closePlayer } from "$lib/playback.svelte.js";
import { subscribe } from "$lib/live.js";
import type { VideoPlayer } from "$lib/player/types.js";
import { app, sessionOwner } from "$lib/session.svelte.js";
import { mediaUrl, playbackUrl } from "$lib/tokens.js";
import type { Edition, Work } from "$lib/types.js";
import { toast } from "$lib/ui.svelte.js";
import { setUserData } from "$lib/watch.svelte.js";
import { scheduleSyncWatchState } from "$lib/sync.svelte.js";
import { CachePolicy } from "houdini/runtime";

export interface Listening {
  work: Work;
  edition: Edition;
  editions: Edition[];
  parts: Part[];
  chapters: Chapter[];
  totalMs: number;
  authors: string;
  narrators: string;
  cover: string | null;
}

/** Pause at `endsAt`, or at the start of chapter `until` (`count` chapters from the one it was set in). */
export type Sleep = { kind: "minutes"; endsAt: number; minutes: number } | { kind: "chapters"; count: number; until: number };

class AudiobookState {
  current = $state.raw<Listening | null>(null);
  /** The work being looked up, for a busy Listen button. */
  preparing = $state<string | null>(null);
  playing = $state(false);
  waiting = $state(false);
  /** Whole-book position, ms. */
  positionMs = $state(0);
  rate = $state(SPEED_DEFAULT);
  sleep = $state.raw<Sleep | null>(null);
}

export const audiobook = new AudiobookState();

/** How often a playing book's place is saved; a pause or a stop saves at once. */
const REPORT_MS = 10_000;
/** A run of speed steps is saved once it settles. */
const SPEED_SAVE_MS = 600;

let engine: VideoPlayer | null = null;
let part: Part | null = null;
let session: string | null = null;
let generation = 0;
let reportTimer: ReturnType<typeof setInterval> | null = null;
let sleepTimer: ReturnType<typeof setInterval> | null = null;
let stopChapters: (() => void) | null = null;
let owner: (() => boolean) | null = null;
let lastReport = 0;
/**
 * Whether the listener wants the book playing. The engine's own events arrive
 * after the fact, so a pause followed at once by a seek (the sleep timer's) must
 * not read `audiobook.playing` and start it again: every load and seek plays
 * only while this says so.
 */
let wanted = false;
let speedSave: { id: string; rate: number; timer: ReturnType<typeof setTimeout> } | null = null;

const isViewer = () => app.phase === "app" && owner?.() === true;

function release(): void {
  engine?.destroy();
  engine = null;
  const ended = session;
  session = null;
  if (ended && owner) void request(STOP_PLAYBACK, { session: ended }, { isCurrent: isViewer }).catch(() => {});
}

/** Put `next` in a fresh engine at `offsetMs`, from its file or, when `viaSession`, a transcode. */
async function load(next: Part, offsetMs: number, viaSession = false): Promise<void> {
  const asked = ++generation;
  release();
  part = next;
  audiobook.waiting = true;
  let url = next.url ? mediaUrl(next.url) : null;
  let hls = false;
  // Where the stream's time zero sits in the whole book.
  let base = next.offsetMs;
  if (viaSession || !url) {
    const capabilities = await host.capabilities();
    const data = await request(START_PLAYBACK, { media: next.id, capabilities, start: Math.round(offsetMs), adaptive: false, dialogueBoost: false }, { isCurrent: isViewer });
    if (asked !== generation) { void request(STOP_PLAYBACK, { session: data.startPlaybackSession.sessionId }).catch(() => {}); return; }
    session = data.startPlaybackSession.sessionId;
    url = playbackUrl(data.startPlaybackSession.url);
    hls = data.startPlaybackSession.route !== "DIRECT";
    // A transcode starts where it was asked to; its stream time is from there.
    if (data.startPlaybackSession.route === "TRANSCODE") { base += offsetMs; offsetMs = 0; }
  }
  const created = await host.createPlayer();
  if (asked !== generation) { created.destroy(); return; }
  engine = created;
  created.on((event) => {
    if (asked !== generation) return;
    switch (event.type) {
      case "ready": created.setRate(audiobook.rate); break;
      case "playing": audiobook.playing = true; audiobook.waiting = false; break;
      case "paused": audiobook.playing = false; audiobook.waiting = false; report("PAUSED"); break;
      case "waiting": audiobook.waiting = true; break;
      case "time": tick(created, base); break;
      case "ended": void nextPart(); break;
      case "error":
        if (!viaSession) void load(next, Math.max(0, audiobook.positionMs - next.offsetMs), true).catch(failed);
        else failed();
        break;
    }
  });
  await created.load({ url, hls, startSeconds: offsetMs / 1000 });
  if (asked !== generation) return;
  created.setRate(audiobook.rate);
  // Read now, not when the load was asked for: a pause may have come since.
  if (wanted) created.play(); else created.pause();
}

function failed(): void {
  audiobook.waiting = false;
  audiobook.playing = false;
  toast("This part of the book can’t be played here", "error");
}

function tick(from: VideoPlayer, offset: number): void {
  if (from !== engine) return;
  audiobook.positionMs = offset + from.position() * 1000;
  checkSleep();
}

async function nextPart(): Promise<void> {
  const book = audiobook.current;
  if (!book || !part) return;
  const next = book.parts[book.parts.indexOf(part) + 1];
  if (!next) {
    audiobook.playing = false;
    audiobook.positionMs = book.totalMs;
    report("STOPPED");
    return;
  }
  await load(next, 0).catch(failed);
}

export interface ListenOptions { editionId?: string; positionMs?: number; fromStart?: boolean }

/** Look a book up and start it where the viewer left it, unless told where. */
export async function listen(work: Pick<Work, "id" | "title">, options: ListenOptions = {}): Promise<boolean> {
  if (audiobook.preparing) return false;
  const viewer = sessionOwner();
  if (!viewer) return false;
  audiobook.preparing = work.id;
  try {
    // The place it was left on another device, not the one this TV last read.
    const detail = await request(WORK_DETAIL, { id: work.id }, { policy: CachePolicy.NetworkOnly });
    const editions = detail.editions ?? [];
    const edition = editions.find((item) => item.id === options.editionId) ?? editions[0];
    if (!edition) throw new Error(`“${work.title}” has no recording attached yet.`);
    const media = await request(MEDIA_FILES, { edition: edition.id, bestFor: null }, { policy: CachePolicy.NetworkOnly });
    const parts = timeline(media.mediaFiles);
    if (!parts.length) throw new Error("This recording has no files on disk.");
    const book = detail.work!;
    const total = totalMs(parts) || edition.runtimeMs || 0;
    const known = book.userData;
    const start = options.positionMs ?? (options.fromStart || known?.played ? 0 : known?.positionMs ?? 0);
    // The TV has one player: a book ends whatever video holds it before it loads.
    closePlayer();
    stop();
    owner = viewer;
    audiobook.rate = clampSpeed(book.userData?.playbackSpeed ?? app.playbackPrefs.audiobookSpeed ?? SPEED_DEFAULT);
    const cover = pickImage(book.images, "poster");
    audiobook.current = {
      work: book, edition, editions, parts,
      chapters: chaptersOf(edition.chapters, parts),
      totalMs: total,
      authors: names(credited(book.credits, "Author")),
      narrators: names(credited(book.credits, "Narrator")),
      cover,
    };
    // An administrator's new chapters show while the book plays.
    stopChapters = subscribe(EDITION_CHAPTERS, { edition: edition.id }, (data) => {
      const current = audiobook.current;
      if (current?.edition.id === edition.id) audiobook.current = { ...current, chapters: chaptersOf(data.editionChapters, current.parts) };
    });
    audiobook.positionMs = Math.min(start, Math.max(0, total - 1000));
    await playFrom(audiobook.positionMs, true);
    reportTimer = setInterval(() => { if (audiobook.playing) report("PLAYING"); }, REPORT_MS);
    return true;
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  } finally {
    audiobook.preparing = null;
  }
}

async function playFrom(ms: number, play: boolean): Promise<void> {
  const book = audiobook.current;
  const spot = book && locate(book.parts, ms);
  if (!spot) return;
  wanted = play;
  audiobook.positionMs = ms;
  // A session's stream doesn't seek like the file does: it starts again where asked.
  if (engine && part?.id === spot.part.id && !session) {
    engine.seek(spot.offsetMs / 1000);
    if (play) engine.play(); else engine.pause();
    return;
  }
  await load(spot.part, spot.offsetMs, !!session).catch(failed);
}

/** End the book here: its place is saved, and nothing stays loaded. */
export function stop(): void {
  if (!audiobook.current) return;
  report("STOPPED");
  saveSpeedNow();
  wanted = false;
  generation++;
  release();
  part = null;
  stopChapters?.();
  stopChapters = null;
  if (reportTimer) clearInterval(reportTimer);
  reportTimer = null;
  setSleep(null);
  audiobook.current = null;
  audiobook.playing = false;
  audiobook.waiting = false;
}

export function toggle(): void {
  if (!engine) { void playFrom(audiobook.positionMs, true); return; }
  if (audiobook.playing || wanted) { pause(); return; }
  wanted = true;
  engine.play();
}

export function pause(): void {
  wanted = false;
  engine?.pause();
}

/** Move to whole-book position `ms`; across a part boundary the other file loads. */
export function seek(ms: number): void {
  const book = audiobook.current;
  if (!book) return;
  const to = Math.min(Math.max(0, ms), Math.max(0, book.totalMs - 250));
  void playFrom(to, wanted || !engine);
}

export const skip = (seconds: number): void => seek(audiobook.positionMs + seconds * 1000);

/** The chapter playing now, its index, and its span. */
export function currentChapter(): { index: number; title: string; start: number; end: number } {
  const book = audiobook.current;
  const chapters = book?.chapters ?? [];
  const index = chapterIndex(chapters, audiobook.positionMs);
  const span = chapterSpan(chapters, Math.max(0, index), book?.totalMs ?? 0);
  return { index, title: index >= 0 ? chapterTitle(chapters[index], index) : "", ...span };
}

/** Next (`1`) or previous (`-1`) chapter; Previous well into one starts it again. Without chapters, a skip. */
export function stepChapter(delta: 1 | -1): void {
  const to = chapterStep(audiobook.current?.chapters ?? [], audiobook.positionMs, delta);
  if (to == null) skip(delta * 30); else seek(to);
}

/** Play at `rate`, saved for this book on every device once a run of changes settles. */
export function setRate(rate: number): void {
  const value = clampSpeed(rate);
  audiobook.rate = value;
  engine?.setRate(value);
  const id = audiobook.current?.work.id;
  if (!id) return;
  if (speedSave) clearTimeout(speedSave.timer);
  speedSave = { id, rate: value, timer: setTimeout(saveSpeedNow, SPEED_SAVE_MS) };
}

function saveSpeedNow(): void {
  const pending = speedSave;
  speedSave = null;
  if (!pending) return;
  clearTimeout(pending.timer);
  if (!isViewer()) return;
  request(SET_PLAYBACK_SPEED, { id: pending.id, speed: pending.rate }, { isCurrent: isViewer })
    .then((data) => setUserData(pending.id, data.setPlaybackSpeed), () => {});
}

export type SleepChoice = { minutes: number } | { chapters: number };

/** Pause after some minutes, at the end of this chapter or the next few, or never (`null`). */
export function setSleep(choice: SleepChoice | null): void {
  if (sleepTimer) clearInterval(sleepTimer);
  sleepTimer = null;
  if (choice == null || !audiobook.current) { audiobook.sleep = null; return; }
  if ("chapters" in choice) {
    const count = Math.min(SLEEP_CHAPTERS_MAX, Math.max(1, Math.round(choice.chapters)));
    audiobook.sleep = { kind: "chapters", count, until: Math.max(0, currentChapter().index) + count };
  } else {
    audiobook.sleep = { kind: "minutes", minutes: choice.minutes, endsAt: Date.now() + choice.minutes * 60_000 };
  }
  // A paused book's timer waits with it.
  sleepTimer = setInterval(() => {
    const sleep = audiobook.sleep;
    if (sleep?.kind === "minutes" && !audiobook.playing) audiobook.sleep = { ...sleep, endsAt: sleep.endsAt + 1000 };
    checkSleep();
  }, 1000);
}

/** "+5 min", or one more chapter for a timer that ends with one. */
export function extendSleep(): void {
  const sleep = audiobook.sleep;
  if (sleep?.kind === "minutes") audiobook.sleep = { ...sleep, endsAt: extendSleepEnd(sleep.endsAt, Date.now()) };
  else if (sleep?.kind === "chapters" && sleep.count < SLEEP_CHAPTERS_MAX) audiobook.sleep = { ...sleep, count: sleep.count + 1, until: sleep.until + 1 };
}

function checkSleep(): void {
  const sleep = audiobook.sleep;
  if (!sleep) return;
  if (sleep.kind === "minutes" && Date.now() >= sleep.endsAt) {
    pause();
    setSleep(null);
    toast("Sleep timer paused the book");
  } else if (sleep.kind === "chapters" && currentChapter().index >= sleep.until) {
    // Back to the chapter's first word, so the next listen doesn't start mid-sentence.
    const start = audiobook.current?.chapters[sleep.until]?.positionMs ?? currentChapter().start;
    setSleep(null);
    pause();
    void playFrom(start, false);
    toast("Sleep timer paused the book");
  }
}

function report(state: "PLAYING" | "PAUSED" | "STOPPED"): void {
  const book = audiobook.current;
  if (!book || !isViewer()) return;
  if (state === "PLAYING" && Date.now() - lastReport < REPORT_MS / 2) return;
  lastReport = Date.now();
  const id = book.work.id;
  request(REPORT_PROGRESS, { id, position: Math.round(audiobook.positionMs), state }, { isCurrent: isViewer })
    .then((data) => {
      setUserData(id, data.reportProgress);
      if (state === "STOPPED") scheduleSyncWatchState();
    }, () => {});
}
