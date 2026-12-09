// SPDX-License-Identifier: AGPL-3.0-only
//
// Timed lyrics: which line is being sung. Pure, so the tests hold it.

export interface LyricLine { startMs: number | null; text: string }

/** The line sung at `positionMs`: the last that has started; -1 before the first. */
export function currentLine(lines: readonly LyricLine[], positionMs: number): number {
  let found = -1;
  for (let index = 0; index < lines.length; index++) {
    const start = lines[index]!.startMs;
    if (start == null) continue;
    if (start <= positionMs) found = index;
    else break;
  }
  return found;
}
