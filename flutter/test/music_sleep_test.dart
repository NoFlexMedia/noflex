// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's sleep timer on a hand-moved clock, held to what
// `lib/ts/music/sleep.ts` does on the web and the TV.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/music_sleep.dart';

class _Host implements SleepHost {
  final fades = <double>[];
  var expired = 0;
  @override
  var playing = true;
  @override
  ({int itemId, int leftMs})? track = (itemId: 7, leftMs: 120000);

  @override
  void fade(double gain) => fades.add(gain);
  @override
  void expire() => expired++;
  @override
  void changed(MusicSleep? sleep) {}
}

void main() {
  late _Host host;
  late SleepTimer timer;
  var now = 1000000;
  void advance(int ms) {
    now += ms;
    timer.tick();
  }

  setUp(() {
    host = _Host();
    timer = SleepTimer(host, now: () => now);
  });
  tearDown(() => timer.dispose());

  test('a minutes timer fades over the last ten seconds, then pauses once', () {
    timer.set(minutes: 15);
    advance(15 * 60000 - musicSleepFadeMs ~/ 2);
    expect(host.fades.last, 0.5, reason: 'halfway through the fade');
    expect(host.expired, 0);
    advance(musicSleepFadeMs);
    expect(host.expired, 1);
    expect(host.fades.last, 1, reason: 'the volume comes back for next time');
    expect(timer.sleep, isNull);
    advance(1000);
    expect(host.expired, 1, reason: 'a spent timer doesn’t pause again');
  });

  test('a paused minutes timer stands still', () {
    timer.set(minutes: 15);
    host.playing = false;
    advance(10 * 60000);
    host.playing = true;
    expect((timer.leftMs! / 60000).round(), 15);
  });

  test('an end-of-track timer follows its track, and runs out once the '
      'queue moves past it', () {
    host.track = (itemId: 7, leftMs: 60000);
    timer.set(endOfTrack: true);
    expect(timer.sleep, isA<SleepAfterTrack>());
    host.track = (itemId: 7, leftMs: 2500);
    advance(250);
    expect(host.fades.last, musicSleepVolume(2500));
    host.track = (itemId: 8, leftMs: 200000);
    advance(250);
    expect(host.expired, 1, reason: 'the next track never plays out loud');
  });

  test('set with nothing turns it off and gives the volume back', () {
    timer.set(minutes: 30);
    advance(30 * 60000 - 2000);
    timer.set();
    expect(timer.sleep, isNull);
    expect(host.fades.last, 1);
    expect(timer.leftMs, isNull);
  });
}
