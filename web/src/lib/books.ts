// SPDX-License-Identifier: AGPL-3.0-only
//
// What a book's and an audiobook's pages, cards and players share: who wrote
// and read it, where it sits in a series, and how a recording's parts line up
// into one timeline.

import { titleCase } from "$format";

export const BOOK_KINDS = ["BOOK", "AUDIO_BOOK"];
/** A work's kind as people say it: "Audiobook", not "Audio Book". */
export const kindLabel = (kind: string): string => ({ AUDIO_BOOK: "Audiobook", BOOK: "Ebook" } as Record<string, string>)[kind] ?? titleCase(kind);
export const isBook = (work: any): boolean => BOOK_KINDS.includes(work?.kind);
export const isEbook = (work: any): boolean => work?.kind === "BOOK";
export const isAudiobook = (work: any): boolean => work?.kind === "AUDIO_BOOK";

/** Formats the reader opens in the app; the rest download. */
export const READABLE = ["epub", "pdf", "cbz"];

export interface Person { personId: string; name: string }

/** The people credited in `role`, once each, in billing order. */
export function credited(credits: any[] | null | undefined, role: string): Person[] {
  const seen = new Set<string>();
  return (credits ?? []).filter((credit) => credit.role === role && !seen.has(credit.personId) && seen.add(credit.personId));
}

/** "Ann Leckie", "Ann Leckie and John Scalzi", "Ann Leckie, John Scalzi and 2 more". */
export function names(people: Person[], max = 2): string {
  if (people.length <= max) return new Intl.ListFormat("en", { type: "conjunction" }).format(people.map((person) => person.name));
  return `${people.slice(0, max).map((person) => person.name).join(", ")} and ${people.length - max} more`;
}

/** "Book 3", "Book 2.5", or "" when the series doesn't say. */
export const bookNumber = (position: string | null | undefined): string => (position ? `Book ${position}` : "");

/** "Book 3 of The Expanse", or the series alone. */
export function seriesLine(place: { position?: string | null; series: { display: string } }): string {
  return place.position ? `Book ${place.position} of ${place.series.display}` : place.series.display;
}

/** Series positions as numbers for ordering; unnumbered books go last. */
export function positionValue(position: string | null | undefined): number {
  const value = Number.parseFloat(position ?? "");
  return Number.isFinite(value) ? value : Number.POSITIVE_INFINITY;
}

/** The file format a reader or a download names: `epub`, `pdf`, `m4b`… */
export function fileFormat(file: { path?: string; container?: string | null }): string {
  const ext = file.path?.split(".").pop()?.toLowerCase();
  return ext && ext.length <= 5 ? ext : file.container?.toLowerCase() ?? "";
}

const FORMAT_LABEL: Record<string, string> = { epub: "EPUB", pdf: "PDF", mobi: "MOBI", azw3: "AZW3", azw: "AZW", cbz: "CBZ", cbr: "CBR", m4b: "M4B", m4a: "M4A", mp3: "MP3", flac: "FLAC", ogg: "Ogg", opus: "Opus" };
export const formatLabel = (format: string | null | undefined): string => (format ? FORMAT_LABEL[format.toLowerCase()] ?? format.toUpperCase() : "");

/** Whether the in-app reader opens a file of this format. */
export const readable = (format: string): boolean => READABLE.includes(format.toLowerCase());

/** An ebook's files, the ones the reader opens first. */
export function readingOrder<T extends { path?: string; container?: string | null }>(files: T[]): T[] {
  const rank = (file: T) => { const index = READABLE.indexOf(fileFormat(file)); return index < 0 ? READABLE.length : index; };
  return [...files].sort((a, b) => rank(a) - rank(b));
}

// ---- an audiobook's parts as one timeline --------------------------------------

export interface Part { id: string; index: number; url: string | null; durationMs: number; offsetMs: number }
export interface Chapter { positionMs: number; title?: string | null }

/** How long a part runs, from its probe; 0 when nobody measured it. */
export function partDuration(file: any): number {
  const ms = Number(file?.probe?.duration_ms ?? 0);
  return Number.isFinite(ms) && ms > 0 ? Math.round(ms) : 0;
}

/**
 * A recording's files in part order, each with where it starts in the whole
 * book. A part's alternate versions (the same index twice) play only once.
 */
