// SPDX-License-Identifier: AGPL-3.0-only
//
// Still images in whatever format a phone or a computer holds them: Flutter
// draws what it reads (JPEG, PNG, GIF, WebP, BMP), and the app's libmpv the
// rest (HEIF, AVIF, JPEG XL, TIFF; mpv_stills.dart). Each is decoded at the
// size it's shown, never its full size unless asked.

import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

import 'mpv_stills.dart';
import 'still_format.dart';

/// Where a still's bytes are: a file, or memory, which is never written out.
class StillInput {
  const StillInput.file(String this.path) : bytes = null;
  const StillInput.bytes(Uint8List this.bytes) : path = null;
  final String? path;
  final Uint8List? bytes;

  Future<Uint8List> head() async {
    final bytes = this.bytes;
    if (bytes != null) {
      return Uint8List.sublistView(
        bytes,
        0,
        math.min(bytes.length, stillSniffLength),
      );
    }
    final file = await File(path!).open();
    try {
      return await file.read(stillSniffLength);
    } finally {
      await file.close();
    }
  }
}

/// The still [open] finds, at most [maxSide] pixels on its longer side.
/// [id] names the picture for the image cache: two with the same [id] and
/// [maxSide] are one picture.
class StillImage extends ImageProvider<StillImage> {
  const StillImage(this.id, this.open, {required this.maxSide});
  final String id;
  final Future<StillInput> Function() open;
  final int maxSide;

  @override
  Future<StillImage> obtainKey(ImageConfiguration configuration) =>
      SynchronousFuture(this);

  @override
  ImageStreamCompleter loadImage(StillImage key, ImageDecoderCallback decode) =>
      OneFrameImageStreamCompleter(
        open().then(
          (input) => decodeStill(input, maxSide: maxSide, decode: decode),
        ),
        informationCollector: () => [DiagnosticsProperty('Still', id)],
      );

  @override
  bool operator ==(Object other) =>
      other is StillImage && other.id == id && other.maxSide == maxSide;

  @override
  int get hashCode => Object.hash(id, maxSide);

  @override
  String toString() => 'StillImage($id, $maxSide)';
}

/// [input] decoded to fit [maxSide], upright. Flutter's own codecs go first
/// ([decode], when an image provider has one), libmpv for the rest.
Future<ImageInfo> decodeStill(
  StillInput input, {
  required int maxSide,
  ImageDecoderCallback? decode,
}) async {
  final format = sniffStill(await input.head());
  if (format.flutterDecodes || format == StillFormat.unknown) {
    try {
      return ImageInfo(image: await _flutter(input, maxSide, decode));
    } catch (_) {
      // An unknown format may still be one libmpv reads.
      if (format.flutterDecodes) rethrow;
    }
  }
  final still = await MpvStills.instance.decode(
    path: input.path,
    bytes: input.bytes,
    maxSide: maxSide,
  );
  return ImageInfo(image: await stillImage(still));
}

Future<ui.Image> _flutter(
  StillInput input,
  int maxSide,
  ImageDecoderCallback? decode,
) async {
  final buffer = input.path != null
      ? await ui.ImmutableBuffer.fromFilePath(input.path!)
      : await ui.ImmutableBuffer.fromUint8List(input.bytes!);
  ui.TargetImageSize fit(int width, int height) {
    final scale = maxSide / math.max(width, height);
    if (scale >= 1) return ui.TargetImageSize(width: width, height: height);
    return ui.TargetImageSize(
      width: math.max(1, (width * scale).round()),
      height: math.max(1, (height * scale).round()),
    );
  }

  final codec = decode != null
      ? await decode(buffer, getTargetSize: fit)
      : await ui.instantiateImageCodecWithSize(buffer, getTargetSize: fit);
  try {
    return (await codec.getNextFrame()).image;
  } finally {
    codec.dispose();
  }
}

/// [still]'s pixels as an image, turned upright.
Future<ui.Image> stillImage(DecodedStill still) async {
  final buffer = await ui.ImmutableBuffer.fromUint8List(still.pixels);
  final descriptor = ui.ImageDescriptor.raw(
    buffer,
    width: still.width,
    height: still.height,
    pixelFormat: ui.PixelFormat.rgba8888,
  );
  final codec = await descriptor.instantiateCodec();
  final image = (await codec.getNextFrame()).image;
  codec.dispose();
  descriptor.dispose();
  buffer.dispose();
  if (still.rotate == 0) return image;
  final sideways = still.rotate % 180 != 0;
  final width = sideways ? image.height : image.width;
  final height = sideways ? image.width : image.height;
  final recorder = ui.PictureRecorder();
  ui.Canvas(recorder)
    ..translate(width / 2, height / 2)
    ..rotate(still.rotate * math.pi / 180)
    ..drawImage(
      image,
      ui.Offset(-image.width / 2, -image.height / 2),
      ui.Paint()..filterQuality = ui.FilterQuality.none,
    );
  final picture = recorder.endRecording();
  final upright = await picture.toImage(width, height);
  picture.dispose();
  image.dispose();
  return upright;
}
