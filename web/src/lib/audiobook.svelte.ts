// SPDX-License-Identifier: AGPL-3.0-only
//
// The audiobook that's playing: its parts stitched into one timeline, the
// chapter it's in, how fast and for how long it plays, and the whole-book
// position the server keeps. A playback session covers one file, so each
// part plays from its own file URL and the next one is loaded before the
// current one ends.

import { CachePolicy, MediaFilesStore, ReportProgressStore, SetPlaybackSpeedStore, WorkDetailStore } from "$houdini";
import { clampSpeed, extendSleepEnd, SLEEP_CHAPTERS_MAX, sleepVolume, SPEED_DEFAULT } from "$listening";
import { chapterIndex, chapterSpan, chapterTitle, chaptersOf, credited, locate, names, timeline, totalMs, type Chapter, type Part } from "$lib/books.js";
import { request, writeUserData } from "$lib/graphql.js";
import { pickImage, sized } from "$lib/images.js";
import { player, startSession, stopSession } from "$lib/playback.svelte.js";
import { app } from "$lib/session.svelte.js";
import { attachStream } from "$lib/photos/stream.js";
import { registerAudio, takeAudio } from "$lib/audioFocus.js";
import { mediaUrl } from "$lib/tokens.js";
import { transport } from "$lib/transport.svelte.js";
import { toast } from "$lib/ui.svelte.js";

export interface Listening {
  work: any;
  edition: any;
  parts: Part[];
  chapters: Chapter[];
  totalMs: number;
  authors: string;
  narrators: string;
  cover: string | null;
}

/** A timer runs out at `endsAt`, or as chapter `until` begins (`count` chapters from where it was set). */
export type Sleep = { kind: "minutes"; endsAt: number; minutes: number } | { kind: "chapters"; until: number; count: number };
export type SleepChoice = { minutes: number } | { chapters: number };

export const audiobook = $state<{
  current: Listening | null;
  /** The work being looked up, for a busy Listen button. */
  preparing: string | null;
  playing: boolean;
  waiting: boolean;
  /** Whole-book position, ms. */
  positionMs: number;
  rate: number;
  expanded: boolean;
  sleep: Sleep | null;
}>({ current: null, preparing: null, playing: false, waiting: false, positionMs: 0, rate: SPEED_DEFAULT, expanded: false, sleep: null });

/** How often a playing book's place is saved; a pause or a stop saves at once. */
const REPORT_MS = 10_000;
/** Back this far, a Previous goes to the start of the chapter rather than the one before. */
const RESTART_CHAPTER_MS = 3_000;
/** A run of speed steps is saved once it settles. */
const SPEED_SAVE_MS = 600;
/** When the next part starts loading. */
const PRELOAD_MS = 60_000;

/**
 * Whether the viewer wants the book playing. A pause lands at once here, while
 * a part still loading or a seek across parts finishes later: they play only
 * if this still says so, so a pause or the sleep timer is never undone by one.
 */
let wanted = false;

// ---- the two audio elements ----------------------------------------------------

/** One element plays the current part while the other holds the next one ready. */
interface Deck { audio: HTMLAudioElement; part: Part | null; release: (() => void) | null; session: string | null; ready: Promise<void> | null }
let decks: [Deck, Deck] | null = null;
let live: 0 | 1 = 0;
let reportTimer: ReturnType<typeof setInterval> | null = null;
let sleepTimer: ReturnType<typeof setInterval> | null = null;
let lastReport = 0;

function deck(): Deck { return ensureDecks()[live]; }
function spare(): Deck { return ensureDecks()[live === 0 ? 1 : 0]; }

const isLive = (audio: HTMLAudioElement): boolean => decks?.[live].audio === audio;

function ensureDecks(): [Deck, Deck] {
  if (decks) return decks;
  const make = (): Deck => {
    const audio = new Audio();
    audio.preload = "auto";
    audio.addEventListener("timeupdate", () => { if (isLive(audio)) tick(); });
    audio.addEventListener("playing", () => { if (isLive(audio)) { audiobook.waiting = false; audiobook.playing = true; } });
    audio.addEventListener("waiting", () => { if (isLive(audio)) audiobook.waiting = true; });
    audio.addEventListener("pause", () => { if (isLive(audio) && !audio.ended) { audiobook.playing = false; report("PAUSED"); } });
    audio.addEventListener("ended", () => { if (isLive(audio)) void nextPart(); });
    audio.addEventListener("error", () => { if (isLive(audio)) void recover(); });
    return { audio, part: null, release: null, session: null, ready: null };
  };
  decks = [make(), make()];
  return decks;
}

