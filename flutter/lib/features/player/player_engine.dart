// SPDX-License-Identifier: AGPL-3.0-only
//
// What PlayerController asks of libmpv, behind one seam: media_kit's player,
// mpv's own properties, and the picture. Tests stand a fake in its place.

import 'dart:async';
import 'dart:io';

import 'package:media_kit/media_kit.dart' hide SubtitleTrack;
import 'package:media_kit/media_kit.dart' as mk show SubtitleTrack;
import 'package:media_kit_video/media_kit_video.dart';
import 'package:wakelock_plus/wakelock_plus.dart';

import 'trusted_roots.dart';
import 'video_surface.dart';

/// libmpv's GL output can't get a context under the Android emulator's EGL
/// translation, so test devices build with `mediacodec_embed`; see "Test
/// devices" in `flutter/AGENTS.md`.
const androidVo = String.fromEnvironment('NOFLEX_ANDROID_VO');

/// libmpv's demuxer cache, which also bounds when its input rate says anything
/// of the connection.
const bufferBytes = 64 * 1024 * 1024;

bool get isDesktop =>
    Platform.isLinux || Platform.isMacOS || Platform.isWindows;

abstract interface class PlayerEngine {
  PlayerState get state;
  PlayerStream get stream;

  /// Opens [media] and keeps the screen on until [dispose].
  Future<void> open(Media media);
  Future<void> play();
  Future<void> pause();
  Future<void> playOrPause();
  Future<void> seek(Duration to);
  Future<void> setVolume(double volume);
  Future<void> setAudioTrack(AudioTrack track);
  Future<void> setSubtitleTrack(mk.SubtitleTrack track);

  /// mpv's own properties, which media_kit doesn't model.
  Future<void> setProperty(String name, String value);
  Future<String> getProperty(String name);

  /// media_kit's texture, where the picture is one (see video_surface.dart).
  VideoController? get video;

  /// The native picture's surface on iOS.
  Future<VideoSurface>? get surface;

  /// Lets the screen sleep and releases the surface, then the player.
  Future<void> dispose();
}

class MediaKitEngine implements PlayerEngine {
  MediaKitEngine() {
    _player = Player(
      configuration: const PlayerConfiguration(
        title: 'NoFlex',
        bufferSize: bufferBytes,
        libass: true,
        libassAndroidFont: 'assets/fonts/Inter-Variable.ttf',
        libassAndroidFontName: 'Inter',
      ),
    );
    _native = _player.platform as NativePlayer;
    if (nativeVideo) {
      surface = VideoSurface.attach(_native);
    } else {
      video = VideoController(
        _player,
        configuration: VideoControllerConfiguration(
          vo: Platform.isAndroid && androidVo.isNotEmpty ? androidVo : null,
          hwdec: _hwdec(),
        ),
      );
    }
  }

  late final Player _player;
  late final NativePlayer _native;

  @override
  VideoController? video;

  @override
  Future<VideoSurface>? surface;

  static String _hwdec() {
    if (Platform.isAndroid && androidVo == 'mediacodec_embed') {
      return 'mediacodec';
    }
    // Everywhere else auto settles on the best the platform offers and falls
    // back to software by itself, dav1d for AV1.
    return isDesktop ? 'auto' : 'auto-safe';
  }

  @override
  PlayerState get state => _player.state;

  @override
  PlayerStream get stream => _player.stream;

  @override
  Future<void> open(Media media) async {
    // Before anything opens: mpv checks HTTPS certificates against these.
    final roots = await trustedRoots();
    if (roots != null) await _native.setProperty('tls-ca-file', roots);
    // media_kit asks Android for OpenSL ES, which our libmpv doesn't have: it
    // has AudioTrack (passthrough, and mpv-build's timing work) and AAudio.
    if (Platform.isAndroid) {
      await _native.setProperty('ao', 'audiotrack,aaudio');
    }
    await _player.open(media);
    await WakelockPlus.enable();
  }

  @override
  Future<void> play() => _player.play();

  @override
  Future<void> pause() => _player.pause();

  @override
  Future<void> playOrPause() => _player.playOrPause();

  @override
  Future<void> seek(Duration to) => _player.seek(to);

  @override
  Future<void> setVolume(double volume) => _player.setVolume(volume);

  @override
  Future<void> setAudioTrack(AudioTrack track) => _player.setAudioTrack(track);

  @override
  Future<void> setSubtitleTrack(mk.SubtitleTrack track) =>
      _player.setSubtitleTrack(track);

  @override
  Future<void> setProperty(String name, String value) =>
      _native.setProperty(name, value);

  @override
  Future<String> getProperty(String name) => _native.getProperty(name);

  /// The native surface goes before the player, taking picture-in-picture
  /// with it.
  @override
  Future<void> dispose() async {
    unawaited(WakelockPlus.disable());
    try {
      await (await surface)?.detach();
    } on Exception {
      // It never attached; there's nothing to let go of.
    }
    await _player.dispose();
  }
}
