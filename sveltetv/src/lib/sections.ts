// SPDX-License-Identifier: AGPL-3.0-only
//
// A long grid as one list of places from the start: `workSections` says how
// many works each section holds and the `works` cursor it starts after, and a
// section's works are read from there as the viewer nears them, placeholders
// standing in until they arrive.

import type { Connection } from "$lib/types.js";

export type Section = { key: string; label: string; count: number; after?: string | null };
/** A section's works so far, read in order from its `after`. `taken` counts what the server sent, left-out works included. */
export type Part<W> = Section & { works: W[]; taken: number; next: string | null; done: boolean };
/** The place of a work that hasn't arrived, keyed apart from every work. */
export type Placeholder = { placeholder: string };

export function openSections<W>(sections: readonly Section[]): Part<W>[] {
  return sections.filter((section) => section.count > 0).map((section) => ({ ...section, works: [], taken: 0, next: null, done: false }));
}

/**
 * Hand a page read from `parts[from]`'s cursor to it, and what runs past its end to the sections
 * after it that haven't started. `shows` leaves out works the grid can't open.
 */
export function fill<W extends { id: string }>(parts: readonly Part<W>[], from: number, page: Connection<W>, shows: (work: W) => boolean): Part<W>[] {
  const next = parts.slice();
  const placed = new Set(parts.flatMap((part) => part.works.map((work) => work.id)));
  const cursor = page.pageInfo?.hasNextPage ? page.pageInfo.endCursor ?? null : null;
  let nodes = page.nodes;
  for (let at = from; at < next.length; at++) {
    const part = next[at]!;
    if (at > from && (part.taken || part.done)) break;
    const take = nodes.slice(0, part.count - part.taken);
    nodes = nodes.slice(take.length);
    // The list can change after its sections were counted: a work already placed isn't placed twice.
    const fresh = take.filter((work) => shows(work) && !placed.has(work.id));
    for (const work of fresh) placed.add(work.id);
    const taken = part.taken + take.length;
    next[at] = { ...part, works: [...part.works, ...fresh], taken, next: cursor, done: taken >= part.count || !cursor || !take.length };
    if (!nodes.length) break;
  }
  return next;
}

/** Where each section starts. A section read to its end keeps only the places it filled. */
export function startsOf(parts: readonly Part<unknown>[]): number[] {
  const starts: number[] = [];
  let at = 0;
  for (const part of parts) {
    starts.push(at);
    at += part.done ? part.works.length : part.count;
  }
  return starts;
}

/** Every section's places, a placeholder for each work still to come. */
export function layout<W>(parts: readonly Part<W>[]): (W | Placeholder)[] {
  const items: (W | Placeholder)[] = [];
  for (const part of parts) {
    items.push(...part.works);
    for (let index = part.works.length; index < (part.done ? part.works.length : part.count); index++) {
      items.push({ placeholder: `@${part.key}:${index}` });
    }
  }
  return items;
}

export function sectionAt(starts: readonly number[], index: number): number {
  let at = 0;
  while (at + 1 < starts.length && starts[at + 1]! <= index) at++;
  return at;
}
