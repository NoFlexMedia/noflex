// SPDX-License-Identifier: AGPL-3.0-only
//
// The app shifts and words subtitle timing as the web and the TV do: every
// case in the shared fixture, which sveltetv/src/lib/subtitleTiming.test.ts
// holds lib/ts/player.ts to.

import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/player/subtitle_timing.dart';

void main() {
  final cases = jsonDecode(
    File('../lib/subtitle-timing-cases.json').readAsStringSync(),
  ) as Map<String, dynamic>;
  List<List<dynamic>> pairs(String key) =>
      (cases[key] as List<dynamic>).cast<List<dynamic>>();

  test('steps and limits as the server keeps them', () {
    expect(subtitleStepMs, cases['stepMs']);
    expect(subtitleShiftLimitMs, cases['limitMs']);
  });
  for (final [ms, to] in pairs('clamp')) {
    test('clamps $ms', () => expect(clampSubtitleShift(ms as num), to));
  }
  for (final [ms, label] in pairs('label')) {
    test('labels $ms', () => expect(subtitleTiming(ms as num), label));
  }
}
