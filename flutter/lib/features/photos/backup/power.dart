// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';

import 'package:flutter/services.dart';

const _channel = MethodChannel('dev.noflex.app/power');

/// Whether the device is on external power. Anything that can't tell counts
/// as charging, so a desktop never waits.
Future<bool> isCharging() async {
  if (!Platform.isAndroid && !Platform.isIOS) return true;
  try {
    return await _channel.invokeMethod<bool>('isCharging') ?? true;
  } on Object {
    return true;
  }
}
