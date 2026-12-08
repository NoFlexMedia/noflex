// SPDX-License-Identifier: AGPL-3.0-only
//
// How fast a book plays and when the sleep timer stops it: the ranges,
// presets, steps and labels every client's selector shares. The app ports it
// (flutter/lib/features/books/listening.dart), and lib/listening-cases.json
// holds both to the same answers.

export const SPEED_MIN = 0.5;
export const SPEED_MAX = 4;
export const SPEED_STEP = 0.05;
export const SPEED_DEFAULT = 1;
export const SPEED_PRESETS: readonly number[] = [0.75, 1, 1.25, 1.5, 1.75, 2, 2.5, 3];

export const SLEEP_PRESETS: readonly number[] = [5, 10, 15, 20, 30, 45, 60, 90, 120];
export const SLEEP_MIN_MINUTES = 1;
export const SLEEP_MAX_MINUTES = 12 * 60;
/** What "+5 min" adds to a running timer, and what a phone's shake adds. */
export const SLEEP_EXTEND_MINUTES = 5;
/** The last stretch of a timer fades the book out rather than cutting it off. */
export const SLEEP_FADE_MS = 30_000;
/** "End of the next N chapters" goes up to this many. */
export const SLEEP_CHAPTERS_MAX = 10;

/** A speed on the 0.05 grid within range; anything unreadable is 1×. */
export function clampSpeed(value: number): number {
  if (!Number.isFinite(value)) return SPEED_DEFAULT;
  return hundredths(value) / 100;
}

// Speeds are worked in hundredths, so a run of 0.05 steps never drifts off the grid.
function hundredths(value: number): number {
  const snapped = Math.round(Math.round(value * 100) / 5) * 5;
  return Math.min(SPEED_MAX * 100, Math.max(SPEED_MIN * 100, snapped));
}

/** "1×", "1.5×", "1.25×". */
export function speedLabel(value: number): string {
  const h = hundredths(value);
  const whole = Math.floor(h / 100);
  const part = h % 100;
  if (part === 0) return `${whole}×`;
  return part % 10 === 0 ? `${whole}.${part / 10}×` : `${whole}.${String(part).padStart(2, "0")}×`;
}

/** How long `ms` of the book takes to hear at `speed`. */
export const atSpeed = (ms: number, speed: number): number => Math.round(Math.max(0, ms) / clampSpeed(speed));

/** "3 h 20 min left", "12 min left", with the speed when it isn't 1×: "2 h 13 min left at 1.5×". */
export function timeLeftLabel(ms: number, speed: number): string {
  const minutes = Math.round(atSpeed(ms, speed) / 60_000);
  const hours = Math.floor(minutes / 60);
  const left = hours ? `${hours} h ${minutes % 60} min left` : `${minutes} min left`;
  return clampSpeed(speed) === 1 ? left : `${left} at ${speedLabel(speed)}`;
}

/** A custom timer's length in whole minutes, from 1 to 12 hours. */
export function clampSleepMinutes(minutes: number): number {
  if (!Number.isFinite(minutes)) return SLEEP_MIN_MINUTES;
  return Math.min(SLEEP_MAX_MINUTES, Math.max(SLEEP_MIN_MINUTES, Math.round(minutes)));
}

/** "5 min", "1 h", "1 h 30 min". */
export function durationLabel(minutes: number): string {
  const total = clampSleepMinutes(minutes);
  const hours = Math.floor(total / 60);
  const rest = total % 60;
  if (!hours) return `${rest} min`;
  return rest ? `${hours} h ${rest} min` : `${hours} h`;
}

/** What's left on a running timer, to the second and rounded up so it never reads 0:00 early: "4:59", "1:02:03". */
export function countdownLabel(ms: number): string {
  const total = Math.max(0, Math.ceil(ms / 1000));
  const hours = Math.floor(total / 3600);
  const minutes = Math.floor(total / 60) % 60;
  const seconds = String(total % 60).padStart(2, "0");
  return hours ? `${hours}:${String(minutes).padStart(2, "0")}:${seconds}` : `${minutes}:${seconds}`;
}

/** A typed speed: "1.3", "1,25x", "2×"; null when it isn't one. */
export function parseSpeed(text: string): number | null {
  const value = Number(text.trim().replace(/[x×]$/i, "").trim().replace(",", "."));
  return text.trim() && Number.isFinite(value) ? clampSpeed(value) : null;
}

