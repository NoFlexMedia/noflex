// SPDX-License-Identifier: AGPL-3.0-only
//
// "Ends at" reads as the web's `endsAt` in lib/ts/format.ts does: what's
// left, played from now at the speed it plays, and nothing once it's over.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/utils/format.dart';

void main() {
  final now = DateTime(2026, 12, 8, 19, 33);
  const hours2 = 2 * 60 * 60 * 1000;

  test('a two-hour film started now ends two hours on', () {
    expect(endsAt(hours2, now, use24Hour: true), 'Ends at 21:33');
  });

  test('reads the 12-hour clock unless told otherwise', () {
    final text = endsAt(hours2, now);
    expect(text, startsWith('Ends at 9:33'));
    expect(text, endsWith('PM'));
  });

  test('faster playback ends sooner', () {
    expect(endsAt(hours2, now, rate: 2, use24Hour: true), 'Ends at 20:33');
    expect(endsAt(hours2, now, rate: 0.5, use24Hour: true), 'Ends at 23:33');
  });

  test('a speed of zero or less reads as normal speed', () {
    expect(endsAt(hours2, now, rate: 0, use24Hour: true), 'Ends at 21:33');
  });

  test('says nothing when nothing is left', () {
    expect(endsAt(null, now), '');
    expect(endsAt(0, now), '');
    expect(endsAt(-5000, now), '');
  });
}
