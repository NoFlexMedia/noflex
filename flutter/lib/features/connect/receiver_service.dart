// SPDX-License-Identifier: AGPL-3.0-only
//
// NoFlex Connect from the receiving side, for music: with the listener's
// say-so on this device, the app listens for commands from their other
// devices while it's open and tells the server what it's playing, which is
// also how it stays listed as there. A port of the web's receiver.svelte.ts.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/device_commands.data.gql.dart';
import '../../graphql/queries/__generated__/device_commands.req.gql.dart';
import '../../graphql/queries/__generated__/report_device_state.req.gql.dart';
import '../../graphql/queries/__generated__/work_detail.req.gql.dart';
import '../../graphql/query.dart';
import '../../models/work.dart';
import '../../services/device_identity.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../music/music_service.dart';
import '../player/playback_service.dart';

/// Well inside the server's 40 s of silence before a device counts as gone.
const reportEvery = Duration(seconds: 5);

/// A command sent here, loaded or being started, may take this long to show
/// as playing before it's given up on.
const _loadingFor = Duration(seconds: 30);

typedef DeviceCommand = GDeviceCommandsData_deviceCommands;

/// What a command can ask of this device.
abstract interface class ReceiverPlayer {
  Future<void> loadQueue(String queueId, {int? positionMs});
  Future<void> loadWork(String workId, {int? positionMs});
  Future<void> play();
  Future<void> pause();
  Future<void> seek(int ms);
  Future<void> stop();
  Future<void> next();
  Future<void> previous();
  Future<void> skipTo(int itemId);
  Future<void> setVolume(double volume);
}

/// Does what [command] asks of [player]; a command missing what it needs
/// does nothing.
Future<void> handleCommand(ReceiverPlayer player, DeviceCommand command) {
  final position = command.positionMs;
  final queue = command.queueId;
  final work = command.workId;
  final item = command.queueItemId;
  final volume = command.volume;
  return switch (command.kind) {
    GDeviceCommandKind.LOAD_QUEUE when queue != null => player.loadQueue(
      queue,
      positionMs: position,
    ),
    GDeviceCommandKind.LOAD when work != null => player.loadWork(
      work,
      positionMs: position,
    ),
    GDeviceCommandKind.PLAY => player.play(),
    GDeviceCommandKind.PAUSE => player.pause(),
    GDeviceCommandKind.SEEK when position != null => player.seek(position),
    GDeviceCommandKind.STOP => player.stop(),
    GDeviceCommandKind.NEXT => player.next(),
    GDeviceCommandKind.PREVIOUS => player.previous(),
    GDeviceCommandKind.SKIP_TO when item != null => player.skipTo(item),
    GDeviceCommandKind.SET_VOLUME when volume != null => player.setVolume(
      volume.clamp(0, 1).toDouble(),
    ),
    _ => Future<void>.value(),
  };
}

/// What this device says it's playing: music's current track, or null when
/// idle.
GDevicePlaybackInput? musicState(MusicService music) {
  final track = music.currentTrack.peek();
  final queue = music.queue.peek();
  if (track == null || queue == null) return null;
  final duration = music.duration.peek();
  return GDevicePlaybackInput(
    (b) => b
      ..workId = track.id
      ..state = music.buffering.peek()
          ? GDevicePlayState.BUFFERING
          : music.playing.peek()
          ? GDevicePlayState.PLAYING
          : GDevicePlayState.PAUSED
      ..positionMs = music.position.peek()
      ..durationMs = duration > 0 ? duration : null
      ..queueId = queue.id
      ..queueItemId = music.currentItemId.peek()
      ..volume = music.volume.peek(),
  );
}

/// Music on this device, as commands steer it.
class _MusicPlayer implements ReceiverPlayer {
  _MusicPlayer(this._receiver);

  final ConnectReceiver _receiver;
  MusicService get _music => getIt<MusicService>();

  @override
  Future<void> loadQueue(String queueId, {int? positionMs}) async {
    _receiver._loading(queueId: queueId, positionMs: positionMs ?? 0);
    await _music.resumeQueue(queueId, positionMs: positionMs, here: true);
  }

  @override
  Future<void> loadWork(String workId, {int? positionMs}) async {
    final data = await getIt<GraphqlService>().run(
      GWorkDetailReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.CacheFirst
          ..vars.id = workId,
      ),
    );
    final card = data.work;
    if (card == null) return;
    await getIt<PlaybackService>().playWork(
      WorkSummary.fromCard(card),
      positionMs: positionMs,
    );
  }

  @override
  Future<void> play() => _music.resume();

  @override
  Future<void> pause() => _music.pause();

  @override
  Future<void> seek(int ms) => _music.seek(ms);

  @override
  Future<void> stop() => _music.close();

  @override
  Future<void> next() => _music.next();

  @override
  Future<void> previous() => _music.previous();

  @override
  Future<void> skipTo(int itemId) => _music.skipTo(itemId);

  @override
  Future<void> setVolume(double volume) => _music.setVolume(volume);
}

