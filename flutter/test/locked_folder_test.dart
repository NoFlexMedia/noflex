// SPDX-License-Identifier: AGPL-3.0-only
//
// The Locked Folder locks itself: when the app goes to the background, and
// when its time is up, and what it showed goes with it.

import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/locked/locked_folder.dart';
import 'package:noflex/features/photos/photo_models.dart';

class FakeLockedApi implements LockedFolderApi {
  FakeLockedApi(this.clock);

  final DateTime Function() clock;
  DateTime? until;
  var locks = 0;
  var reads = 0;

  /// While set, the server answers an unlock only once it completes.
  Completer<void>? unlocking;

  LockedState get _state => (setUp: true, unlockedUntil: until);

  @override
  Future<LockedState> state() async => _state;
  @override
  Future<LockedState> setUp(String passphrase) async => _state;
  @override
  Future<LockedState> unlock(String passphrase) async {
    await unlocking?.future;
    until = clock().add(const Duration(minutes: 10));
    return _state;
  }

  @override
  Future<LockedState> lock() async {
    locks++;
    until = null;
    return _state;
  }

  @override
  Future<LockedState> change(String current, String next) async => _state;
  @override
  Future<LockedState> reset(String confirmation, String password) async =>
      _state;
  @override
  Future<List<RemotePhoto>> photos() async {
    reads++;
    return [
      RemotePhoto(
        workId: 'secret',
        takenAt: DateTime.utc(2026),
        isVideo: false,
        locked: true,
      ),
    ];
  }

  @override
  Future<List<String>> moveIn(List<String> ids) async => ids;
  @override
  Future<List<String>> moveOut(List<String> ids) async => ids;
}

void main() {
  late DateTime now;
  late FakeLockedApi api;
  late LockedFolderService folder;
  late int stopped;

  setUp(() {
    now = DateTime.utc(2026, 12, 5, 12);
    api = FakeLockedApi(() => now);
    stopped = 0;
    folder = LockedFolderService(
      api: api,
      clock: () => now,
      stopPlayback: () => stopped++,
    );
  });
  tearDown(() => folder.dispose());

  testWidgets('going to the background locks it and forgets what it showed', (
    tester,
  ) async {
    folder.start();
    await folder.unlock('passphrase');
    expect(folder.unlocked.value, isTrue);
    expect(folder.photos.value, hasLength(1));

    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.hidden);
    await tester.pump();

    expect(folder.photos.value, isNull);
    expect(folder.unlocked.value, isFalse);
    expect(api.locks, 1);
    // Back the way it came, for the tests after.
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.inactive);
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
  });

  testWidgets('a system picker it asked for doesn’t lock it', (tester) async {
    await folder.unlock('passphrase');
    await folder.holdOpen(() async => folder.onBackgrounded());
    expect(folder.unlocked.value, isTrue);
    expect(api.locks, 0);
    // Once it's back, hiding locks again.
    folder.onBackgrounded();
    await tester.pump();
    expect(api.locks, 1);
    expect(folder.photos.value, isNull);
  });

  testWidgets('its time running out locks it here too', (tester) async {
    await folder.unlock('passphrase');
    expect(folder.remaining.value, '10:00');
    now = now.add(const Duration(minutes: 9, seconds: 30));
    await tester.pump(const Duration(seconds: 1));
    expect(folder.remaining.value, '0:30');
    expect(folder.photos.value, isNotNull);

    now = now.add(const Duration(minutes: 1));
    await tester.pump(const Duration(seconds: 1));
    expect(folder.unlocked.value, isFalse);
    expect(folder.photos.value, isNull);
  });

  test('locking now forgets at once, before the server answers', () async {
    await folder.unlock('passphrase');
    final locking = folder.lockNow();
    expect(folder.photos.value, isNull);
    expect(folder.unlocked.value, isFalse);
    await locking;
    expect(api.locks, 1);
  });

  test('locking stops a video of it playing in the app’s player', () async {
    await folder.unlock('passphrase');
    expect(stopped, 0);
    await folder.lockNow();
    expect(stopped, greaterThan(0));
  });

  test('an unlock answered after leaving doesn’t open it again', () async {
    api.unlocking = Completer();
    final unlocking = folder.unlock('passphrase');
    // The page is left while the server is still checking the passphrase.
    await folder.lockNow();
    api.unlocking!.complete();
    await unlocking;
    expect(folder.unlocked.value, isFalse);
    expect(folder.photos.value, isNull);
    expect(api.reads, 0, reason: 'nothing of it is read');
    await pumpEventQueue();
    expect(api.locks, 2, reason: 'the server is told to lock again');
    expect(api.until, isNull);
  });
}
