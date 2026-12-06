// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/services/pip_service.dart';

void main() {
  final at = DateTime(2026, 12, 4, 20);
  const playing = PipState(
    playing: true,
    canPause: true,
    canSeek: true,
    positionMs: 60000,
    durationMs: 5400000,
  );

  test('iOS keeps time itself while playing carries on', () {
    final later = at.add(const Duration(seconds: 30));
    const on = PipState(
      playing: true,
      canPause: true,
      canSeek: true,
      positionMs: 90200,
      durationMs: 5400000,
    );
    expect(pipNeedsTelling(playing, at, on, later), isFalse);
  });

  test('a seek or a stall is told', () {
    final later = at.add(const Duration(seconds: 30));
    const sought = PipState(
      playing: true,
      canPause: true,
      canSeek: true,
      positionMs: 600000,
      durationMs: 5400000,
    );
    const stalled = PipState(
      playing: true,
      canPause: true,
      canSeek: true,
      positionMs: 62000,
      durationMs: 5400000,
    );
    expect(pipNeedsTelling(playing, at, sought, later), isTrue);
    expect(pipNeedsTelling(playing, at, stalled, later), isTrue);
  });

  test('paused, the position stays where it was told', () {
    const paused = PipState(
      canPause: true,
      canSeek: true,
      positionMs: 60000,
      durationMs: 5400000,
    );
    final later = at.add(const Duration(minutes: 5));
    expect(pipNeedsTelling(paused, at, paused, later), isFalse);
  });

  test('anything else that changes is told at once', () {
    const guest = PipState(
      playing: true,
      positionMs: 60000,
      durationMs: 5400000,
    );
    expect(pipNeedsTelling(playing, at, guest, at), isTrue);
    expect(
      pipNeedsTelling(
        playing,
        at,
        const PipState(
          canPause: true,
          canSeek: true,
          positionMs: 60000,
          durationMs: 5400000,
        ),
        at,
      ),
      isTrue,
    );
  });

  test('a new skip step reaches iOS while the window is up', () {
    const fifteen = PipState(
      playing: true,
      canPause: true,
      canSeek: true,
      step: 15,
      positionMs: 60000,
      durationMs: 5400000,
    );
    expect(pipNeedsTelling(playing, at, fifteen, at), isTrue);
    expect(fifteen.toIos()['step'], 15);
  });
}
