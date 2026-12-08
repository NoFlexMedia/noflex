// SPDX-License-Identifier: AGPL-3.0-only
//
// Profile pictures. This sends a square small enough not to matter on a phone
// connection, decoded through stills.dart (HEIF, AVIF and JPEG XL as well as
// Flutter's own), or the file as it is when nothing here can read it, which
// the server may. The server re-encodes it either way.

import 'dart:convert';
import 'dart:math' as math;
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'stills/stills.dart';

const _side = 1024;

/// `bytes` as the base64 `setProfilePicture` takes.
Future<String> pictureForUpload(Uint8List bytes) async {
  try {
    return await _square(bytes);
  } catch (_) {
    return base64Encode(bytes);
  }
}

/// A centred square of the picture in `bytes`. Throws if it can't be read.
Future<String> _square(Uint8List bytes) async {
  // Large enough that the square's short side keeps its 1024 pixels for any
  // shape short of a panorama.
  final image = (await decodeStill(
    StillInput.bytes(bytes),
    maxSide: _side * 4,
  )).image;
  final short = math.min(image.width, image.height);
  final side = math.min(short, _side);
  final recorder = ui.PictureRecorder();
  ui.Canvas(recorder).drawImageRect(
    image,
    ui.Rect.fromCenter(
      center: ui.Offset(image.width / 2, image.height / 2),
      width: short.toDouble(),
      height: short.toDouble(),
    ),
    ui.Rect.fromLTWH(0, 0, side.toDouble(), side.toDouble()),
    ui.Paint()..filterQuality = ui.FilterQuality.medium,
  );
  final square = await recorder.endRecording().toImage(side, side);
  final encoded = await square.toByteData(format: ui.ImageByteFormat.png);
  image.dispose();
  square.dispose();
  return base64Encode(encoded!.buffer.asUint8List());
}