class ConnectReceiver {
  ConnectReceiver({
    required SessionService session,
    required this._graphql,
    required this._identity,
    ReceiverPlayer? player,
  }) {
    _player = player ?? _MusicPlayer(this);
    // Listening while the app is open, someone is signed in, this device is
    // registered to them and they've let it be played on.
    _stopWatching = effect(() {
      final open = session.phase.value == AppPhase.app;
      final registered = open ? session.device.value?.id : null;
      final device =
          registered != null &&
              registered == _identity.id &&
              getIt<MusicService>().settings.prefs.value.receive
          ? registered
          : null;
      untracked(() => _listenAs(device));
    });
  }

  final GraphqlService _graphql;
  final DeviceIdentity _identity;
  late final ReceiverPlayer _player;
  late final void Function() _stopWatching;
  void Function()? _stopCommands;
  void Function()? _stopFollowing;
  Timer? _beat;
  String? _device;

  /// A queue this device was asked to start and hasn't got playing yet. Said
  /// as loading, or the idle reports between the command and the music would
  /// take back what the controllers were shown.
  ({String queueId, int positionMs, DateTime at})? _pending;

  /// The device listening now, for tests and the settings row.
  final listening = signal<String?>(null);

  void _listenAs(String? device) {
    if (device == _device) return;
    _stopListening();
    _device = device;
    listening.value = device;
    if (device == null || device.isEmpty) return;
    _stopCommands = followSubscription(
      _graphql,
      GDeviceCommandsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NoCache
          ..vars.device = device,
      ),
      onData: (data) => unawaited(_handle(data.deviceCommands)),
      // Commands aren't kept: one sent while the socket was down is gone.
      fallBack: () {},
      every: const Duration(seconds: 10),
    );
    // Said again at once when the music starts, pauses, seeks or moves on.
    final music = getIt<MusicService>();
    _stopFollowing = effect(() {
      music.currentItemId.value;
      music.playing.value;
      music.buffering.value;
      music.seeks.value;
      music.volume.value;
      music.queue.value?.id;
      untracked(_reportSoon);
    });
    _beat = Timer.periodic(reportEvery, (_) => _report());
  }

  void _stopListening() {
    _stopCommands?.call();
    _stopCommands = null;
    _stopFollowing?.call();
    _stopFollowing = null;
    _beat?.cancel();
    _beat = null;
    _pending = null;
  }

  Future<void> _handle(DeviceCommand command) async {
    try {
      await handleCommand(_player, command);
    } on Exception {
      // A command that can't be done leaves the device as it was; its
      // reports say so.
    }
    _reportSoon();
  }

  void _loading({required String queueId, required int positionMs}) {
    _pending = (queueId: queueId, positionMs: positionMs, at: DateTime.now());
    _reportSoon();
  }

  Timer? _soon;

  /// Reports within a moment, once a burst of changes has settled.
  void _reportSoon() {
    _soon?.cancel();
    _soon = Timer(const Duration(milliseconds: 150), _report);
  }

  /// What to say now: the queue being started until the music has taken it
  /// over, else what's playing.
  GDevicePlaybackInput? _state() {
    final music = getIt<MusicService>();
    final pending = _pending;
    if (pending != null) {
      final arrived =
          music.queue.peek()?.id == pending.queueId &&
          music.currentTrack.peek() != null;
      final stale = DateTime.now().difference(pending.at) > _loadingFor;
      if (arrived || stale) {
        _pending = null;
      } else {
        // The queue's track isn't known until it opens; the last one still
        // names something, else nothing is said yet.
        final track = music.currentTrack.peek();
        if (track == null) return null;
        return GDevicePlaybackInput(
          (b) => b
            ..workId = track.id
            ..state = GDevicePlayState.BUFFERING
            ..positionMs = pending.positionMs
            ..queueId = pending.queueId,
        );
      }
    }
    return musicState(music);
  }

  /// Best effort: the next beat says it again.
  void _report() {
    final device = _device;
    if (device == null) return;
    final playback = _state();
    unawaited(
      _graphql
          .run(
            GReportDeviceStateReq(
              (b) => b.vars
                ..device = device
                ..playback = playback?.toBuilder(),
            ),
          )
          .then((_) {}, onError: (_) {}),
    );
  }

  void dispose() {
    _stopWatching();
    _stopListening();
    _soon?.cancel();
  }
}
