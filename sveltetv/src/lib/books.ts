// SPDX-License-Identifier: AGPL-3.0-only
//
// What an audiobook's page, card and player share, as the web reads it
// (`web/src/lib/books.ts`): who wrote and read it, where it sits in a series,
// and how a recording's parts line up into one timeline.

export interface Person { personId: string; name: string }

/** The people credited in `role`, once each, in billing order. */
export function credited(credits: readonly { personId: string; name: string; role?: string | null }[] | null | undefined, role: string): Person[] {
  const seen = new Set<string>();
  return (credits ?? []).filter((credit) => credit.role === role && !seen.has(credit.personId) && !!seen.add(credit.personId));
}

/** "Ann Leckie", "Ann Leckie and John Scalzi", "Ann Leckie, John Scalzi and 2 more". */
export function names(people: readonly Person[], max = 2): string {
  const shown = people.map((person) => person.name);
  if (shown.length > max) return `${shown.slice(0, max).join(", ")} and ${shown.length - max} more`;
  return shown.length < 2 ? shown[0] ?? "" : `${shown.slice(0, -1).join(", ")} and ${shown[shown.length - 1]}`;
}

/** "Book 3 of The Expanse", or the series alone. */
export function seriesLine(place: { position?: string | null; series: { display: string } }): string {
  return place.position ? `Book ${place.position} of ${place.series.display}` : place.series.display;
}

/** Series positions as numbers for ordering; unnumbered books go last. */
export function positionValue(position: string | null | undefined): number {
  const value = Number.parseFloat(position ?? "");
  return Number.isFinite(value) ? value : Number.POSITIVE_INFINITY;
}

// ---- a recording's parts as one timeline --------------------------------------

export interface Part { id: string; index: number; url: string | null; durationMs: number; offsetMs: number }
export interface Chapter { positionMs: number; title?: string | null }
export interface PartFile { id: string; partIndex: number; fileUrl?: string | null; probe?: unknown }

/** How long a part runs, from its probe; 0 when nobody measured it. */
export function partDuration(file: { probe?: unknown }): number {
  const ms = Number((file.probe as { duration_ms?: unknown } | null | undefined)?.duration_ms ?? 0);
  return Number.isFinite(ms) && ms > 0 ? Math.round(ms) : 0;
}

/**
 * A recording's files in part order, each with where it starts in the whole
 * book. A part's alternate versions (the same index twice) play only once.
 */
export function timeline(files: readonly PartFile[]): Part[] {
  const byIndex = new Map<number, PartFile>();
  for (const file of files) if (!byIndex.has(file.partIndex)) byIndex.set(file.partIndex, file);
  let offsetMs = 0;
  return [...byIndex.values()].sort((a, b) => a.partIndex - b.partIndex).map((file) => {
    const part = { id: file.id, index: file.partIndex, url: file.fileUrl ?? null, durationMs: partDuration(file), offsetMs };
    offsetMs += part.durationMs;
    return part;
  });
}

export const totalMs = (parts: readonly Part[]): number => parts.reduce((sum, part) => sum + part.durationMs, 0);

/** The part holding whole-book position `ms`, and where in it. */
export function locate(parts: readonly Part[], ms: number): { part: Part; offsetMs: number } | null {
  if (!parts.length) return null;
  const at = Math.max(0, ms);
  let part = parts[0]!;
  for (const item of parts) if (item.offsetMs <= at) part = item;
  return { part, offsetMs: Math.min(at - part.offsetMs, Math.max(0, part.durationMs - 1)) };
}

/**
 * A recording's chapters: the edition's own, else one per part, so a book
 * split into files still has somewhere to jump to.
 */
export function chaptersOf(chapters: readonly Chapter[] | null | undefined, parts: readonly Part[]): Chapter[] {
  if (chapters?.length) return [...chapters].sort((a, b) => a.positionMs - b.positionMs);
  return parts.length > 1 ? parts.map((part) => ({ positionMs: part.offsetMs, title: `Part ${part.index + 1}` })) : [];
}

/** The index of the chapter playing at `ms`, or -1 before the first. */
export function chapterIndex(chapters: readonly Chapter[], ms: number): number {
  let found = -1;
  for (let index = 0; index < chapters.length; index++) {
    if (chapters[index]!.positionMs <= ms + 250) found = index; else break;
  }
  return found;
}

/** A chapter's span: from its start to the next one's, or the book's end. */
export function chapterSpan(chapters: readonly Chapter[], index: number, total: number): { start: number; end: number } {
  const start = chapters[index]?.positionMs ?? 0;
  const end = chapters[index + 1]?.positionMs ?? total;
  return { start, end: Math.max(start, end) };
}

export const chapterTitle = (chapter: Chapter | undefined, index: number): string => chapter?.title?.trim() || `Chapter ${index + 1}`;

/** Back this far into a chapter, Previous starts it again rather than going to the one before. */
export const RESTART_CHAPTER_MS = 3000;

/** Where Previous (`-1`) or Next (`1`) goes from `ms`; with no chapters, null. */
export function chapterStep(chapters: readonly Chapter[], ms: number, delta: 1 | -1): number | null {
  if (!chapters.length) return null;
  const index = chapterIndex(chapters, ms);
  const start = chapters[index]?.positionMs ?? 0;
  if (delta < 0 && index >= 0 && ms - start > RESTART_CHAPTER_MS) return start;
  return chapters[Math.min(chapters.length - 1, Math.max(0, index + delta))]?.positionMs ?? 0;
}

/** "11 h 32 min", "48 min". */
export function length(ms: number): string {
  const minutes = Math.round(ms / 60_000);
  const hours = Math.floor(minutes / 60);
  return hours ? `${hours} h ${minutes % 60} min` : `${minutes} min`;
}

/** "12 h 4 min left", "9 min left". */
export const timeLeft = (ms: number): string => `${length(Math.max(0, ms))} left`;
