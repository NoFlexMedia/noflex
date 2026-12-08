// SPDX-License-Identifier: AGPL-3.0-only
//
// What a still image is, from its first bytes: whether Flutter draws it
// itself or libmpv has to (stills.dart).

import 'dart:typed_data';

enum StillFormat {
  jpeg,
  png,
  gif,
  webp,
  bmp,
  heif,
  avif,
  jxl,
  tiff,
  unknown;

  /// Flutter's own codecs read it on every platform.
  bool get flutterDecodes => switch (this) {
    jpeg || png || gif || webp || bmp => true,
    _ => false,
  };
}

/// How many leading bytes [sniffStill] reads: an ISO BMFF `ftyp` box lists
/// its brands within them.
const stillSniffLength = 64;

const _heifBrands = {
  'heic', 'heix', 'heim', 'heis', 'hevc', 'hevx', 'hevm', 'hevs', //
  'mif1', 'mif2', 'msf1', 'miaf',
};

/// The format of the image starting with [head].
StillFormat sniffStill(Uint8List head) {
  bool at(int offset, List<int> bytes) {
    if (head.length < offset + bytes.length) return false;
    for (var i = 0; i < bytes.length; i++) {
      if (head[offset + i] != bytes[i]) return false;
    }
    return true;
  }

  String fourcc(int offset) => String.fromCharCodes(head, offset, offset + 4);

  if (at(0, const [0xFF, 0xD8, 0xFF])) return StillFormat.jpeg;
  if (at(0, const [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])) {
    return StillFormat.png;
  }
  if (at(0, 'GIF8'.codeUnits)) return StillFormat.gif;
  if (at(0, 'RIFF'.codeUnits) && at(8, 'WEBP'.codeUnits)) {
    return StillFormat.webp;
  }
  if (at(0, 'BM'.codeUnits)) return StillFormat.bmp;
  // A bare JPEG XL codestream, or one in its ISO BMFF container.
  if (at(0, const [0xFF, 0x0A]) ||
      at(0, const [0, 0, 0, 0x0C, 0x4A, 0x58, 0x4C, 0x20, 0x0D, 0x0A, 0x87])) {
    return StillFormat.jxl;
  }
  if (at(0, const [0x49, 0x49, 0x2A, 0x00]) ||
      at(0, const [0x4D, 0x4D, 0x00, 0x2A])) {
    return StillFormat.tiff;
  }
  if (head.length >= 16 && at(4, 'ftyp'.codeUnits)) {
    final size = ByteData.sublistView(head).getUint32(0);
    final end = size.clamp(16, head.length) & ~3;
    final brands = [
      fourcc(8),
      for (var offset = 16; offset + 4 <= end; offset += 4) fourcc(offset),
    ];
    if (brands.contains('avif') || brands.contains('avis')) {
      return StillFormat.avif;
    }
    if (brands.any(_heifBrands.contains)) return StillFormat.heif;
  }
  return StillFormat.unknown;
}
