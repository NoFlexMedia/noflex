// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:io';
import 'dart:ui';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:signals_flutter/signals_flutter.dart';

/// The system's picture-in-picture, bridged once, here: Android's
/// (`MainActivity.kt`) and iOS's (packages/noflex_video_ios). Desktops have
/// windows.
///
/// The playback service says what's playing and what the window's buttons may
/// do. On Android the picture on screen says where it is, so the system grows
/// the window out of the picture rather than shrinking the whole app. On iOS
/// the window is the system's, showing the player's own display layer, and
/// its time runs on natively from where it was last told.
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

  bool get supported => Platform.isAndroid || Platform.isIOS;

  /// In the small window, where the player shows the picture and nothing else.
  final active = signal(false);

  /// Whether a [window] this size is the small one. Android can lay the app
  /// out at the window's size a frame before it says the window is up, and
  /// nothing else makes it that small: split screen's halves are bigger. iOS's
  /// window is never the app's.
  bool showsIn(Size window) {
    if (!Platform.isAndroid) return false;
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
  PipState _state = const PipState();
  Rect? _box;
  Object? _boxOwner;
  Timer? _pending;
  String? _sent;
  ({PipState state, DateTime at})? _told;

  /// Leaving the app goes to picture-in-picture only while something plays.
  /// The state's `canPause` and `canSeek` put those buttons in the window, and
  /// its `step` is what the skip buttons say.
  void update(PipState state) {
    if (!supported) return;
    _state = state;
    _schedule();
  }

  /// The box the picture is drawn in, in logical pixels from the window's top
  /// left, from whichever picture is on screen. The picture itself is the
  /// video's shape, centred in it. Android's only: iOS's window grows out of
  /// the layer itself.
  void source(Rect box, {required Object from}) {
    if (!Platform.isAndroid || active.peek()) return;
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
    if (Platform.isIOS) return _sendIos();
    final video = _state.video;
    final args = <String, Object?>{
      'playing': _state.playing,
      'width': video?.width.round(),
      'height': video?.height.round(),
      'canPause': _state.canPause,
      'canSeek': _state.canSeek,
      'step': _state.step,
      'box': _boxInPixels(),
    };
    // The box is a list, which a map's == doesn't look inside.
    final key = args.toString();
    if (key == _sent) return;
    _sent = key;
    unawaited(
      _channel.invokeMethod<void>('update', args).catchError((Object _) {
        // No activity yet: Android Auto or the media notification started
        // the app without one. It's told again once there's one to tell.
        _sent = null;
      }, test: (error) => error is MissingPluginException),
    );
  }

  /// iOS carries the position on itself, so it's told only what it couldn't
  /// work out: a change, or a position its clock wouldn't reach.
  void _sendIos() {
    final now = DateTime.now();
    final told = _told;
    if (told != null && !pipNeedsTelling(told.state, told.at, _state, now)) {
      return;
    }
    _told = (state: _state, at: now);
    unawaited(_channel.invokeMethod<void>('update', _state.toIos()));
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

/// The buttons the window shows: Android's, and iOS's skip and play buttons.
enum PipAction { back, toggle, forward }

/// What's playing, as picture-in-picture shows it.
@immutable
class PipState {
  const PipState({
    this.playing = false,
    this.video,
    this.canPause = false,
    this.canSeek = false,
    this.step = 10,
    this.positionMs = 0,
    this.durationMs = 0,
    this.title,
  });

  final bool playing;
  final Size? video;
  final bool canPause;
  final bool canSeek;

  /// Seconds a skip button moves by: the viewer's step.
  final int step;
  final int positionMs;
  final int durationMs;
  final String? title;

  Map<String, Object?> toIos() => {
    'playing': playing,
    'canPause': canPause,
    'canSeek': canSeek,
    'step': step,
    'position': positionMs,
    'duration': durationMs,
    'title': title,
  };
}

/// How far a position may stray from where iOS's own clock would have it
/// before iOS is told again.
const _drift = Duration(milliseconds: 1500);

/// Whether iOS, told [told] at [at], needs telling [next] at [now]: anything
/// but the position changed, or the position isn't where playing on from the
/// last one would have it, as after a seek or a stall.
@visibleForTesting
bool pipNeedsTelling(PipState told, DateTime at, PipState next, DateTime now) {
  if (told.playing != next.playing ||
      told.canPause != next.canPause ||
      told.canSeek != next.canSeek ||
      told.step != next.step ||
      told.durationMs != next.durationMs ||
      told.title != next.title) {
    return true;
  }
  final expected =
      told.positionMs + (told.playing ? now.difference(at).inMilliseconds : 0);
  return (next.positionMs - expected).abs() > _drift.inMilliseconds;
}
