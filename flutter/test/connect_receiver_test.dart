// SPDX-License-Identifier: AGPL-3.0-only
//
// What a command from another of the listener's devices does here.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/connect/receiver_service.dart';

class _Player implements ReceiverPlayer {
  final calls = <String>[];

  @override
  Future<void> loadQueue(String queueId, {int? positionMs}) async =>
      calls.add('queue $queueId $positionMs');
  @override
  Future<void> loadWork(String workId, {int? positionMs}) async =>
      calls.add('work $workId $positionMs');
  @override
  Future<void> play() async => calls.add('play');
  @override
  Future<void> pause() async => calls.add('pause');
  @override
  Future<void> seek(int ms) async => calls.add('seek $ms');
  @override
  Future<void> stop() async => calls.add('stop');
  @override
  Future<void> next() async => calls.add('next');
  @override
  Future<void> previous() async => calls.add('previous');
  @override
  Future<void> skipTo(int itemId) async => calls.add('skip $itemId');
  @override
  Future<void> setVolume(double volume) async => calls.add('volume $volume');
}

DeviceCommand _command(String kind, [Map<String, Object?> rest = const {}]) =>
    DeviceCommand.fromJson({
      '__typename': 'DeviceCommand',
      'kind': kind,
      'workId': null,
      'positionMs': null,
      'queueId': null,
      'queueItemId': null,
      'volume': null,
      'issuedAt': '2026-12-09T12:00:00Z',
      ...rest,
    })!;

void main() {
  late _Player player;
  setUp(() => player = _Player());

  test('a queue sent here plays from where it was sent', () async {
    await handleCommand(
      player,
      _command('LOAD_QUEUE', {'queueId': 'q1', 'positionMs': 61000}),
    );
    expect(player.calls, ['queue q1 61000']);
  });

  test('the transport steers the music', () async {
    for (final kind in ['PLAY', 'PAUSE', 'NEXT', 'PREVIOUS', 'STOP']) {
      await handleCommand(player, _command(kind));
    }
    await handleCommand(player, _command('SEEK', {'positionMs': 5000}));
    await handleCommand(player, _command('SKIP_TO', {'queueItemId': 7}));
    expect(player.calls, [
      'play',
      'pause',
      'next',
      'previous',
      'stop',
      'seek 5000',
      'skip 7',
    ]);
  });

  test('volume stays between nothing and full', () async {
    await handleCommand(player, _command('SET_VOLUME', {'volume': 1.4}));
    await handleCommand(player, _command('SET_VOLUME', {'volume': 0.25}));
    expect(player.calls, ['volume 1.0', 'volume 0.25']);
  });

  test('a command missing what it needs does nothing', () async {
    await handleCommand(player, _command('LOAD_QUEUE'));
    await handleCommand(player, _command('SEEK'));
    await handleCommand(player, _command('SKIP_TO'));
    await handleCommand(player, _command('SET_VOLUME'));
    expect(player.calls, isEmpty);
  });

  test('a single title sent here plays as it would from here', () async {
    await handleCommand(
      player,
      _command('LOAD', {'workId': 'w9', 'positionMs': 3000}),
    );
    expect(player.calls, ['work w9 3000']);
  });
}
