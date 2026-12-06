// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/player/seek_run.dart';

void main() {
  group('SeekRun', () {
    late int now;
    late SeekRun run;
    setUp(() {
      now = 0;
      run = SeekRun(now: () => now);
    });

    test('totals a run of skips either way', () {
      final totals = <int>[];
      for (final step in [-5, -5, -5, 5, 5, 5, 5, -5]) {
        now += 300;
        totals.add(run.add(step));
      }
      expect(totals, [-5, -10, -15, -10, -5, 0, 5, 0]);
    });

    test('each skip holds the run open for another', () {
      run.add(10);
      now += SeekRun.hold.inMilliseconds - 1;
      expect(run.add(10), 20);
      now += SeekRun.hold.inMilliseconds - 1;
      expect(run.add(10), 30);
    });

    test('starts again once the hold runs out', () {
      run.add(10);
      run.add(10);
      now += SeekRun.hold.inMilliseconds;
      expect(run.add(-10), -10);
    });

    test('starts again once ended', () {
      run.add(30);
      run.end();
      expect(run.add(30), 30);
    });
  });

  test('labels a total with its sign, and minutes from a minute up', () {
    expect(seekRunLabel(0), '0');
    expect(seekRunLabel(5), '+5');
    expect(seekRunLabel(-15), '−15');
    expect(seekRunLabel(59), '+59');
    expect(seekRunLabel(60), '+1:00');
    expect(seekRunLabel(90), '+1:30');
    expect(seekRunLabel(-120), '−2:00');
  });
}
