// SPDX-License-Identifier: AGPL-3.0-only
//
// Stills in any format: what each is from its first bytes, Flutter's own
// formats through Flutter, and the rest through libmpv's software renderer,
// upright. The fixtures are 64×64, the left half red and the right blue.
// Nix's shells put a libmpv on LD_LIBRARY_PATH (flake.nix); its FFmpeg has no
// libjxl, so JPEG XL is left to the FFmpeg SDK's own test.

import 'dart:ffi';
import 'dart:io';
import 'dart:typed_data';
import 'dart:ui' as ui;

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/utils/stills/mpv_stills.dart';
import 'package:noflex/utils/stills/still_format.dart';
import 'package:noflex/utils/stills/stills.dart';

const _fixtures = 'test/fixtures/stills';

Uint8List _bytes(List<int> head) =>
    Uint8List.fromList([...head, ...List.filled(32, 0)]);

Uint8List _ftyp(String major, List<String> compatible) {
  final size = 16 + compatible.length * 4;
  return Uint8List.fromList([
    0, 0, 0, size, //
    ...'ftyp'.codeUnits,
    ...major.codeUnits,
    0, 0, 0, 0,
    for (final brand in compatible) ...brand.codeUnits,
  ]);
}

/// The colour at ([x], [y]) of [image], as (r, g, b).
Future<(int, int, int)> _pixel(ui.Image image, int x, int y) async {
  final data = (await image.toByteData())!;
  final at = (y * image.width + x) * 4;
  return (data.getUint8(at), data.getUint8(at + 1), data.getUint8(at + 2));
}

Matcher _near((int, int, int) colour) => predicate<(int, int, int)>(
  (got) =>
      (got.$1 - colour.$1).abs() < 24 &&
      (got.$2 - colour.$2).abs() < 24 &&
      (got.$3 - colour.$3).abs() < 24,
  'near $colour',
);

const _red = (255, 0, 0);
const _blue = (0, 0, 255);

bool get _haveLibmpv {
  for (final name in ['libmpv.so.2', 'libmpv.so']) {
    try {
      DynamicLibrary.open(name);
      return true;
    } catch (_) {}
  }
  return false;
}

void main() {
  group('sniffStill', () {
    test('knows Flutter’s formats', () {
      expect(sniffStill(_bytes([0xFF, 0xD8, 0xFF, 0xE0])), StillFormat.jpeg);
      expect(
        sniffStill(_bytes([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])),
        StillFormat.png,
      );
      expect(sniffStill(_bytes('GIF89a'.codeUnits)), StillFormat.gif);
      expect(
        sniffStill(
          _bytes([...'RIFF'.codeUnits, 0, 0, 0, 0, ...'WEBP'.codeUnits]),
        ),
        StillFormat.webp,
      );
      for (final format in [
        StillFormat.jpeg,
        StillFormat.png,
        StillFormat.gif,
        StillFormat.webp,
        StillFormat.bmp,
      ]) {
        expect(format.flutterDecodes, isTrue);
      }
    });

    test('tells HEIF from AVIF by their brands', () {
      expect(sniffStill(_ftyp('heic', ['mif1', 'heic'])), StillFormat.heif);
      expect(sniffStill(_ftyp('mif1', ['mif1', 'heic'])), StillFormat.heif);
      expect(sniffStill(_ftyp('avif', ['mif1', 'miaf'])), StillFormat.avif);
      // A MIAF file whose brands name AVIF is AVIF, whatever leads.
      expect(sniffStill(_ftyp('mif1', ['avif', 'mif1'])), StillFormat.avif);
      expect(sniffStill(_ftyp('isom', ['mp41'])), StillFormat.unknown);
      expect(StillFormat.heif.flutterDecodes, isFalse);
      expect(StillFormat.avif.flutterDecodes, isFalse);
    });

    test('knows JPEG XL, bare and boxed, and TIFF', () {
      expect(sniffStill(_bytes([0xFF, 0x0A])), StillFormat.jxl);
      expect(
        sniffStill(
          _bytes([
            0,
            0,
            0,
            0x0C,
            0x4A,
            0x58,
            0x4C,
            0x20,
            0x0D,
            0x0A,
            0x87,
            0x0A,
          ]),
        ),
        StillFormat.jxl,
      );
      expect(sniffStill(_bytes([0x49, 0x49, 0x2A, 0x00])), StillFormat.tiff);
      expect(sniffStill(_bytes([0x4D, 0x4D, 0x00, 0x2A])), StillFormat.tiff);
      expect(sniffStill(Uint8List(0)), StillFormat.unknown);
    });

    test('reads the fixtures for what they are', () {
      Uint8List head(String name) => File('$_fixtures/$name').readAsBytesSync();
      expect(sniffStill(head('halves.png')), StillFormat.png);
      expect(sniffStill(head('halves.heic')), StillFormat.heif);
      expect(sniffStill(head('halves.avif')), StillFormat.avif);
      expect(sniffStill(head('halves.tiff')), StillFormat.tiff);
    });
  });

  test('Flutter’s own formats decode at the size asked', () async {
    final image = (await decodeStill(
      const StillInput.file('$_fixtures/halves.png'),
      maxSide: 32,
    )).image;
    expect((image.width, image.height), (32, 32));
    expect(await _pixel(image, 2, 16), _near(_red));
    expect(await _pixel(image, 29, 16), _near(_blue));
  });

  test('a rotated still comes back upright', () async {
    final image = await stillImage(
      DecodedStill(
        2,
        1,
        90,
        Uint8List.fromList([255, 0, 0, 255, 0, 0, 255, 255]),
      ),
    );
    // Turned a quarter clockwise, the left (red) pixel is on top.
    expect((image.width, image.height), (1, 2));
    expect(await _pixel(image, 0, 0), _near(_red));
    expect(await _pixel(image, 0, 1), _near(_blue));
  });

  group('through libmpv', () {
    for (final name in ['halves.heic', 'halves.avif', 'halves.tiff']) {
      test('decodes $name', () async {
        final image = (await decodeStill(
          StillInput.file('$_fixtures/$name'),
          maxSide: 32,
        )).image;
        expect((image.width, image.height), (32, 32));
        expect(await _pixel(image, 2, 16), _near(_red));
        expect(await _pixel(image, 29, 16), _near(_blue));
      });
    }

    test('decodes from memory, and turns what the file says to', () async {
      final bytes = File('$_fixtures/turned.avif').readAsBytesSync();
      final image = (await decodeStill(
        StillInput.bytes(bytes),
        maxSide: 64,
      )).image;
      // irot: a quarter turn anticlockwise, so the left (red) half is below.
      expect(await _pixel(image, 32, 2), _near(_blue));
      expect(await _pixel(image, 32, 61), _near(_red));
    });

    test('says why it can’t', () async {
      await expectLater(
        MpvStills.instance.decode(
          bytes: Uint8List.fromList(List.filled(64, 7)),
          maxSide: 64,
        ),
        throwsA(isA<StillDecodeError>()),
      );
    });
  }, skip: _haveLibmpv ? false : 'no libmpv on LD_LIBRARY_PATH');
}