/** A typed timer length in minutes: "90", "1:30", "1 h 30 min", "1.5h", "45m"; null when it isn't one. */
export function parseDuration(text: string): number | null {
  const value = text.trim().toLowerCase();
  const colon = /^(\d+):([0-5]?\d)$/.exec(value);
  const units = /^(?:(\d+(?:[.,]\d+)?)\s*h(?:ours?|rs?)?)?\s*(?:(\d+)\s*(?:m|mins?|minutes?)?)?$/.exec(value);
  let minutes: number;
  if (colon) minutes = Number(colon[1]) * 60 + Number(colon[2]);
  else if (units && (units[1] || units[2])) minutes = Number((units[1] ?? "0").replace(",", ".")) * 60 + Number(units[2] ?? 0);
  else return null;
  return minutes > 0 ? clampSleepMinutes(minutes) : null;
}

/** "End of chapter", "End of 3 chapters": the one playing counts as the first. */
export const chaptersLabel = (count: number): string => (count <= 1 ? "End of chapter" : `End of ${Math.min(count, SLEEP_CHAPTERS_MAX)} chapters`);

/** "+5 min" moves a timer's end on, but never past 12 hours from now. */
export function extendSleepEnd(endsAt: number, now: number): number {
  return Math.min(Math.max(endsAt, now) + SLEEP_EXTEND_MINUTES * 60_000, now + SLEEP_MAX_MINUTES * 60_000);
}

/** The volume, 0 to 1, with `leftMs` to go: full until the fade, then down to silence. */
export const sleepVolume = (leftMs: number): number => Math.min(1, Math.max(0, leftMs / SLEEP_FADE_MS));

// ---- stepping on a remote ---------------------------------------------------------
//
// A D-pad steps a value one press at a time, and a held key repeats. Each
// stepper starts fine and coarsens the longer a key is held, and every step
// lands on a multiple of its size, so a run always ends on a round value
// (1.25×, 45 min) whatever it started from. Taps fine-tune; holding covers the
// range in a second or two; the presets reach the usual values in one press.

export interface Stepper {
  min: number;
  max: number;
  /** The grid values sit on: steps are whole multiples of it. */
  unit: number;
  /** The step after `after` repeats of a held key, in order. */
  tiers: readonly { after: number; step: number }[];
}

/** Speed's Left/Right: 0.05 a press, 0.25 once held. */
export const SPEED_STEPPER: Stepper = { min: SPEED_MIN, max: SPEED_MAX, unit: SPEED_STEP, tiers: [{ after: 0, step: 0.05 }, { after: 6, step: 0.25 }] };
/** The sleep timer's Left/Right: a minute a press, then 5, then 15 as it's held. */
export const SLEEP_FINE_STEPPER: Stepper = { min: SLEEP_MIN_MINUTES, max: SLEEP_MAX_MINUTES, unit: 1, tiers: [{ after: 0, step: 1 }, { after: 6, step: 5 }, { after: 18, step: 15 }] };
/** The sleep timer's Up/Down: a quarter hour a press, an hour once held. */
export const SLEEP_COARSE_STEPPER: Stepper = { min: SLEEP_MIN_MINUTES, max: SLEEP_MAX_MINUTES, unit: 1, tiers: [{ after: 0, step: 15 }, { after: 6, step: 60 }] };
/** "End of the next N chapters": one at a time. */
export const CHAPTERS_STEPPER: Stepper = { min: 1, max: SLEEP_CHAPTERS_MAX, unit: 1, tiers: [{ after: 0, step: 1 }] };

/** Key repeats closer together than this are dropped, so a held key moves at a pace the eye can follow. */
export const STEP_REPEAT_MS = 90;

/** The step a key held for `repeats` repeats moves by (0 for a single press). */
export function stepSize(stepper: Stepper, repeats: number): number {
  let step = stepper.tiers[0]?.step ?? stepper.unit;
  for (const tier of stepper.tiers) if (repeats >= tier.after) step = tier.step;
  return step;
}

/** `value` moved one step up (`1`) or down (`-1`): to the next multiple of the step that way, within range. */
export function nudge(stepper: Stepper, value: number, direction: 1 | -1, repeats = 0): number {
  const units = (x: number) => Math.round(x / stepper.unit);
  const at = units(value);
  const step = units(stepSize(stepper, repeats));
  const next = direction > 0 ? Math.floor(at / step) * step + step : Math.ceil(at / step) * step - step;
  const clamped = Math.min(units(stepper.max), Math.max(units(stepper.min), next));
  return Math.round(clamped * stepper.unit * 100) / 100;
}
