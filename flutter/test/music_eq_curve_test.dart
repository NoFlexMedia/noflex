// SPDX-License-Identifier: AGPL-3.0-only
//
// The equalizer's curve: it passes through every band and stays put where
// the bands agree, so what's drawn is what's set.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/engine/audio_chain.dart';
import 'package:noflex/features/music/ui/eq_curve.dart';
import 'package:noflex/features/music/ui/music_settings_panel.dart';

void main() {
  const shaped = [6.0, 4.0, 2.0, 0.0, -1.0, -2.0, 0.0, 3.0, 5.0, 6.0];

  test('the curve passes through each band at its centre', () {
    for (var i = 0; i < eqBands.length; i++) {
      expect(
        eqLevelAt(shaped, eqBands[i].toDouble()),
        closeTo(shaped[i], 1e-9),
      );
    }
  });

  test('flat is flat everywhere, ends included', () {
    const flat = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for (final hz in [20.0, 47.0, 700.0, 3100.0, 20000.0]) {
      expect(eqLevelAt(flat, hz), 0);
    }
  });

  test('beyond the end bands the curve holds their gain', () {
    expect(eqLevelAt(shaped, 20), 6);
    expect(eqLevelAt(shaped, 20000), 6);
  });

  test('between two equal neighbours it stays level', () {
    const plateau = [3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0, 3.0];
    expect(eqLevelAt(plateau, 1414), closeTo(3, 1e-9));
  });

  test('the axis is logarithmic: each octave is an equal step', () {
    final a = eqFraction(250) - eqFraction(125);
    final b = eqFraction(8000) - eqFraction(4000);
    expect(a, closeTo(b, 1e-9));
    expect(eqFraction(20), 0);
    expect(eqFraction(20000), 1);
  });

  test('the settings row names the preset, or says it’s off', () {
    expect(eqSummary(const EqSettings()), 'Off');
    final bass = eqPresets.firstWhere((preset) => preset.id == 'bass');
    expect(
      eqSummary(const EqSettings(enabled: true).withPreset(bass)),
      'Bass boost',
    );
    expect(eqSummary(const EqSettings(enabled: true).withBand(2, 1)), 'Custom');
  });
}
