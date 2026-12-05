// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:io';
import 'dart:isolate';

import 'package:crypto/crypto.dart';

/// SHA-256 of a whole file, lowercase hex, read off the calling isolate so a
/// video of gigabytes doesn't stall the frames.
Future<String> sha256OfFile(String path) => Isolate.run(() async {
  final digest = await sha256.bind(File(path).openRead()).first;
  return digest.toString();
});