function unload(target: Deck): void {
  target.release?.();
  target.release = null;
  target.audio.removeAttribute("src");
  target.audio.load();
  void stopSession(target.session);
  target.session = null;
  target.part = null;
  target.ready = null;
}

/** Put `part` in `target`: its file as stored, or a session's stream when `viaSession`. */
function load(target: Deck, part: Part, offsetMs: number, viaSession = false): Promise<void> {
  unload(target);
  target.part = part;
  const audio = target.audio;
  audio.playbackRate = audiobook.rate;
  audio.defaultPlaybackRate = audiobook.rate;
  target.ready = new Promise<void>((resolve, reject) => {
    const done = () => { audio.removeEventListener("loadedmetadata", done); audio.removeEventListener("error", fail); resolve(); };
    const fail = () => { audio.removeEventListener("loadedmetadata", done); audio.removeEventListener("error", fail); reject(new Error("unplayable")); };
    audio.addEventListener("loadedmetadata", done);
    audio.addEventListener("error", fail);
  });
  if (!viaSession && part.url) {
    audio.src = offsetMs > 0 ? `${mediaUrl(part.url)}#t=${offsetMs / 1000}` : mediaUrl(part.url);
  } else {
    // A format this browser can't play goes through a session, which transcodes it.
    startSession(part.id, null, 0).then((stream) => {
      if (target.part !== part) { void stopSession(stream.sessionId); return; }
      target.session = stream.sessionId;
      target.release = attachStream(audio as unknown as HTMLVideoElement, stream, (why) => toast(why, "error"), offsetMs / 1000);
    }, (cause) => toast(cause instanceof Error ? cause.message : String(cause), "error"));
  }
  return target.ready;
}

/** Seek within the live deck once it can, keeping the start a `#t` fragment may have set. */
async function settle(target: Deck, offsetMs: number): Promise<void> {
  await target.ready?.catch(() => {});
  if (Math.abs(target.audio.currentTime * 1000 - offsetMs) > 500) target.audio.currentTime = offsetMs / 1000;
}

// ---- starting and stopping -------------------------------------------------------

export interface ListenOptions { editionId?: string; positionMs?: number; fromStart?: boolean }

/** Look a book up and start it where the viewer left it, unless told where. */
export async function listen(work: any, options: ListenOptions = {}): Promise<boolean> {
  if (audiobook.preparing) return false;
  if (audiobook.current?.work.id === work.id && !options.editionId && options.positionMs == null && !options.fromStart) {
    audiobook.expanded = true;
    resume();
    return true;
  }
  audiobook.preparing = work.id;
  try {
    // The place it was left on another device, not the one this tab last read.
    const detail: any = await request(new WorkDetailStore(), { id: work.id }, { policy: CachePolicy.NetworkOnly });
    const edition = detail.editions?.find((item: any) => item.id === options.editionId) ?? detail.editions?.[0];
    if (!edition) throw new Error(`“${work.title}” has no recording attached yet.`);
    const media: any = await request(new MediaFilesStore(), { edition: edition.id, bestFor: null }, { policy: CachePolicy.NetworkOnly });
    const parts = timeline(media.mediaFiles ?? []);
    if (!parts.length) throw new Error("This recording has no files on disk.");
    const total = totalMs(parts) || edition.runtimeMs || 0;
    const book = detail.work ?? work;
    const userData = book.userData;
    const start = options.positionMs ?? (options.fromStart || userData?.played ? 0 : userData?.positionMs ?? 0);
    // Video and a book don't play over each other.
    if (player.current) transport.current?.stop();
    await stop();
    const cover = pickImage(book.images, "poster");
    audiobook.current = {
      work: book,
      edition,
      parts,
      chapters: chaptersOf(edition.chapters, parts),
      totalMs: total,
      authors: names(credited(book.credits, "Author")),
      narrators: names(credited(book.credits, "Narrator")),
      cover: cover ? sized(cover, 512) : null,
    };
    audiobook.positionMs = Math.min(start, Math.max(0, total - 1000));
    audiobook.expanded = !options.positionMs;
    applyRate(clampSpeed(userData?.playbackSpeed ?? app.playbackPrefs.audiobookSpeed ?? SPEED_DEFAULT));
    takeAudio("audiobook");
    wanted = true;
    await playFrom(audiobook.positionMs);
    return true;
  } catch (cause) {
    toast(cause instanceof Error ? cause.message : String(cause), "error");
    return false;
  } finally {
    audiobook.preparing = null;
  }
}

