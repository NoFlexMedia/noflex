// SPDX-License-Identifier: AGPL-3.0-only
//
// Decoding a ThumbHash (https://evanw.github.io/thumbhash/) into pixels, for
// a blurred stand-in while a thumbnail loads. A port of the web's
// `lib/photos/thumbhash.ts`.

import 'dart:convert';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart';

class DecodedThumbHash {
  const DecodedThumbHash(this.width, this.height, this.rgba);
  final int width;
  final int height;
  final Uint8List rgba;
}

/// Width over height, as the hash recorded it.
double thumbHashAspect(Uint8List hash) {
  int at(int i) => i < hash.length ? hash[i] : 0;
  final header = at(3);
  final hasAlpha = at(2) & 0x80 != 0;
  final landscape = at(4) & 0x80 != 0;
  final lx = landscape ? (hasAlpha ? 5 : 7) : header & 7;
  final ly = landscape ? header & 7 : (hasAlpha ? 5 : 7);
  return ly == 0 ? 1 : lx / ly;
}

/// At most 32 pixels a side; it's drawn blurred up.
DecodedThumbHash? decodeThumbHash(Uint8List hash) {
  if (hash.length < 6) return null;
  int at(int i) => i < hash.length ? hash[i] : 0;
  final header24 = at(0) | (at(1) << 8) | (at(2) << 16);
  final header16 = at(3) | (at(4) << 8);
  final lDc = (header24 & 63) / 63;
  final pDc = ((header24 >> 6) & 63) / 31.5 - 1;
  final qDc = ((header24 >> 12) & 63) / 31.5 - 1;
  final lScale = ((header24 >> 18) & 31) / 31;
  final hasAlpha = (header24 >> 23) != 0;
  final pScale = ((header16 >> 3) & 63) / 63;
  final qScale = ((header16 >> 9) & 63) / 63;
  final landscape = (header16 >> 15) != 0;
  final lx = math.max(3, landscape ? (hasAlpha ? 5 : 7) : header16 & 7);
  final ly = math.max(3, landscape ? header16 & 7 : (hasAlpha ? 5 : 7));
  final aDc = hasAlpha ? (at(5) & 15) / 15 : 1.0;
  final aScale = (at(5) >> 4) / 15;

  // The varying factors, saturation boosted 1.25 times against quantization.
  final start = hasAlpha ? 6 : 5;
  var index = 0;
  List<double> channel(int nx, int ny, double scale) {
    final ac = <double>[];
    for (var cy = 0; cy < ny; cy++) {
      for (var cx = cy == 0 ? 1 : 0; cx * ny < nx * (ny - cy); cx++) {
        final byte = at(start + (index >> 1));
        ac.add((((byte >> ((index & 1) << 2)) & 15) / 7.5 - 1) * scale);
        index++;
      }
    }
    return ac;
  }

  final lAc = channel(lx, ly, lScale);
  final pAc = channel(3, 3, pScale * 1.25);
  final qAc = channel(3, 3, qScale * 1.25);
  final aAc = hasAlpha ? channel(5, 5, aScale) : const <double>[];

  final ratio = thumbHashAspect(hash);
  final w = (ratio > 1 ? 32 : 32 * ratio).round();
  final h = (ratio > 1 ? 32 / ratio : 32).round();
  if (w <= 0 || h <= 0) return null;
  final rgba = Uint8List(w * h * 4);
  final fx = List<double>.filled(math.max(lx, hasAlpha ? 5 : 3), 0);
  final fy = List<double>.filled(math.max(ly, hasAlpha ? 5 : 3), 0);
  int clampByte(double v) => (255 * v.clamp(0.0, 1.0)).round();
  for (var y = 0, i = 0; y < h; y++) {
    for (var x = 0; x < w; x++, i += 4) {
      var l = lDc, p = pDc, q = qDc, a = aDc;
      for (var cx = 0; cx < fx.length; cx++) {
        fx[cx] = math.cos(math.pi / w * (x + 0.5) * cx);
      }
      for (var cy = 0; cy < fy.length; cy++) {
        fy[cy] = math.cos(math.pi / h * (y + 0.5) * cy);
      }
      for (var cy = 0, j = 0; cy < ly; cy++) {
        final fy2 = fy[cy] * 2;
        for (var cx = cy == 0 ? 1 : 0; cx * ly < lx * (ly - cy); cx++, j++) {
          l += lAc[j] * fx[cx] * fy2;
        }
      }
      for (var cy = 0, j = 0; cy < 3; cy++) {
        final fy2 = fy[cy] * 2;
        for (var cx = cy == 0 ? 1 : 0; cx < 3 - cy; cx++, j++) {
          final f = fx[cx] * fy2;
          p += pAc[j] * f;
          q += qAc[j] * f;
        }
      }
      if (hasAlpha) {
        for (var cy = 0, j = 0; cy < 5; cy++) {
          final fy2 = fy[cy] * 2;
          for (var cx = cy == 0 ? 1 : 0; cx < 5 - cy; cx++, j++) {
            a += aAc[j] * fx[cx] * fy2;
          }
        }
      }
      final b = l - 2 / 3 * p;
      final r = (3 * l - b + q) / 2;
      final g = r - q;
      rgba[i] = clampByte(r);
      rgba[i + 1] = clampByte(g);
      rgba[i + 2] = clampByte(b);
      rgba[i + 3] = clampByte(a);
    }
  }
  return DecodedThumbHash(w, h, rgba);
}

/// A ThumbHash (base64) as an image, decoded once per hash however many
/// tiles draw it.
@immutable
class ThumbHashImage extends ImageProvider<ThumbHashImage> {
  const ThumbHashImage(this.hash);
  final String hash;

  @override
  Future<ThumbHashImage> obtainKey(ImageConfiguration configuration) =>
      SynchronousFuture(this);

  @override
  ImageStreamCompleter loadImage(
    ThumbHashImage key,
    ImageDecoderCallback decode,
  ) => OneFrameImageStreamCompleter(_load());

  Future<ImageInfo> _load() async {
    final decoded = decodeThumbHash(base64.decode(hash));
    if (decoded == null) throw StateError('not a ThumbHash');
    final buffer = await ui.ImmutableBuffer.fromUint8List(decoded.rgba);
    final descriptor = ui.ImageDescriptor.raw(
      buffer,
      width: decoded.width,
      height: decoded.height,
      pixelFormat: ui.PixelFormat.rgba8888,
    );
    final codec = await descriptor.instantiateCodec();
    final frame = await codec.getNextFrame();
    descriptor.dispose();
    buffer.dispose();
    return ImageInfo(image: frame.image);
  }

  @override
  bool operator ==(Object other) =>
      other is ThumbHashImage && other.hash == hash;

  @override
  int get hashCode => hash.hashCode;
}
