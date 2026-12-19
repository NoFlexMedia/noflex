// SPDX-License-Identifier: AGPL-3.0-only

import type { Connection } from "$lib/types.js";

export type Section = { key: string; label: string; count: number; after?: string | null };
type Read = { index: number; after: string | null; first: number; reload?: number };
// A read can cross a section boundary. Each piece can be read again independently
// from either the page cursor or the next section's own cursor.
type Piece<W> = { after: string | null; first: number; size: number; works?: W[] };
export type Part<W> = Section & { pieces: Piece<W>[]; size: number; taken: number; next: string | null; done: boolean };

export const PAGE = 48;
const MOST = 200; // The server's cap on works(first:).

export function openSections<W>(sections: readonly Section[]): Part<W>[] {
  const nonempty = sections.filter((section) => section.count > 0);
  // Orders without sections grow as we read them, with no reserved places beyond the last page.
  if (!nonempty.length) nonempty.push({ key: "", label: "", count: Infinity });
  return nonempty.map((section) => ({ ...section, pieces: [], size: 0, taken: 0, next: section.after ?? null, done: false }));
}

function length(part: Part<unknown>) {
  return part.done || part.count === Infinity ? part.size : part.count;
}

/** Where each section starts. A section read to its end keeps only the places it filled. */
export function startsOf(parts: readonly Part<unknown>[]): number[] {
  let at = 0;
  return parts.map((part) => {
    const start = at;
    at += length(part);
    return start;
  });
}

export function sectionAt(starts: readonly number[], index: number): number {
  let at = 0;
  while (at + 1 < starts.length && starts[at + 1]! <= index) at++;
  return at;
}

/** Cover the grid's two visible rows and two buffer rows, with two more rows of lead on each side. */
export function needed(parts: readonly Part<unknown>[], want: number, columns: number): Read | undefined {
  const row = Math.floor(want / columns);
  const low = (row - 4) * columns;
  const high = (row + 6) * columns;
  const starts = startsOf(parts);
  const at = sectionAt(starts, want);
  const indices = [...parts.keys()];
  // Prefer the focused section and those below it over filling the buffer above a jump.
  for (const index of [...indices.slice(at), ...indices.slice(0, at).reverse()]) {
    const part = parts[index]!;
    let start = starts[index]!;
    if (start >= high || start + part.count <= low) continue;
    const missing = Math.min(high - start, part.count) - part.size;
    if (!part.done && missing > 0) return { index, after: part.next, first: Math.min(MOST, Math.max(PAGE, missing)) };
    for (const [reload, piece] of part.pieces.entries()) {
      if (start >= high) break;
      start += piece.size;
      if (start > low && piece.size && !piece.works) return { index, after: piece.after, first: piece.first, reload };
    }
  }
}

/** Retain cursors and filtered lengths outside the browsing window, not the cards and their artwork URLs. */
export function fill<W extends { id: string }>(parts: readonly Part<W>[], read: Read, page: Connection<W>, shows: (work: W) => boolean, want: number): Part<W>[] {
  const next = parts.slice();
  const placed = new Set<string>();
  for (const part of parts) {
    for (const piece of part.pieces) {
      for (const work of piece.works ?? []) placed.add(work.id);
    }
  }
  // The list can change after its sections were counted. Never mount the same card twice.
  function fresh(work: W) {
    if (!shows(work) || placed.has(work.id)) return false;
    placed.add(work.id);
    return true;
  }
  if (read.reload !== undefined) {
    const part = parts[read.index]!;
    const pieces = part.pieces.slice();
    const old = pieces[read.reload]!;
    const works = page.nodes.slice(0, old.first).filter(fresh);
    pieces[read.reload] = { ...old, works, size: works.length };
    next[read.index] = { ...part, pieces, size: part.size - old.size + works.length };
  } else {
    const cursor = page.pageInfo?.hasNextPage ? page.pageInfo.endCursor ?? null : null;
    let nodes = page.nodes;
    for (let at = read.index; at < next.length; at++) {
      const part = next[at]!;
      if (at > read.index && (part.taken || part.done)) break;
      const take = nodes.slice(0, part.count - part.taken);
      nodes = nodes.slice(take.length);
      const works = take.filter(fresh);
      const pieces = works.length ? [...part.pieces, { after: part.next, first: take.length, size: works.length, works }] : part.pieces;
      const taken = part.taken + take.length;
      const done = taken >= part.count || !cursor || cursor === read.after || !take.length;
      next[at] = { ...part, pieces, size: part.size + works.length, taken, next: cursor, done };
      if (!nodes.length) break;
    }
  }
  let start = 0;
  return next.map((part) => {
    let offset = start;
    start += length(part);
    const pieces = part.pieces.map((piece) => {
      const before = offset;
      offset += piece.size;
      if (!piece.works || (offset > want - 2 * PAGE && before < want + 2 * PAGE)) return piece;
      return { ...piece, works: undefined };
    });
    return { ...part, pieces };
  });
}

/** Holes render as placeholders. VirtualGrid indexes keys with Array.map, which skips holes. */
export function layout<W>(parts: readonly Part<W>[]): (W | undefined)[] {
  const items: (W | undefined)[] = [];
  for (const part of parts) {
    let offset = items.length;
    items.length += length(part);
    for (const piece of part.pieces) {
      piece.works?.forEach((work, index) => { items[offset + index] = work; });
      offset += piece.size;
    }
  }
  return items;
}
