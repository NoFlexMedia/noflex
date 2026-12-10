// SPDX-License-Identifier: AGPL-3.0-only
//
// What plays on the lock screen, in the notification and under the media keys,
// through audio_service (MPRIS on Linux, SMTC on Windows). The OS has one
// session per app, so music and audiobooks share it: whichever started
// playing last is attached, and the session follows its signals.

import 'dart:async';

import 'package:audio_service/audio_service.dart';
import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

/// Something the system's session can show and steer.
abstract interface class MediaSessionSource {
  /// What the lock screen names; null once nothing is loaded.
  ReadonlySignal<MediaItem?> get sessionItem;

  /// Playing, paused, where, and which buttons.
  ReadonlySignal<PlaybackState> get sessionState;

  Future<void> sessionPlay();
  Future<void> sessionPause();
  Future<void> sessionStop();
  Future<void> sessionSeek(Duration position);
  Future<void> sessionNext();
  Future<void> sessionPrevious();
  Future<void> sessionFastForward();
  Future<void> sessionRewind();
  Future<void> sessionSpeed(double speed);

  /// One of the source's own [MediaControl.custom]s was pressed.
  Future<void> sessionCustom(String name);
}

class AppMediaSession extends BaseAudioHandler with SeekHandler {
  AppMediaSession._();

  static Future<AppMediaSession>? _started;

  /// Starts the system's session the first time something plays, rather
  /// than for every viewer at launch, and shows [source] in it. Null where
  /// the platform has none to offer, or it failed to start: playback goes on
  /// regardless.
  static Future<AppMediaSession?> show(MediaSessionSource source) async {
    try {
      final session = await (_started ??= AudioService.init(
        builder: AppMediaSession._,
        config: const AudioServiceConfig(
          androidNotificationChannelId: 'dev.noflex.app.playing',
          androidNotificationChannelName: 'Playing',
          androidNotificationOngoing: true,
          fastForwardInterval: Duration(seconds: 30),
          rewindInterval: Duration(seconds: 15),
        ),
      ));
      session._attach(source);
      return session;
    } on Object catch (error) {
      debugPrint('No media session: $error');
      return null;
    }
  }

  MediaSessionSource? _source;
  void Function()? _stop;

  void _attach(MediaSessionSource source) {
    if (identical(source, _source)) return;
    _stop?.call();
    _source = source;
    final stopItem = effect(() {
      final item = source.sessionItem.value;
      untracked(() => mediaItem.add(item));
    });
    final stopState = effect(() {
      final state = source.sessionState.value;
      untracked(() => playbackState.add(state));
    });
    _stop = () {
      stopItem();
      stopState();
    };
  }

  @override
  Future<void> play() async => _source?.sessionPlay();

  @override
  Future<void> pause() async => _source?.sessionPause();

  @override
  Future<void> stop() async => _source?.sessionStop();

  @override
  Future<void> seek(Duration position) async => _source?.sessionSeek(position);

  @override
  Future<void> fastForward() async => _source?.sessionFastForward();

  @override
  Future<void> rewind() async => _source?.sessionRewind();

  @override
  Future<void> skipToNext() async => _source?.sessionNext();

  @override
  Future<void> skipToPrevious() async => _source?.sessionPrevious();

  @override
  Future<void> setSpeed(double speed) async => _source?.sessionSpeed(speed);

  @override
  Future<dynamic> customAction(
    String name, [
    Map<String, dynamic>? extras,
  ]) async => _source?.sessionCustom(name);
}
