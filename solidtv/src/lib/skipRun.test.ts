// SPDX-License-Identifier: AGPL-3.0-only
import { describe, expect, it } from "vitest";
import { SKIP_RUN_MS, skipLabel, skipRun, type SkipRun } from "$player";

describe("skipRun", () => {
  it("adds each step to the run's signed total, through zero", () => {
    let run: SkipRun | null = null;
    const shown: string[] = [];
    // Back three times, forward four, back once, a press every 300 ms.
    [-5, -5, -5, 5, 5, 5, 5, -5].forEach((step, index) => {
      run = skipRun(run, step, index * 300);
      shown.push(skipLabel(run.total));
    });
    expect(shown).toEqual(["−5", "−10", "−15", "−10", "−5", "0", "+5", "0"]);
  });

  it("starts over once the hold runs out", () => {
    const run = skipRun(null, 10, 0);
    expect(skipRun(run, 10, SKIP_RUN_MS - 1).total).toBe(20);
    expect(skipRun(run, -10, SKIP_RUN_MS).total).toBe(-10);
  });
});

describe("skipLabel", () => {
  it("shows a minute or more as m:ss", () => {
    expect(skipLabel(59)).toBe("+59");
    expect(skipLabel(60)).toBe("+1:00");
    expect(skipLabel(90)).toBe("+1:30");
    expect(skipLabel(-120)).toBe("−2:00");
  });
});
