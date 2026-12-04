// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';
import 'dart:ui';

import 'package:flutter/services.dart';
import 'package:signals_flutter/signals_flutter.dart';

/// Android's picture-in-picture, bridged once, here. libmpv draws into a Flutter
/// texture rather than an AVPlayer layer, so iOS's has nothing to show, and
/// desktops have windows.
///
/// The playback service says what's playing and what the window's buttons may
/// do; the picture on screen says where it is, so the system grows the window
/// out of the picture rather than shrinking the whole app.
class PipService {
  PipService() {
    if (!supported) return;
    _channel.setMethodCallHandler((call) async {
      switch (call.method) {
        case 'changed':
          final now = call.arguments as bool;
          active.value = now;
          if (!now && !_dismissed) onReturned?.call();
          _dismissed = false;
          // Where the picture is moved while the window was small.
          if (!now) _schedule();
        case 'dismissed':
          _dismissed = true;
          onDismissed?.call();
        case 'action':
          onAction?.call(PipAction.values.byName(call.arguments as String));
      }
    });
  }

  static const _channel = MethodChannel('dev.noflex.app/pip');

  bool get supported => Platform.isAndroid;

  /// In the small window, where the player shows the picture and nothing else.
  final active = signal(false);

  /// Whether a [window] this size is the small one. Android can lay the app
  /// out at the window's size a frame before it says the window is up, and
  /// nothing else makes it that small: split screen's halves are bigger.
  bool showsIn(Size window) {
    if (!supported) return false;
    if (active.value) return true;
    final view = PlatformDispatcher.instance.views.first;
    final screen = view.display.size / view.display.devicePixelRatio;
    return window.shortestSide < screen.shortestSide * 0.6;
  }

  /// A button in the window was pressed.
  void Function(PipAction action)? onAction;

  /// The window was swiped away or closed.
  void Function()? onDismissed;

  /// The window was opened back up into the app.
  void Function()? onReturned;

  bool _dismissed = false;
  bool _playing = false;
  Size? _video;
  bool _canPause = false;
  bool _canSeek = false;
  Rect? _box;
  Object? _boxOwner;
  Timer? _pending;
  String? _sent;

  /// Leaving the app goes to picture-in-picture only while something plays.
  /// [canPause] and [canSeek] put those buttons in the window.
  void update({
    required bool playing,
    Size? video,
    bool canPause = false,
    bool canSeek = false,
  }) {
    if (!supported) return;
    _playing = playing;
    _video = video;
    _canPause = canPause;
    _canSeek = canSeek;
    _schedule();
  }

  /// The box the picture is drawn in, in logical pixels from the window's top
  /// left, from whichever picture is on screen. The picture itself is the
  /// video's shape, centred in it.
  void source(Rect box, {required Object from}) {
    if (!supported || active.peek()) return;
    if (_boxOwner == from && _box == box) return;
    _box = box;
    _boxOwner = from;
    _schedule();
  }

  /// A picture leaving the screen takes its box with it.
  void forget(Object from) {
    if (_boxOwner != from) return;
    _box = null;
    _boxOwner = null;
    _schedule();
  }

  void enter() {
    if (supported) unawaited(_channel.invokeMethod<void>('enter'));
  }

  /// Dragging the mini player moves its box every frame; Android only needs
  /// where it ends up.
  void _schedule() {
    _pending ??= Timer(const Duration(milliseconds: 80), _send);
  }

  void _send() {
    _pending = null;
    final video = _video;
    final args = <String, Object?>{
      'playing': _playing,
      'width': video?.width.round(),
      'height': video?.height.round(),
      'canPause': _canPause,
      'canSeek': _canSeek,
      'box': _boxInPixels(),
    };
    // The box is a list, which a map's == doesn't look inside.
    final key = args.toString();
    if (key == _sent) return;
    _sent = key;
    unawaited(_channel.invokeMethod<void>('update', args));
  }

  /// The picture's box in physical pixels; Android fits the picture to it,
  /// at the shape it gave the window.
  List<int>? _boxInPixels() {
    final box = _box;
    if (box == null || box.isEmpty) return null;
    final ratio = PlatformDispatcher.instance.views.first.devicePixelRatio;
    return [
      (box.left * ratio).round(),
      (box.top * ratio).round(),
      (box.right * ratio).round(),
      (box.bottom * ratio).round(),
    ];
  }
}

/// The buttons Android shows in the window.
enum PipAction { back, toggle, forward }