async function playFrom(ms: number): Promise<void> {
  const book = audiobook.current;
  const spot = book && locate(book.parts, ms);
  if (!spot) return;
  const current = deck();
  if (current.part?.id !== spot.part.id) {
    const next = spare();
    if (next.part?.id === spot.part.id) {
      current.audio.pause();
      unload(current);
      live = live === 0 ? 1 : 0;
    } else {
      void load(current, spot.part, spot.offsetMs);
    }
  }
  const target = deck();
  audiobook.positionMs = ms;
  audiobook.waiting = true;
  await settle(target, spot.offsetMs);
  if (audiobook.current !== book || target !== deck()) return;
  target.audio.playbackRate = audiobook.rate;
  if (!wanted) { audiobook.waiting = false; updateSession(); return; }
  target.audio.play().catch(() => { audiobook.playing = false; audiobook.waiting = false; });
  startReporting();
  updateSession();
}

/** End the book here: its place is saved, and nothing stays loaded. */
export async function stop(): Promise<void> {
  if (!audiobook.current) return;
  report("STOPPED");
  wanted = false;
  for (const target of ensureDecks()) { target.audio.pause(); unload(target); }
  stopReporting();
  flushSpeed();
  setSleep(null);
  audiobook.current = null;
  audiobook.playing = false;
  audiobook.waiting = false;
  audiobook.expanded = false;
  if ("mediaSession" in navigator) {
    navigator.mediaSession.metadata = null;
    navigator.mediaSession.playbackState = "none";
  }
}

export function resume(): void {
  if (!audiobook.current) return;
  // Video and a book don't play over each other.
  if (player.current) transport.current?.stop();
  takeAudio("audiobook");
  wanted = true;
  const target = deck();
  if (!target.part) { void playFrom(audiobook.positionMs); return; }
  target.audio.volume = 1;
  target.audio.play().catch(() => {});
  startReporting();
}

export function pause(): void {
  wanted = false;
  if (audiobook.current) deck().audio.pause();
}

export const toggle = (): void => (audiobook.playing ? pause() : resume());

/** Move to whole-book position `ms`; across a part boundary the other file loads. */
export function seek(ms: number): void {
  const book = audiobook.current;
  if (!book) return;
  const to = Math.min(Math.max(0, ms), Math.max(0, book.totalMs - 250));
  const spot = locate(book.parts, to);
  if (!spot) return;
  audiobook.positionMs = to;
  if (deck().part?.id === spot.part.id) {
    deck().audio.currentTime = spot.offsetMs / 1000;
    updateSession();
  } else {
    // The other part plays once loaded only if the book is meant to be playing.
    void playFrom(to);
  }
}

export const skip = (seconds: number): void => seek(audiobook.positionMs + seconds * 1000);

/** The chapter playing now, its index, and how far into it. */
export function currentChapter(): { index: number; chapter: Chapter | undefined; title: string; start: number; end: number } {
  const book = audiobook.current;
  const chapters = book?.chapters ?? [];
  const index = chapterIndex(chapters, audiobook.positionMs);
  const span = chapterSpan(chapters, Math.max(0, index), book?.totalMs ?? 0);
  return { index, chapter: chapters[index], title: index >= 0 ? chapterTitle(chapters[index], index) : "", ...(index >= 0 ? span : { start: 0, end: chapters[0]?.positionMs ?? book?.totalMs ?? 0 }) };
}

/** Next (`1`) or previous (`-1`) chapter; Previous well into one starts it again. */
export function chapterStep(delta: 1 | -1): void {
  const book = audiobook.current;
  if (!book?.chapters.length) { skip(delta * 30); return; }
  const { index, start } = currentChapter();
  if (delta < 0 && index >= 0 && audiobook.positionMs - start > RESTART_CHAPTER_MS) { seek(start); return; }
  const target = book.chapters[Math.min(book.chapters.length - 1, Math.max(0, index + delta))];
  seek(target?.positionMs ?? 0);
}

