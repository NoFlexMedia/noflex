// SPDX-License-Identifier: AGPL-3.0-only
//
// The arithmetic of a grid laid out by section and the rail that jumps
// through it (DESIGN.md, Browsing a long list): where each section's titles
// sit, which section a scroll position is in, which labels a rail has room
// for, and where a typed letter goes.

/** Where each section's first title sits among the grid's places. */
export function sectionStarts(sections: readonly { count: number }[]): number[] {
  let at = 0;
  return sections.map((section) => {
    const start = at;
    at += section.count;
    return start;
  });
}

/** The section holding place `index`: the last one starting at or before it. */
export function sectionAt(starts: readonly number[], index: number): number {
  let low = 0;
  let high = starts.length - 1;
  while (low < high) {
    const middle = (low + high + 1) >> 1;
    if (starts[middle]! <= index) low = middle; else high = middle - 1;
  }
  return Math.max(0, low);
}

/**
 * The section of the row `y` pixels into the grid, by the first title in
 * that row. `pitch` is a row with the gap under it.
 */
export function sectionAtOffset(starts: readonly number[], y: number, pitch: number, columns: number): number {
  const row = pitch > 0 ? Math.floor(Math.max(0, y) / pitch) : 0;
  return sectionAt(starts, row * columns);
}

export interface RailMark { index: number; dot: boolean }

/**
 * What a rail of `count` sections shows when each has `slot` pixels and a
 * label needs `room`: every label when they fit; otherwise every few, the
 * first and last always, with one dot standing for each run folded away
 * between two kept. A dot's index is midway along its run.
 */
export function foldLabels(count: number, slot: number, room: number): RailMark[] {
  if (count <= 0) return [];
  if (slot >= room) return Array.from({ length: count }, (_, index) => ({ index, dot: false }));
  const step = Math.ceil(room / Math.max(slot, 0.001));
  const kept: number[] = [];
  for (let index = 0; index < count; index += step) kept.push(index);
  const last = count - 1;
  if (kept[kept.length - 1] !== last) {
    // The last one kept is moved to the end when the end is too close to it.
    if (kept.length > 1 && last - kept[kept.length - 1]! < step) kept[kept.length - 1] = last;
    else kept.push(last);
  }
  const marks: RailMark[] = [];
  kept.forEach((index, i) => {
    const previous = kept[i - 1];
    if (previous !== undefined && index - previous > 1) marks.push({ index: (previous + index) / 2, dot: true });
    marks.push({ index, dot: false });
  });
  return marks;
}

// `#` sorts before the letters and `…` (other scripts) after them.
const letterRank = (key: string): number => (key === "#" ? 0 : key === "…" ? 27 : /^[A-Z]$/.test(key) ? key.charCodeAt(0) - 64 : -1);

/**
 * The section a typed key jumps to in a list by title: its letter's, or the
 * nearest after it in the list's order when it has none; a digit goes to
 * `#`. -1 for a key that names no section, or a list not by letter.
 */
export function sectionForKey(sections: readonly { key: string }[], typed: string, descending = false): number {
  const key = /^[0-9]$/.test(typed) ? "#" : typed.toUpperCase();
  const wanted = letterRank(key);
  if (wanted < 1 && key !== "#") return -1;
  const ranks = sections.map((section) => letterRank(section.key));
  if (!ranks.length || ranks.some((rank) => rank < 0)) return -1;
  const index = ranks.findIndex((rank) => (descending ? rank <= wanted : rank >= wanted));
  return index >= 0 ? index : ranks.length - 1;
}
