// SPDX-License-Identifier: AGPL-3.0-only
//
// The web and the TV read and step a subtitle shift as the app does: every
// case in the shared fixture, which flutter/test/subtitle_timing_test.dart
// holds the app's port to.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { clampSubtitleShift, SUBTITLE_SHIFT_LIMIT_MS, SUBTITLE_STEP_MS, subtitleTiming } from "$player";

const cases = JSON.parse(readFileSync(new URL("../../../lib/subtitle-timing-cases.json", import.meta.url), "utf8")) as {
  stepMs: number; limitMs: number; clamp: [number, number][]; label: [number, string][];
};

describe("subtitle timing", () => {
  it("steps and limits as the fixture says", () => {
    expect(SUBTITLE_STEP_MS).toBe(cases.stepMs);
    expect(SUBTITLE_SHIFT_LIMIT_MS).toBe(cases.limitMs);
  });
  it.each(cases.clamp)("clamps %s to %s", (ms, to) => expect(clampSubtitleShift(ms)).toBe(to));
  it.each(cases.label)("labels %s as %s", (ms, label) => expect(subtitleTiming(ms)).toBe(label));
});