function applyRate(value: number): void {
  audiobook.rate = value;
  for (const target of ensureDecks()) { target.audio.playbackRate = value; target.audio.defaultPlaybackRate = value; }
  updateSession();
}

let speedTimer: ReturnType<typeof setTimeout> | null = null;
let unsavedSpeed: { work: string; speed: number } | null = null;

/** This book's speed, here and, once a run of steps settles, on every device the viewer uses. */
export function setRate(rate: number): void {
  const value = clampSpeed(rate);
  applyRate(value);
  const book = audiobook.current;
  if (!book) return;
  unsavedSpeed = { work: book.work.id, speed: value };
  if (speedTimer) clearTimeout(speedTimer);
  speedTimer = setTimeout(flushSpeed, SPEED_SAVE_MS);
}

function flushSpeed(): void {
  if (speedTimer) clearTimeout(speedTimer);
  speedTimer = null;
  const unsaved = unsavedSpeed;
  unsavedSpeed = null;
  if (!unsaved) return;
  request(new SetPlaybackSpeedStore(), { id: unsaved.work, speed: unsaved.speed }).then((result: any) => {
    if (result?.setPlaybackSpeed) writeUserData(unsaved.work, result.setPlaybackSpeed);
  }, () => toast("The book’s speed couldn’t be saved for your other devices", "error"));
}

/** Stop after some minutes, as `count` chapters from this one end, or never (`null`). */
export function setSleep(choice: SleepChoice | null): void {
  if (sleepTimer) clearInterval(sleepTimer);
  sleepTimer = null;
  if (decks) deck().audio.volume = 1;
  if (choice == null || !audiobook.current) { audiobook.sleep = null; return; }
  if ("minutes" in choice) {
    audiobook.sleep = { kind: "minutes", minutes: choice.minutes, endsAt: Date.now() + choice.minutes * 60_000 };
  } else {
    const count = Math.max(1, Math.min(SLEEP_CHAPTERS_MAX, choice.chapters));
    audiobook.sleep = { kind: "chapters", count, until: Math.max(0, currentChapter().index) + count };
  }
  sleepTimer = setInterval(checkSleep, 250);
}

/** "+5 min" on a timer, or one more chapter on a chapters timer. */
export function extendSleep(): void {
  const sleep = audiobook.sleep;
  if (!sleep) return;
  audiobook.sleep = sleep.kind === "minutes"
    ? { ...sleep, endsAt: extendSleepEnd(sleep.endsAt, Date.now()) }
    : { ...sleep, count: sleep.count + 1, until: sleep.until + 1 };
}

function checkSleep(): void {
  const sleep = audiobook.sleep;
  const book = audiobook.current;
  if (!sleep || !decks || !book) return;
  const audio = deck().audio;
  if (sleep.kind === "minutes") {
    // A paused book's timer waits with it.
    if (!audiobook.playing) { audiobook.sleep = { ...sleep, endsAt: sleep.endsAt + 250 }; return; }
    const left = sleep.endsAt - Date.now();
    audio.volume = sleepVolume(left);
    if (left <= 0) { pause(); setSleep(null); toast("Sleep timer paused the book"); }
    return;
  }
  const { index, start } = currentChapter();
  const last = index >= book.chapters.length - 1 && audiobook.positionMs >= book.totalMs - 1000;
  if (index >= sleep.until || last) {
    // Paused first, so the seek back to the chapter's first word doesn't set it playing again.
    pause();
    if (!last) seek(start);
    setSleep(null);
    toast("Sleep timer paused the book");
  }
}

// ---- moving through the book -----------------------------------------------------

function tick(): void {
  const book = audiobook.current;
  const current = deck();
  if (!book || !current.part) return;
  audiobook.positionMs = current.part.offsetMs + current.audio.currentTime * 1000;
  const index = book.parts.indexOf(current.part);
  const next = book.parts[index + 1];
  const left = current.part.durationMs - current.audio.currentTime * 1000;
  if (next && left < PRELOAD_MS && spare().part?.id !== next.id) void load(spare(), next, 0).catch(() => {});
  updateChapterTitle();
}

async function nextPart(): Promise<void> {
  const book = audiobook.current;
  const current = deck();
  if (!book || !current.part) return;
  const next = book.parts[book.parts.indexOf(current.part) + 1];
  if (!next) {
    audiobook.playing = false;
    audiobook.positionMs = book.totalMs;
    report("STOPPED");
    stopReporting();
    return;
  }
  await playFrom(next.offsetMs);
}

