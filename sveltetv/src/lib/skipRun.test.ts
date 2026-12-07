// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createSeekBubble, SKIP_RUN_MS, skipLabel, skipRun, type SkipRun } from "$player";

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
