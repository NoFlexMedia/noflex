// SPDX-License-Identifier: AGPL-3.0-only
//
// Bit-perfect output to a USB DAC on Android 14 and later: the platform's
// mixer steps aside (`MIXER_BEHAVIOR_BIT_PERFECT`) for a stream that matches
// the device's format exactly, set as the preferred mixer attributes for
// media through `MainActivity`'s `dev.noflex.app/usb_audio` channel. Every
// call is a no-op elsewhere, and a failure leaves the system mixer in place:
// the music plays either way.

import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';

const _channel = MethodChannel('dev.noflex.app/usb_audio');

/// A USB output that can take audio untouched, and the rates it can open at.
class UsbBitPerfectOutput {
  const UsbBitPerfectOutput({
    required this.id,
    required this.name,
    required this.rates,
  });

  final int id;
  final String name;
  final List<int> rates;
}

bool get _android => !kIsWeb && Platform.isAndroid;

/// The USB outputs connected now that offer a bit-perfect mixer; empty off
/// Android, before Android 14, or with nothing plugged in.
Future<List<UsbBitPerfectOutput>> bitPerfectOutputs() async {
  if (!_android) return const [];
  try {
    final found = await _channel.invokeListMethod<Object?>('bitPerfectOutputs');
    return [
      for (final item in found ?? const <Object?>[])
        if (item is Map)
          UsbBitPerfectOutput(
            id: (item['id'] as num?)?.toInt() ?? 0,
            name: item['name'] as String? ?? 'USB audio',
            rates: [
              for (final rate in item['rates'] as List? ?? const [])
                if (rate is num) rate.toInt(),
            ],
          ),
    ];
  } on Object catch (error) {
    debugPrint('usb audio: $error');
    return const [];
  }
}

/// The rate last asked for, so a run of tracks at one rate asks once.
int? _applied;

/// Opens the first bit-perfect USB output at [sampleRate], as the track
/// playing needs; true when the platform took it.
Future<bool> applyBitPerfect(int sampleRate) async {
  if (!_android || sampleRate <= 0) return false;
  if (_applied == sampleRate) return true;
  final outputs = await bitPerfectOutputs();
  final output = outputs.firstOrNull;
  if (output == null) return false;
  try {
    final done =
        await _channel.invokeMethod<bool>('setBitPerfect', {
          'deviceId': output.id,
          'sampleRate': sampleRate,
        }) ??
        false;
    _applied = done ? sampleRate : null;
    return done;
  } on Object catch (error) {
    debugPrint('usb audio: $error');
    return false;
  }
}

/// Gives media back to the system mixer.
Future<void> clearBitPerfect() async {
  if (!_android || _applied == null) return;
  _applied = null;
  try {
    await _channel.invokeMethod<void>('clearBitPerfect');
  } on Object catch (error) {
    debugPrint('usb audio: $error');
  }
}
