// SPDX-License-Identifier: AGPL-3.0-only
//
// The web and the TV step speed and the sleep timer as the app does: every
// case in the shared fixture, which flutter/test/listening_test.dart holds the
// app's port to.

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  CHAPTERS_STEPPER, chaptersLabel, clampSleepMinutes, clampSpeed, countdownLabel, durationLabel, extendSleepEnd, nudge, parseDuration, parseSpeed, SLEEP_COARSE_STEPPER,
  SLEEP_FINE_STEPPER, SLEEP_PRESETS, sleepVolume, SPEED_PRESETS, SPEED_STEPPER, speedLabel, stepSize, timeLeftLabel, type Stepper,
} from "$listening";

type Pair<T> = [number, T][];
type Row = { stepper: string; value: number; direction: 1 | -1; repeats: number; to: number; step: number; endsAt: number; now: number };
const cases = JSON.parse(readFileSync(new URL("../../../lib/listening-cases.json", import.meta.url), "utf8")) as {
  speedPresets: number[]; sleepPresets: number[]; clampSpeed: Pair<number>; speedLabel: Pair<string>; timeLeft: [number, number, string][];
  clampSleepMinutes: Pair<number>; durationLabel: Pair<string>; countdownLabel: Pair<string>; chaptersLabel: Pair<string>; sleepVolume: Pair<number>;
  extendSleepEnd: Row[]; stepSize: Row[]; nudge: Row[]; parseSpeed: [string, number | null][]; parseDuration: [string, number | null][];
};
const steppers: Record<string, Stepper> = { speed: SPEED_STEPPER, sleepFine: SLEEP_FINE_STEPPER, sleepCoarse: SLEEP_COARSE_STEPPER, chapters: CHAPTERS_STEPPER };

describe("listening rules", () => {
  it("offers the shared presets", () => {
    expect(SPEED_PRESETS).toEqual(cases.speedPresets);
    expect(SLEEP_PRESETS).toEqual(cases.sleepPresets);
  });
  it.each(cases.clampSpeed)("clamps speed %s to %s", (value, to) => expect(clampSpeed(value)).toBe(to));
  it.each(cases.speedLabel)("labels %s as %s", (value, label) => expect(speedLabel(value)).toBe(label));
  it.each(cases.timeLeft)("%s ms at %s× reads %s", (ms, speed, label) => expect(timeLeftLabel(ms, speed)).toBe(label));
  it.each(cases.clampSleepMinutes)("clamps a timer of %s min to %s", (value, to) => expect(clampSleepMinutes(value)).toBe(to));
  it.each(cases.durationLabel)("names %s min %s", (value, label) => expect(durationLabel(value)).toBe(label));
  it.each(cases.countdownLabel)("counts %s ms down as %s", (value, label) => expect(countdownLabel(value)).toBe(label));
  it.each(cases.parseSpeed)("reads %j as %s", (text, to) => expect(parseSpeed(text)).toBe(to));
  it.each(cases.parseDuration)("reads %j as %s min", (text, to) => expect(parseDuration(text)).toBe(to));
  it.each(cases.chaptersLabel)("names %s chapters %s", (value, label) => expect(chaptersLabel(value)).toBe(label));
  it.each(cases.extendSleepEnd.map((item) => [item] as const))("extends %o", (item) => expect(extendSleepEnd(item.endsAt, item.now)).toBe(item.to));
  it.each(cases.sleepVolume)("fades to %s with %s ms left", (left, volume) => expect(sleepVolume(left)).toBe(volume));
  it.each(cases.stepSize.map((item) => [item] as const))("steps %o", (item) => expect(stepSize(steppers[item.stepper], item.repeats)).toBe(item.step));
  it.each(cases.nudge.map((item) => [item] as const))("nudges %o", (item) => expect(nudge(steppers[item.stepper], item.value, item.direction, item.repeats)).toBe(item.to));
});
