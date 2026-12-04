// SPDX-License-Identifier: AGPL-3.0-only
//
// iOS draws the picture natively: mpv's AVFoundation output enqueues decoded
// frames on a display layer that packages/noflex_video_ios owns for the
// player's life, which platform views show and the system's
// picture-in-picture takes into its window. Everywhere else media_kit draws
// into a Flutter texture.

import 'dart:async';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart';
import 'package:media_kit/media_kit.dart';

/// Whether this platform draws the picture natively rather than through
/// media_kit_video.
bool get nativeVideo => Platform.isIOS;

class VideoSurface {
  VideoSurface._(this.handle);

  static const _channel = MethodChannel('dev.noflex.app/video');

  /// The mpv handle, which names the surface to the native side.
  final int handle;

  /// Hands [player]'s mpv the layer and the output's options, from a queue
  /// that isn't the main thread: the output waits for the main thread to set
  /// up, and Dart runs there.
  static Future<VideoSurface> attach(NativePlayer player) async {
    final handle = await player.handle;
    await _channel.invokeMethod<void>('attach', {'handle': handle});
    return VideoSurface._(handle);
  }

  /// The layer shows HDR as HDR only while asked to, so SDR isn't dimmed.
  Future<void> hdr(bool on) =>
      _channel.invokeMethod<void>('hdr', {'handle': handle, 'on': on});

  /// The audio session, active before a file opens: libmpv would otherwise
  /// activate it on its core thread, holding up the start of playback.
  static Future<void> activateAudio() =>
      _channel.invokeMethod<void>('activateAudio');

  /// Picture-in-picture and the pictures let go. mpv keeps the layer until
  /// media_kit destroys it.
  Future<void> detach() =>
      _channel.invokeMethod<void>('detach', {'handle': handle});
}

/// One view of [handle]'s picture, with its corners rounded natively: Flutter
/// clips platform views and hit-tests them badly. Only the newest one on screen
/// shows the picture, so the flight between two pictures draws one.
class NativePicture extends StatefulWidget {
  const NativePicture({super.key, required this.handle, this.radius = 0});

  final int handle;
  final double radius;

  @override
  State<NativePicture> createState() => _NativePictureState();
}

class _NativePictureState extends State<NativePicture> {
  MethodChannel? _view;

  @override
  void didUpdateWidget(NativePicture old) {
    super.didUpdateWidget(old);
    if (old.radius != widget.radius) {
      unawaited(_view?.invokeMethod<void>('radius', widget.radius));
    }
  }

  @override
  Widget build(BuildContext context) => IgnorePointer(
    child: UiKitView(
      viewType: 'dev.noflex.app/picture',
      creationParams: {'handle': widget.handle, 'radius': widget.radius},
      creationParamsCodec: const StandardMessageCodec(),
      onPlatformViewCreated: (id) {
        _view = MethodChannel('dev.noflex.app/picture/$id');
        // The radius may have moved on while the view was being made.
        unawaited(_view?.invokeMethod<void>('radius', widget.radius));
      },
    ),
  );
}