export function timeline(files: any[]): Part[] {
  const byIndex = new Map<number, any>();
  for (const file of files) if (!byIndex.has(file.partIndex)) byIndex.set(file.partIndex, file);
  let offsetMs = 0;
  return [...byIndex.values()].sort((a, b) => a.partIndex - b.partIndex).map((file) => {
    const part = { id: file.id, index: file.partIndex, url: file.fileUrl ?? null, durationMs: partDuration(file), offsetMs };
    offsetMs += part.durationMs;
    return part;
  });
}

export const totalMs = (parts: Part[]): number => parts.reduce((sum, part) => sum + part.durationMs, 0);

/** The part holding whole-book position `ms`, and where in it. */
export function locate(parts: Part[], ms: number): { part: Part; offsetMs: number } | null {
  if (!parts.length) return null;
  const at = Math.max(0, ms);
  const part = parts.findLast((item) => item.offsetMs <= at) ?? parts[0]!;
  return { part, offsetMs: Math.min(at - part.offsetMs, Math.max(0, part.durationMs - 1)) };
}

/**
 * A recording's chapters: the edition's own, else one per part, so a book
 * split into files still has somewhere to jump to.
 */
export function chaptersOf(chapters: Chapter[] | null | undefined, parts: Part[]): Chapter[] {
  if (chapters?.length) return [...chapters].sort((a, b) => a.positionMs - b.positionMs);
  return parts.length > 1 ? parts.map((part) => ({ positionMs: part.offsetMs, title: `Part ${part.index + 1}` })) : [];
}

/** The index of the chapter playing at `ms`, or -1 before the first. */
export function chapterIndex(chapters: Chapter[], ms: number): number {
  let found = -1;
  for (let index = 0; index < chapters.length; index++) {
    if (chapters[index]!.positionMs <= ms + 250) found = index; else break;
  }
  return found;
}

/** A chapter's span: from its start to the next one's, or the book's end. */
export function chapterSpan(chapters: Chapter[], index: number, total: number): { start: number; end: number } {
  const start = chapters[index]?.positionMs ?? 0;
  const end = chapters[index + 1]?.positionMs ?? total;
  return { start, end: Math.max(start, end) };
}

export const chapterTitle = (chapter: Chapter | undefined, index: number): string => chapter?.title?.trim() || `Chapter ${index + 1}`;

/** "12 h 4 min left", "9 min left". */
export function timeLeft(ms: number): string {
  const minutes = Math.max(0, Math.round(ms / 60_000));
  const hours = Math.floor(minutes / 60);
  return hours ? `${hours} h ${minutes % 60} min left` : `${minutes} min left`;
}

/** "11 h 32 min", "48 min". */
export function length(ms: number): string {
  const minutes = Math.round(ms / 60_000);
  const hours = Math.floor(minutes / 60);
  return hours ? `${hours} h ${minutes % 60} min` : `${minutes} min`;
}

/** A book's year, month or day as written (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`), for people. */
export function bookDate(value: string | null | undefined): string {
  if (!value) return "";
  const [year = 0, month, day] = value.split("-").map(Number);
  if (!month) return String(year);
  const date = new Date(Date.UTC(year, month - 1, day || 1));
  return date.toLocaleDateString(undefined, day ? { year: "numeric", month: "long", day: "numeric", timeZone: "UTC" } : { year: "numeric", month: "long", timeZone: "UTC" });
}

/** ISBN-13 with its customary hyphen after the prefix: 978-0316129084. */
export const isbnLabel = (isbn: string): string => (isbn.length === 13 ? `${isbn.slice(0, 3)}-${isbn.slice(3)}` : isbn);

/** What marking a title done, and undoing it, is called for its kind. */
export function markWords(work: any): { done: string; undo: string; doneToast: string; undoToast: string } {
  if (work?.kind === "BOOK") return { done: "Mark as read", undo: "Mark as unread", doneToast: "Marked as read", undoToast: "Marked as unread" };
  if (work?.kind === "AUDIO_BOOK") return { done: "Mark as finished", undo: "Mark as not started", doneToast: "Marked as finished", undoToast: "Marked as not started" };
  return { done: "Mark watched", undo: "Mark unwatched", doneToast: "Marked as watched", undoToast: "Marked as unwatched" };
}

/** How far through an ebook the viewer is, 0 to 1, or null before they've opened it. */
export const readFraction = (userData: any): number | null => (userData && !userData.played && userData.bookProgress > 0 ? Math.min(1, userData.bookProgress) : null);