/** A file URL lasts six hours, so a long listen reads its files again once, then asks for a stream. */
let recovering = false;
async function recover(): Promise<void> {
  const book = audiobook.current;
  const failed = deck().part;
  if (!book || !failed || recovering) return;
  recovering = true;
  try {
    const at = audiobook.positionMs;
    const media: any = await request(new MediaFilesStore(), { edition: book.edition.id, bestFor: null }, { policy: CachePolicy.NetworkOnly });
    const fresh = timeline(media.mediaFiles ?? []);
    const again = fresh.find((part) => part.id === failed.id);
    const stale = again?.url !== failed.url;
    book.parts = fresh.length ? fresh : book.parts;
    const spot = locate(book.parts, at);
    if (!spot) return;
    await load(deck(), spot.part, spot.offsetMs, !stale).catch(() => {});
    await settle(deck(), spot.offsetMs);
    if (audiobook.current === book && wanted) deck().audio.play().catch(() => {});
  } catch {
    toast("This part of the book can’t be played", "error");
  } finally {
    recovering = false;
  }
}

// ---- the server's copy of the place ----------------------------------------------

function startReporting(): void {
  if (reportTimer) return;
  reportTimer = setInterval(() => { if (audiobook.playing) report("PLAYING"); }, REPORT_MS);
}

function stopReporting(): void {
  if (reportTimer) clearInterval(reportTimer);
  reportTimer = null;
}

function report(state: "PLAYING" | "PAUSED" | "STOPPED"): void {
  const book = audiobook.current;
  if (!book) return;
  const position = Math.round(audiobook.positionMs);
  if (state === "PLAYING" && Date.now() - lastReport < REPORT_MS / 2) return;
  lastReport = Date.now();
  request(new ReportProgressStore(), { id: book.work.id, position, state }).then((result: any) => {
    if (result?.reportProgress) writeUserData(book.work.id, result.reportProgress);
  }, () => {});
}

if (typeof window !== "undefined") {
  // A closed tab keeps its place.
  addEventListener("pagehide", () => { if (audiobook.current) report("PAUSED"); });
}

// ---- the lock screen and hardware keys ----------------------------------------

let shownTitle = "";
function updateChapterTitle(): void {
  const title = currentChapter().title;
  if (title !== shownTitle) updateSession();
}

function updateSession(): void {
  const book = audiobook.current;
  if (!book || !("mediaSession" in navigator)) return;
  const session = navigator.mediaSession;
  const { title, start, end } = currentChapter();
  if (title !== shownTitle || !session.metadata) {
    shownTitle = title;
    session.metadata = new MediaMetadata({
      title: title || book.work.title,
      artist: book.authors,
      album: book.work.title,
      artwork: book.cover ? [{ src: book.cover, sizes: "512x512" }] : [],
    });
  }
  session.playbackState = audiobook.playing ? "playing" : "paused";
  // The lock screen's bar is the chapter: a whole book's is too long to scrub.
  const duration = Math.max(1, (end - start) / 1000);
  try { session.setPositionState({ duration, position: Math.min(duration, Math.max(0, (audiobook.positionMs - start) / 1000)), playbackRate: audiobook.rate }); } catch { /* an old browser's stricter checks */ }
}

/** Answer the lock screen's keys; music takes them while it plays. */
function claimMediaSession(): void {
  if (typeof navigator === "undefined" || !("mediaSession" in navigator)) return;
  const handlers: [MediaSessionAction, MediaSessionActionHandler][] = [
    ["play", () => resume()],
    ["pause", () => pause()],
    ["stop", () => void stop()],
    ["seekbackward", (details) => skip(-(details.seekOffset ?? 15))],
    ["seekforward", (details) => skip(details.seekOffset ?? 30)],
    ["previoustrack", () => chapterStep(-1)],
    ["nexttrack", () => chapterStep(1)],
    ["seekto", (details) => seek(currentChapter().start + (details.seekTime ?? 0) * 1000)],
  ];
  for (const [action, handler] of handlers) {
    try { navigator.mediaSession.setActionHandler(action, (details) => { if (audiobook.current) handler(details); }); } catch { /* not offered here */ }
  }
}

claimMediaSession();
registerAudio("audiobook", { pause: () => { if (audiobook.playing || wanted) pause(); }, claim: claimMediaSession });
