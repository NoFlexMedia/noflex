// SPDX-License-Identifier: AGPL-3.0-only
//
// The app steps speed and the sleep timer as the web and the TV do: every
// case in the shared fixture, which sveltetv/src/lib/listening.test.ts holds
// lib/ts/listening.ts to.

import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/books/listening.dart';

void main() {
  final cases = jsonDecode(
    File('../lib/listening-cases.json').readAsStringSync(),
  ) as Map<String, dynamic>;
  List<List<dynamic>> pairs(String key) =>
      (cases[key] as List<dynamic>).cast<List<dynamic>>();
  List<Map<String, dynamic>> rows(String key) =>
      (cases[key] as List<dynamic>).cast<Map<String, dynamic>>();
  double d(Object? value) => (value as num).toDouble();
  const steppers = {
    'speed': speedStepper,
    'sleepFine': sleepFineStepper,
    'sleepCoarse': sleepCoarseStepper,
    'chapters': chaptersStepper,
  };

  test('offers the shared presets', () {
    expect(speedPresets, [for (final v in cases['speedPresets']) d(v)]);
    expect(sleepPresets, cases['sleepPresets']);
  });
  for (final [value, to] in pairs('clampSpeed')) {
    test('clamps speed $value', () => expect(clampSpeed(d(value)), d(to)));
  }
  for (final [value, label] in pairs('speedLabel')) {
    test('labels $value', () => expect(speedLabel(d(value)), label));
  }
  for (final [ms, speed, label] in pairs('timeLeft')) {
    test('$ms ms at $speed×', () {
      expect(timeLeftLabel(ms as int, d(speed)), label);
    });
  }
  for (final [value, to] in pairs('clampSleepMinutes')) {
    test('clamps a timer of $value', () {
      expect(clampSleepMinutes(value as num), to);
    });
  }
  for (final [value, label] in pairs('durationLabel')) {
    test('names $value min', () => expect(durationLabel(value as num), label));
  }
  for (final [value, label] in pairs('countdownLabel')) {
    test(
      'counts $value down',
      () => expect(countdownLabel(value as int), label),
    );
  }
  for (final [text, to] in pairs('parseSpeed')) {
    test('reads speed "$text"', () {
      expect(parseSpeed(text as String), to == null ? null : d(to));
    });
  }
  for (final [text, to] in pairs('parseDuration')) {
    test('reads duration "$text"', () {
      expect(parseDuration(text as String), to);
    });
  }
  for (final [value, label] in pairs('chaptersLabel')) {
    test('names $value chapters', () {
      expect(chaptersLabel(value as int), label);
    });
  }
  for (final row in rows('extendSleepEnd')) {
    test('extends $row', () {
      expect(
        extendSleepEnd(row['endsAt'] as int, row['now'] as int),
        row['to'],
      );
    });
  }
  for (final [left, volume] in pairs('sleepVolume')) {
    test('fades with $left left', () {
      expect(sleepVolume(left as int), d(volume));
    });
  }
  for (final row in rows('stepSize')) {
    test('steps $row', () {
      final step = stepSize(steppers[row['stepper']]!, row['repeats'] as int);
      expect(step, d(row['step']));
    });
  }
  for (final row in rows('nudge')) {
    test('nudges $row', () {
      final to = nudge(
        steppers[row['stepper']]!,
        d(row['value']),
        row['direction'] as int,
        repeats: row['repeats'] as int,
      );
      expect(to, d(row['to']));
    });
  }
}
