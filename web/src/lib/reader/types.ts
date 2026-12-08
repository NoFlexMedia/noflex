// SPDX-License-Identifier: AGPL-3.0-only
//
// What the reader asks of each format's engine (EPUB, PDF, comic archives):
// open at a place, turn pages, jump, search, and say where it is.

export type ReaderTheme = "dark" | "sepia" | "light";
export type ReaderFont = "original" | "serif" | "sans";

export interface ReaderSettings {
  theme: ReaderTheme;
  /** Text size, or a page's zoom, as a share of the default: 1 is 100%. */
  scale: number;
  lineHeight: number;
  /** Space around the text, from 0 (narrow) to 2 (wide). */
  margin: number;
  font: ReaderFont;
  /** Two pages side by side where the screen is wide enough. */
  spread: boolean;
}

export interface TocItem { label: string; target: string; depth: number }

export interface ReaderLocation {
  /** What the server keeps: an EPUB CFI, or `page:N` for a PDF or comic. */
  locator: string;
  /** How far through the book, 0 to 1; exactly 1 on the last page. */
  fraction: number;
  /** The chapter or section showing, where the book names one. */
  section: string;
  /** "Page 12 of 300", or how many pages are left in the chapter. */
  detail: string;
  atStart: boolean;
  atEnd: boolean;
}

export interface SearchHit { target: string; section: string; before: string; match: string; after: string }

export interface Engine {
  readonly toc: TocItem[];
  /** Whether `search` finds anything in this format. */
  readonly searchable: boolean;
  /** Draw into `host` and go to `locator`, else `fraction`, else the start. */
  start(host: HTMLElement, settings: ReaderSettings, locator: string | null, fraction: number | null): Promise<void>;
  next(): Promise<void>;
  prev(): Promise<void>;
  /** A table of contents entry's or a search hit's target. */
  goTo(target: string): Promise<void>;
  goToFraction(fraction: number): Promise<void>;
  /** Lay out again for new settings or a new size, keeping the place. */
  relayout(settings: ReaderSettings): Promise<void>;
  /** Every match of `query`, in order, until `signal` aborts. */
  search(query: string, signal: AbortSignal): AsyncGenerator<SearchHit>;
  clearSearch(): void;
  onlocation: ((location: ReaderLocation) => void) | null;
  /** A link out of the book was followed: the reader decides what to do. */
  onexternal: ((url: string) => void) | null;
  destroy(): void;
}

/** "chapter 3" from "  chapter\n 3 " */
export const squash = (text: string): string => text.replace(/\s+/g, " ").trim();

/** Up to `size` characters either side of a match, cut at a word. */
export function excerpt(text: string, at: number, length: number, size = 48): Pick<SearchHit, "before" | "match" | "after"> {
  let before = text.slice(Math.max(0, at - size), at);
  let after = text.slice(at + length, at + length + size);
  if (at - size > 0) before = "…" + before.replace(/^\S*\s/, "");
  if (at + length + size < text.length) after = after.replace(/\s\S*$/, "") + "…";
  return { before: squash(before) + (/\s$/.test(before) ? " " : ""), match: text.slice(at, at + length), after: (/^\s/.test(after) ? " " : "") + squash(after) };
}

/** Natural order for file names: page2 before page10. */
export const naturally = new Intl.Collator(undefined, { numeric: true, sensitivity: "base" }).compare;

export function pageLocator(page: number): string { return `page:${page}`; }
export function parsePage(locator: string | null): number | null {
  const match = locator?.match(/^page:(\d+)$/);
  return match ? Number(match[1]) : null;
}
