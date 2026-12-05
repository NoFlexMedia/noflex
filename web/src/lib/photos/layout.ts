// SPDX-License-Identifier: AGPL-3.0-only
//
// Justified rows: each row fills the width exactly, at about the target
// height, keeping every picture's shape.

export interface Placed<T> { item: T; x: number; width: number }
export interface Row<T> { y: number; height: number; tiles: Placed<T>[] }
export interface Justified<T> { rows: Row<T>[]; height: number }

/** Very wide or tall pictures are cropped to this, so one can't swallow a row. */
const MIN_ASPECT = 0.5;
const MAX_ASPECT = 2.6;
const clampAspect = (aspect: number | null | undefined) => Math.min(MAX_ASPECT, Math.max(MIN_ASPECT, aspect || 1));

export function justify<T>(items: readonly T[], aspectOf: (item: T) => number | null | undefined, width: number, target: number, gap: number): Justified<T> {
  const rows: Row<T>[] = [];
  let y = 0;
  let row: { item: T; aspect: number }[] = [];
  let sum = 0;
  const flush = (height: number) => {
    let x = 0;
    const tiles = row.map(({ item, aspect }, index) => {
      // The last tile takes what rounding left, so the right edge is straight.
      const w = index === row.length - 1 && height !== target ? Math.max(1, width - x) : Math.round(aspect * height);
      const tile = { item, x, width: w };
      x += w + gap;
      return tile;
    });
    rows.push({ y, height, tiles });
    y += height + gap;
    row = [];
    sum = 0;
  };
  const fillOf = (count: number, aspects: number) => (width - gap * (count - 1)) / aspects;
  for (const item of items) {
    const aspect = clampAspect(aspectOf(item));
    const fill = fillOf(row.length + 1, sum + aspect);
    if (fill <= target && row.length) {
      // Break where the row comes nearest the target: before this one, a
      // little taller, or with it, a little shorter.
      const without = fillOf(row.length, sum);
      if (without - target < target - fill) {
        flush(Math.round(without));
        row.push({ item, aspect });
        sum = aspect;
        continue;
      }
    }
    row.push({ item, aspect });
    sum += aspect;
    if (fill <= target) flush(Math.round(fill));
  }
  if (row.length) flush(target);
  return { rows, height: Math.max(0, y - gap) };
}

/** A month's height before its pictures are known, from how many there are. */
export function estimateHeight(count: number, width: number, target: number, gap: number): number {
  const perRow = Math.max(1, (width + gap) / (target * 1.3 + gap));
  const rows = Math.ceil(count / perRow);
  return rows * (target + gap) - gap;
}
