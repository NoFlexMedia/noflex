// SPDX-License-Identifier: AGPL-3.0-only
//
// One viewer's side of a watch room. The host's player tells the room what it
// does; a guest's follows what the room reports. Everything is in source time.

import 'dart:async';

import 'package:ferry/ferry.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/control_watch_room.req.gql.dart';
import '../../graphql/queries/__generated__/watch_room.req.gql.dart';
import '../../graphql/queries/__generated__/watch_room_events.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/watch_room_fields.data.gql.dart';
import '../../services/graphql.dart';
import 'playback_service.dart' show RoomRef;

/// The room's playback, as an event or a fetch reports it.
typedef RoomUpdate = ({
  int sequence,
  GWatchRoomState state,
  int positionMs,
  DateTime updatedAt,
});

RoomUpdate roomUpdateOf(GWatchRoomFields room) => (
  sequence: room.sequence,
  state: room.state,
  positionMs: room.positionMs,
  updatedAt: room.updatedAt,
);

/// What the room moves on this viewer's player.
abstract interface class RoomPlayer {
  int get positionMs;
  bool get playing;
  void seek(int ms);
  Future<void> play();
  Future<void> pause();

  /// The host ended the room.
  Future<void> ended();
}

/// How far a guest may drift from the room before it seeks.
const roomDriftMs = 2000;

class WatchRoomSync {
  /// [updates], [fetch] and [control] default to the home server's API.
  WatchRoomSync(
    this.room,
    this._player, {
    Stream<RoomUpdate>? updates,
    this._fetch,
    Future<void> Function(GWatchRoomAction action, int positionMs)? control,
    this._now = DateTime.now,
  }) : _updateSource = updates,
       _control = control ?? _controlOver(room);

  final RoomRef room;
  final RoomPlayer _player;
  final Stream<RoomUpdate>? _updateSource;
  final Future<RoomUpdate?> Function()? _fetch;
  final Future<void> Function(GWatchRoomAction, int) _control;
  final DateTime Function() _now;
  StreamSubscription<RoomUpdate>? _updates;
  Timer? _resync;
  int _sequence = -1;

  /// A guest follows the room from here on, once its stream is open. The
  /// host, or a guest already following, does nothing.
  void follow() {
    if (room.isHost || _updates != null) return;
    _updates = (_updateSource ?? _updatesOver(room)).listen(
      (update) => unawaited(_apply(update)),
    );
    final resync = _fetch ?? _fetchOver(room);
    // Events that fired while the socket was down are lost.
    _resync = Timer.periodic(const Duration(seconds: 30), (_) async {
      try {
        if (await resync() case final update?) await _apply(update);
      } on Exception {
        // Next tick.
      }
    });
  }

  /// The host's play, pause or seek, at where its player is now. A guest
  /// sends nothing.
  void send(GWatchRoomAction action) {
    if (!room.isHost) return;
    unawaited(
      _control(action, _player.positionMs).then((_) {}, onError: (Object _) {}),
    );
  }

  Future<void> _apply(RoomUpdate update) async {
    if (update.sequence < _sequence) return;
    _sequence = update.sequence;
    if (update.state == GWatchRoomState.ENDED) {
      await _player.ended();
      return;
    }
    final playing = update.state == GWatchRoomState.PLAYING;
    final elapsed = playing
        ? _now().difference(update.updatedAt).inMilliseconds
        : 0;
    final target = update.positionMs + (elapsed > 0 ? elapsed : 0);
    if ((target - _player.positionMs).abs() > roomDriftMs) _player.seek(target);
    if (playing && !_player.playing) await _player.play();
    if (!playing && _player.playing) await _player.pause();
  }

  void dispose() {
    _resync?.cancel();
    unawaited(_updates?.cancel());
  }

  static GraphqlService get _graphql => getIt<GraphqlService>();

  static Stream<RoomUpdate> _updatesOver(RoomRef room) => _graphql.client
      .request(GWatchRoomEventsReq((b) => b.vars.room = room.id))
      .map((response) => response.data?.watchRoomEvents.room)
      .where((room) => room != null)
      .map((room) => roomUpdateOf(room!));

  static Future<RoomUpdate?> Function() _fetchOver(RoomRef room) => () async {
    final data = await _graphql.run(
      GWatchRoomReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.id = room.id,
      ),
    );
    final state = data.watchRoom;
    return state == null ? null : roomUpdateOf(state);
  };

  static Future<void> Function(GWatchRoomAction, int) _controlOver(
    RoomRef room,
  ) =>
      (action, positionMs) => _graphql.run(
        GControlWatchRoomReq(
          (b) => b.vars
            ..id = room.id
            ..action = action
            ..position = positionMs,
        ),
      );
}
