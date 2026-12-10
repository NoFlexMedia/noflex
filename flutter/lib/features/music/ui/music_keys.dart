// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's keys on a keyboard, as the web has them: from anywhere in the
// shell, Space plays or pauses and Shift with the arrows moves between
// tracks and the volume, Shift+S shuffles and Shift+R cycles repeat; Now
// playing adds K, the arrows to seek ten seconds, N, P and Esc. They stand
// down while focus is in a text field, while a sheet, dialog or the film
// player covers the page they belong to, and Space stays a focused
// button's own.

import 'dart:async';

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../../di.dart';
import '../music_service.dart';

/// What a key does to the music.
enum MusicKeyAction {
  toggle,
  next,
  previous,
  volumeUp,
  volumeDown,
  shuffle,
  repeat,
  back,
  forward,
  close,
}

/// A step of Shift ↑ and Shift ↓.
const musicVolumeStep = 0.05;

/// How far ← and → seek on Now playing.
const musicSeekStepMs = 10000;

/// What [key] does with Shift held or not; [nowPlaying] adds Now playing's
/// own keys. Null for a key music doesn't take.
MusicKeyAction? musicKeyAction(
  LogicalKeyboardKey key, {
  required bool shift,
  bool nowPlaying = false,
}) {
  if (shift) {
    return switch (key) {
      LogicalKeyboardKey.arrowRight => MusicKeyAction.next,
      LogicalKeyboardKey.arrowLeft => MusicKeyAction.previous,
      LogicalKeyboardKey.arrowUp => MusicKeyAction.volumeUp,
      LogicalKeyboardKey.arrowDown => MusicKeyAction.volumeDown,
      LogicalKeyboardKey.keyS => MusicKeyAction.shuffle,
      LogicalKeyboardKey.keyR => MusicKeyAction.repeat,
      _ => null,
    };
  }
  if (key == LogicalKeyboardKey.space) return MusicKeyAction.toggle;
  if (!nowPlaying) return null;
  return switch (key) {
    LogicalKeyboardKey.keyK => MusicKeyAction.toggle,
    LogicalKeyboardKey.arrowLeft => MusicKeyAction.back,
    LogicalKeyboardKey.arrowRight => MusicKeyAction.forward,
    LogicalKeyboardKey.keyN => MusicKeyAction.next,
    LogicalKeyboardKey.keyP => MusicKeyAction.previous,
    LogicalKeyboardKey.escape => MusicKeyAction.close,
    _ => null,
  };
}

/// Does [action] to the music playing here.
void runMusicKey(MusicKeyAction action, BuildContext context) {
  final music = getIt<MusicService>();
  final queue = music.queue.peek();
  unawaited(switch (action) {
    MusicKeyAction.toggle => music.toggle(),
    MusicKeyAction.next => music.next(),
    MusicKeyAction.previous => music.previous(),
    MusicKeyAction.volumeUp => music.setVolume(
      music.volume.peek() + musicVolumeStep,
    ),
    MusicKeyAction.volumeDown => music.setVolume(
      music.volume.peek() - musicVolumeStep,
    ),
    MusicKeyAction.shuffle => music.setShuffle(!(queue?.shuffle ?? false)),
    MusicKeyAction.repeat => music.cycleRepeat(),
    MusicKeyAction.back => music.seek(music.position.peek() - musicSeekStepMs),
    MusicKeyAction.forward => music.seek(
      music.position.peek() + musicSeekStepMs,
    ),
    MusicKeyAction.close => Navigator.of(context).maybePop(),
  });
}

/// Takes music's keys while [child]'s page is the one on top.
class MusicKeys extends StatefulWidget {
  const MusicKeys({
    super.key,
    required this.child,
    this.nowPlaying = false,
    this.loaded,
    this.onAction,
  });

  final Widget child;

  /// Now playing, with its own keys as well.
  final bool nowPlaying;

  /// Whether there's music to steer; the music service's by default.
  final bool Function()? loaded;

  /// Does a key's action; [runMusicKey] by default.
  final void Function(MusicKeyAction action, BuildContext context)? onAction;

  @override
  State<MusicKeys> createState() => _MusicKeysState();
}

class _MusicKeysState extends State<MusicKeys> {
  @override
  void initState() {
    super.initState();
    HardwareKeyboard.instance.addHandler(_onKey);
  }

  @override
  void dispose() {
    HardwareKeyboard.instance.removeHandler(_onKey);
    super.dispose();
  }

  bool _onKey(KeyEvent event) {
    if (event is KeyUpEvent || !mounted) return false;
    final keys = HardwareKeyboard.instance;
    if (keys.isControlPressed || keys.isMetaPressed || keys.isAltPressed) {
      return false;
    }
    final action = musicKeyAction(
      event.logicalKey,
      shift: keys.isShiftPressed,
      nowPlaying: widget.nowPlaying,
    );
    if (action == null) return false;
    // A held key repeats for the volume and seeking, not for the rest.
    if (event is KeyRepeatEvent &&
        !const {
          MusicKeyAction.volumeUp,
          MusicKeyAction.volumeDown,
          MusicKeyAction.back,
          MusicKeyAction.forward,
        }.contains(action)) {
      return false;
    }
    final loaded =
        widget.loaded?.call() ?? getIt<MusicService>().current.peek() != null;
    if (!loaded) return false;
    // A sheet, a dialog or the film player over this page has the keys.
    if (!(ModalRoute.isCurrentOf(context) ?? true)) return false;
    final focus = FocusManager.instance.primaryFocus;
    final focused = focus?.context;
    if (focused != null) {
      if (focused.findAncestorStateOfType<EditableTextState>() != null) {
        return false;
      }
      // Space presses a focused button (the focus system acts on it too).
      if (action == MusicKeyAction.toggle &&
          event.logicalKey == LogicalKeyboardKey.space &&
          focus is! FocusScopeNode &&
          Actions.maybeFind<ActivateIntent>(focused) != null) {
        return false;
      }
    }
    (widget.onAction ?? runMusicKey)(action, context);
    return true;
  }

  @override
  Widget build(BuildContext context) => widget.child;
}
