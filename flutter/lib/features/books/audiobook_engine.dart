// SPDX-License-Identifier: AGPL-3.0-only
//
// What AudiobookService asks of libmpv, behind one seam so tests can stand a
// fake in: an audiobook's parts as one queue, played without a picture.

import 'dart:async';
import 'dart:io';

import 'package:media_kit/media_kit.dart';

import '../player/trusted_roots.dart';

abstract interface class BookAudio {
  /// Queues [sources] in order and starts the one at [index] from [start].
  Future<void> open(
    List<String> sources, {
    required int index,
    required Duration start,
    required bool play,
  });
  Future<void> play();
  Future<void> pause();

  /// Within the part playing.
  Future<void> seek(Duration to);
  Future<void> setRate(double rate);

  /// From 0 to 1, for the sleep timer's fade.
  Future<void> setVolume(double volume);

  /// Where the part playing is.
  Stream<Duration> get position;

  /// Which part is playing, as the queue moves on by itself.
  Stream<int> get index;
  Stream<bool> get playing;
  Stream<bool> get buffering;

  /// The last part ran to its end.
  Stream<bool> get completed;

  /// How long the part playing runs, once it's open.
  Stream<Duration> get duration;
  Stream<String> get error;
  Future<void> dispose();
}

class MediaKitBookAudio implements BookAudio {
  MediaKitBookAudio()
    : _player = Player(
        configuration: const PlayerConfiguration(
          title: 'NoFlex',
          // An audiobook's tags can carry a megabyte of cover; nothing shows it.
          vo: 'null',
        ),
      );

  final Player _player;
  NativePlayer get _native => _player.platform as NativePlayer;
  var _configured = false;

  Future<void> _configure() async {
    if (_configured) return;
    _configured = true;
    final roots = await trustedRoots();
    if (roots != null) await _native.setProperty('tls-ca-file', roots);
    // As in MediaKitEngine: our libmpv on Android has AudioTrack and AAudio.
    if (Platform.isAndroid) {
      await _native.setProperty('ao', 'audiotrack,aaudio');
    }
    await _native.setProperty('vid', 'no');
    // The next part opens while this one ends, so a chapter carries across.
    await _native.setProperty('prefetch-playlist', 'yes');
    await _native.setProperty('gapless-audio', 'weak');
  }

  @override
  Future<void> open(
    List<String> sources, {
    required int index,
    required Duration start,
    required bool play,
  }) async {
    await _configure();
    await _player.open(
      Playlist([
        for (var i = 0; i < sources.length; i++)
          Media(
            sources[i],
            start: i == index && start > Duration.zero ? start : null,
          ),
      ], index: index),
      play: play,
    );
  }

  @override
  Future<void> play() => _player.play();

  @override
  Future<void> pause() => _player.pause();

  @override
  Future<void> seek(Duration to) => _player.seek(to);

  @override
  Future<void> setRate(double rate) => _player.setRate(rate);

  @override
  Future<void> setVolume(double volume) => _player.setVolume(volume * 100);

  @override
  Stream<Duration> get position => _player.stream.position;

  @override
  Stream<int> get index =>
      _player.stream.playlist.map((playlist) => playlist.index).distinct();

  @override
  Stream<bool> get playing => _player.stream.playing;

  @override
  Stream<bool> get buffering => _player.stream.buffering;

  @override
  Stream<bool> get completed => _player.stream.completed;

  @override
  Stream<Duration> get duration => _player.stream.duration;

  @override
  Stream<String> get error => _player.stream.error;

  @override
  Future<void> dispose() => _player.dispose();
}
