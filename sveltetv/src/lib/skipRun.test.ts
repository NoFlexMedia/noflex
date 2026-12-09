// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createHeldSeek, createSeekBubble, SKIP_RUN_MS, skipLabel, skipRun, type SkipRun } from "$player";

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

describe("createSeekBubble", () => {
  const settleMs = 380;

  beforeEach(() => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "performance"] });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("rearms the hold and keeps the last label until settling ends", () => {
    const update = vi.fn();
    const bubble = createSeekBubble(update, () => settleMs);
    bubble.add(5);
    expect(update).toHaveBeenLastCalledWith({ phase: "holding", label: "+5" });
    vi.advanceTimersByTime(SKIP_RUN_MS - 1);
    bubble.add(5);
    expect(update).toHaveBeenLastCalledWith({ phase: "holding", label: "+10" });

    vi.advanceTimersByTime(SKIP_RUN_MS - 1);
    expect(update).toHaveBeenCalledTimes(2);
    vi.advanceTimersByTime(1);
    expect(update).toHaveBeenLastCalledWith({ phase: "settling", label: "+10" });
    vi.advanceTimersByTime(settleMs - 1);
    expect(update).toHaveBeenCalledTimes(3);
    vi.advanceTimersByTime(1);
    expect(update).toHaveBeenLastCalledWith({ phase: "idle", label: "" });
  });

  it("starts a fresh run during settling without going idle at the old deadline", () => {
    const update = vi.fn();
    const bubble = createSeekBubble(update, () => settleMs);
    bubble.add(5);
    vi.advanceTimersByTime(SKIP_RUN_MS + settleMs / 2);
    bubble.add(-5);
    expect(update).toHaveBeenLastCalledWith({ phase: "holding", label: "−5" });

    vi.advanceTimersByTime(settleMs / 2);
    expect(update).toHaveBeenCalledTimes(3);
    vi.advanceTimersByTime(SKIP_RUN_MS - settleMs / 2);
    expect(update).toHaveBeenLastCalledWith({ phase: "settling", label: "−5" });
  });

  it("goes straight to idle with reduced motion", () => {
    const update = vi.fn();
    let duration = settleMs;
    const bubble = createSeekBubble(update, () => duration);
    bubble.add(5);
    duration = 0;
    vi.advanceTimersByTime(SKIP_RUN_MS);
    expect(update.mock.calls).toEqual([
      [{ phase: "holding", label: "+5" }],
      [{ phase: "idle", label: "" }],
    ]);
  });

  it.each([
    ["holding", 0],
    ["settling", SKIP_RUN_MS],
  ] as const)("cancels the pending timer when reset while %s", (phase, elapsed) => {
    const update = vi.fn();
    const bubble = createSeekBubble(update, () => settleMs);
    bubble.add(5);
    vi.advanceTimersByTime(elapsed);
    expect(update).toHaveBeenLastCalledWith({ phase, label: "+5" });

    update.mockClear();
    bubble.reset();
    expect(update).toHaveBeenLastCalledWith({ phase: "idle", label: "" });
    vi.advanceTimersByTime(SKIP_RUN_MS + settleMs);
    expect(update).toHaveBeenCalledTimes(1);
  });
});

describe("createHeldSeek", () => {
  /** Seconds moved after holding Right for `heldMs`, the remote repeating every `every` ms after a 400 ms delay. */
  function hold(heldMs: number, every = 50, tap = 10) {
    const seek = createHeldSeek();
    let total = seek(1, false, 0, tap);
    for (let at = 400; at <= heldMs; at += every) total += seek(1, true, at, tap);
    return total;
  }

  it("moves a press by the viewer's step", () => {
    const seek = createHeldSeek();
    expect(seek(1, false, 0, 30)).toBe(30);
    expect(seek(-1, false, 900, 30)).toBe(-30);
  });

  it("stays fine for the first seconds, so a short hold lands a few minutes away", () => {
    expect(hold(1000)).toBeLessThanOrEqual(60);
    expect(hold(2000)).toBeLessThanOrEqual(120);
    expect(hold(4000)).toBeLessThanOrEqual(5 * 60);
  });

  it("speeds up the longer it's held, enough to cross a film", () => {
    expect(hold(6000)).toBeGreaterThan(10 * 60);
    expect(hold(12_000)).toBeGreaterThan(90 * 60);
  });

  it("keeps the same pace whatever the remote's repeat rate", () => {
    expect(hold(5000, 100)).toBe(hold(5000, 50));
    expect(hold(5000, 25)).toBe(hold(5000, 50));
  });

  it("starts a new hold on turning around", () => {
    const seek = createHeldSeek();
    seek(1, false, 0, 10);
    for (let at = 400; at <= 6000; at += 50) seek(1, true, at, 10);
    expect(seek(-1, true, 6050, 10)).toBe(-10);
  });
});
