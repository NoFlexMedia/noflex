// SPDX-License-Identifier: AGPL-3.0-only
//
// How fast a book plays and when the sleep timer stops it: a port of
// lib/ts/listening.ts, which the web and the TV share. Both are tested against
// lib/listening-cases.json, so change a rule in the fixture and both ports.

import 'dart:math' as math;

const speedMin = 0.5;
const speedMax = 4.0;
const speedStep = 0.05;
const speedDefault = 1.0;
const speedPresets = [0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

const sleepPresets = [5, 10, 15, 20, 30, 45, 60, 90, 120];
const sleepMinMinutes = 1;
const sleepMaxMinutes = 12 * 60;

/// What "+5 min" adds to a running timer, and what a phone's shake adds.
const sleepExtendMinutes = 5;

/// The last stretch of a timer fades the book out rather than cutting it off.
const sleepFadeMs = 30000;

/// "End of the next N chapters" goes up to this many.
const sleepChaptersMax = 10;

/// A speed on the 0.05 grid within range; anything unreadable is 1×.
double clampSpeed(double value) {
  if (!value.isFinite) return speedDefault;
  return _hundredths(value) / 100;
}

// Speeds are worked in hundredths, so a run of 0.05 steps never drifts off
// the grid.
int _hundredths(double value) {
  final snapped = _round((value * 100).roundToDouble() / 5) * 5;
  return snapped.clamp((speedMin * 100).round(), (speedMax * 100).round());
}

/// JavaScript's Math.round (halves go up), so both ports agree on a tie.
int _round(double value) => (value + 0.5).floor();

/// "1×", "1.5×", "1.25×".
String speedLabel(double value) {
  final h = _hundredths(value);
  final whole = h ~/ 100;
  final part = h % 100;
  if (part == 0) return '$whole×';
  return part % 10 == 0
      ? '$whole.${part ~/ 10}×'
      : '$whole.${part.toString().padLeft(2, '0')}×';
}

/// How long [ms] of the book takes to hear at [speed].
int atSpeed(int ms, double speed) =>
    _round(math.max(0, ms) / clampSpeed(speed));

/// "3 h 20 min left", with the speed when it isn't 1×:
/// "2 h 13 min left at 1.5×".
String timeLeftLabel(int ms, double speed) {
  final minutes = _round(atSpeed(ms, speed) / 60000);
  final hours = minutes ~/ 60;
  final left = hours > 0
      ? '$hours h ${minutes % 60} min left'
      : '$minutes min left';
  return clampSpeed(speed) == 1 ? left : '$left at ${speedLabel(speed)}';
}

/// A custom timer's length in whole minutes, from 1 to 12 hours.
int clampSleepMinutes(num minutes) {
  if (!minutes.isFinite) return sleepMinMinutes;
  return _round(minutes.toDouble()).clamp(sleepMinMinutes, sleepMaxMinutes);
}

/// "5 min", "1 h", "1 h 30 min".
String durationLabel(num minutes) {
  final total = clampSleepMinutes(minutes);
  final hours = total ~/ 60;
  final rest = total % 60;
  if (hours == 0) return '$rest min';
  return rest > 0 ? '$hours h $rest min' : '$hours h';
}

/// What's left on a running timer, to the second and rounded up so it never
/// reads 0:00 early: "4:59", "1:02:03".
String countdownLabel(int ms) {
  final total = math.max(0, (ms / 1000).ceil());
  final hours = total ~/ 3600;
  final minutes = (total ~/ 60) % 60;
  final seconds = (total % 60).toString().padLeft(2, '0');
  return hours > 0
      ? '$hours:${minutes.toString().padLeft(2, '0')}:$seconds'
      : '$minutes:$seconds';
}

/// A typed speed: "1.3", "1,25x", "2×"; null when it isn't one.
double? parseSpeed(String text) {
  final trimmed = text.trim();
  final number = trimmed
      .replaceFirst(RegExp(r'[x×]$', caseSensitive: false), '')
      .trim()
      .replaceFirst(',', '.');
  final value = double.tryParse(number);
  return trimmed.isNotEmpty && value != null && value.isFinite
      ? clampSpeed(value)
      : null;
}

/// A typed timer length in minutes: "90", "1:30", "1 h 30 min", "1.5h",
/// "45m"; null when it isn't one.
int? parseDuration(String text) {
  final value = text.trim().toLowerCase();
  final colon = RegExp(r'^(\d+):([0-5]?\d)$').firstMatch(value);
  final units = RegExp(
    r'^(?:(\d+(?:[.,]\d+)?)\s*h(?:ours?|rs?)?)?\s*(?:(\d+)\s*(?:m|mins?|minutes?)?)?$',
  ).firstMatch(value);
  double minutes;
  if (colon != null) {
    minutes = int.parse(colon[1]!) * 60.0 + int.parse(colon[2]!);
  } else if (units != null && (units[1] != null || units[2] != null)) {
    minutes =
        double.parse((units[1] ?? '0').replaceFirst(',', '.')) * 60 +
        int.parse(units[2] ?? '0');
  } else {
    return null;
  }
  return minutes > 0 ? clampSleepMinutes(minutes) : null;
}

/// "End of chapter", "End of 3 chapters": the one playing counts as the first.
String chaptersLabel(int count) => count <= 1
    ? 'End of chapter'
    : 'End of ${math.min(count, sleepChaptersMax)} chapters';

/// "+5 min" moves a timer's end on, but never past 12 hours from now.
int extendSleepEnd(int endsAt, int now) => math.min(
  math.max(endsAt, now) + sleepExtendMinutes * 60000,
  now + sleepMaxMinutes * 60000,
);

/// The volume, 0 to 1, with [leftMs] to go: full until the fade, then down
/// to silence.
double sleepVolume(int leftMs) => (leftMs / sleepFadeMs).clamp(0.0, 1.0);

// ---- stepping by key ----------------------------------------------------------
//
// As on the TV: a key steps a value a press at a time, starting fine and
// coarsening while it's held, and every step lands on a multiple of its size.

class StepRule {
  const StepRule({
    required this.min,
    required this.max,
    required this.unit,
    required this.tiers,
  });

  final double min;
  final double max;

  /// The grid values sit on: steps are whole multiples of it.
  final double unit;

  /// The step after `after` repeats of a held key, in order.
  final List<({int after, double step})> tiers;
}

const speedStepper = StepRule(
  min: speedMin,
  max: speedMax,
  unit: speedStep,
  tiers: [(after: 0, step: 0.05), (after: 6, step: 0.25)],
);
const sleepFineStepper = StepRule(
  min: 1,
  max: 720,
  unit: 1,
  tiers: [(after: 0, step: 1), (after: 6, step: 5), (after: 18, step: 15)],
);
const sleepCoarseStepper = StepRule(
  min: 1,
  max: 720,
  unit: 1,
  tiers: [(after: 0, step: 15), (after: 6, step: 60)],
);
const chaptersStepper = StepRule(
  min: 1,
  max: 10,
  unit: 1,
  tiers: [(after: 0, step: 1)],
);

/// The step a key held for [repeats] repeats moves by (0 for a single press).
double stepSize(StepRule stepper, int repeats) {
  var step = stepper.tiers.first.step;
  for (final tier in stepper.tiers) {
    if (repeats >= tier.after) step = tier.step;
  }
  return step;
}

/// [value] moved one step up (`1`) or down (`-1`): to the next multiple of
/// the step that way, within range.
double nudge(StepRule stepper, double value, int direction, {int repeats = 0}) {
  int units(double x) => _round(x / stepper.unit);
  final at = units(value);
  final step = units(stepSize(stepper, repeats));
  final next = direction > 0
      ? (at / step).floor() * step + step
      : (at / step).ceil() * step - step;
  final clamped = next.clamp(units(stepper.min), units(stepper.max));
  return _round(clamped * stepper.unit * 100) / 100;
}
