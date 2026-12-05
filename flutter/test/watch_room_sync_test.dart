// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/player/playback_service.dart' show RoomRef;
import 'package:noflex/features/player/watch_room_sync.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

class _Player implements RoomPlayer {
  @override
  int positionMs = 0;
  @override
  bool playing = false;
  final seeks = <int>[];
  var ends = 0;

  @override
  void seek(int ms) {
    seeks.add(ms);
    positionMs = ms;
  }

  @override
  Future<void> play() async => playing = true;

  @override
  Future<void> pause() async => playing = false;

  @override
  Future<void> ended() async => ends++;
}

final _now = DateTime.utc(2026, 12, 4, 20);

RoomUpdate _update(
  int sequence,
  GWatchRoomState state,
  int positionMs, {
  Duration ago = Duration.zero,
}) => (
  sequence: sequence,
  state: state,
  positionMs: positionMs,
  updatedAt: _now.subtract(ago),
);

void main() {
  late _Player player;
  late StreamController<RoomUpdate> updates;
  late List<(GWatchRoomAction, int)> sent;

  setUp(() {
    player = _Player();
    updates = StreamController<RoomUpdate>();
    sent = [];
  });

  WatchRoomSync join({required bool host}) {
    final sync = WatchRoomSync(
      RoomRef(id: 'r', isHost: host),
      player,
      updates: updates.stream,
      fetch: () async => null,
      control: (action, at) async => sent.add((action, at)),
      now: () => _now,
    )..follow();
    addTearDown(sync.dispose);
    return sync;
  }

  Future<void> deliver(RoomUpdate update) async {
    updates.add(update);
    await Future<void>.delayed(Duration.zero);
  }

  test('a guest catches up to where the playing room is by now', () async {
    join(host: false);
    await deliver(
      _update(
        1,
        GWatchRoomState.PLAYING,
        60000,
        ago: const Duration(seconds: 3),
      ),
    );
    expect(player.seeks, [63000]);
    expect(player.playing, isTrue);
  });

  test('a guest close enough to the room doesn’t seek', () async {
    player
      ..positionMs = 59000
      ..playing = true;
    join(host: false);
    await deliver(_update(1, GWatchRoomState.PAUSED, 60000));
    expect(player.seeks, isEmpty);
    expect(player.playing, isFalse);
  });

  test('an update older than one applied is ignored', () async {
    join(host: false);
    await deliver(_update(5, GWatchRoomState.PAUSED, 60000));
    await deliver(_update(4, GWatchRoomState.PAUSED, 10000));
    expect(player.seeks, [60000]);
  });

  test('the room ending ends the guest’s playback', () async {
    join(host: false);
    await deliver(_update(1, GWatchRoomState.ENDED, 0));
    expect(player.ends, 1);
    expect(player.seeks, isEmpty);
  });

  test('the host tells the room where it is, and follows nothing', () async {
    player.positionMs = 42000;
    join(host: true).send(GWatchRoomAction.PAUSE);
    await Future<void>.delayed(Duration.zero);
    expect(sent, [(GWatchRoomAction.PAUSE, 42000)]);
    expect(updates.hasListener, isFalse);
  });

  test('a guest sends nothing', () async {
    join(host: false).send(GWatchRoomAction.PLAY);
    await Future<void>.delayed(Duration.zero);
    expect(sent, isEmpty);
  });
}
