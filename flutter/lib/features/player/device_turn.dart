// SPDX-License-Identifier: AGPL-3.0-only
//
// Which way an Android phone is physically held, from MainActivity's
// DeviceTurn. The player's fullscreen buttons turn it against the device and
// let go once the phone is held that way, so auto-rotate carries on from there.

import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart' show Orientation;

typedef TurnListener = void Function(Orientation held, bool autoRotate);

abstract final class DeviceTurn {
  static const _channel = MethodChannel('dev.noflex.app/orientation');
  static TurnListener? _listener;

  /// Reports each change in how the phone is held until [unwatch]. False
  /// where it can't tell, which is everywhere but Android.
  static Future<bool> watch(TurnListener listener) async {
    if (!Platform.isAndroid) return false;
    _listener = listener;
    _channel.setMethodCallHandler((call) async {
      if (call.method != 'turned') return;
      final args = (call.arguments as Map).cast<String, Object?>();
      _listener?.call(
        args['orientation'] == 'landscape'
            ? Orientation.landscape
            : Orientation.portrait,
        args['autoRotate'] == true,
      );
    });
    try {
      return await _channel.invokeMethod<bool>('watch') ?? false;
    } on PlatformException {
      return false;
    }
  }

  static Future<void> unwatch() async {
    if (_listener == null) return;
    _listener = null;
    try {
      await _channel.invokeMethod<void>('unwatch');
    } on PlatformException {
      // Nothing was watching.
    }
  }
}
