// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/justify.dart';
import 'package:noflex/features/photos/photo_models.dart';
import 'package:noflex/features/photos/thumbhash.dart';
import 'package:noflex/features/photos/timeline_layout.dart';

RemotePhoto photo(String id, double aspect, {DateTime? at, String? device}) =>
    RemotePhoto(
      workId: id,
      takenAt: at ?? DateTime.utc(2026, 7, 5),
      isVideo: false,
      aspectRatio: aspect,
      deviceAssetId: device,
    );

void main() {
  group('justify', () {
    test('every full row fills the width exactly', () {
      final items = [
        for (var i = 0; i < 40; i++) photo('$i', [1.5, 0.75, 1.0, 1.78][i % 4]),
      ];
      final rows = justify(
        items,
        (item) => item.aspectRatio,
        width: 400,
        target: 112,
        gap: 4,
      );
      expect(rows.expand((row) => row.tiles).length, 40);
      for (final row in rows.take(rows.length - 1)) {
        final last = row.tiles.last;
        expect(last.x + last.width, closeTo(400, 0.001));
        // Near the target, not stretched to fill.
        expect(row.height, inInclusiveRange(112 * 0.6, 112 * 1.6));
      }
    });

    test('a short last row keeps the target height', () {
      final rows = justify(
        [photo('a', 1)],
        (item) => item.aspectRatio,
        width: 1000,
        target: 200,
        gap: 4,
      );
      expect(rows.single.height, 200);
      expect(rows.single.tiles.single.width, 200);
    });

    test('a panorama is cropped so it can’t swallow a row', () {
      final rows = justify(
        [photo('pano', 12), photo('b', 1)],
        (item) => item.aspectRatio,
        width: 2000,
        target: 200,
        gap: 4,
      );
      expect(rows.first.tiles.first.width, lessThanOrEqualTo(2.6 * 200));
    });
  });

  group('timeline', () {
    test('a month not read yet stands in at its estimated height', () {
      final layout = layoutTimeline([
        const TimelineMonth(month: '2026-07', count: 30, items: null),
        TimelineMonth(month: '2026-06', count: 1, items: [photo('a', 1)]),
      ], 400);
      expect(layout.entries.first, isA<MonthHeading>());
      final pending = layout.entries.whereType<PendingRow>().length;
      expect(pending, estimateRows(30, width: 400, target: 112, gap: 4));
      expect(layout.starts['2026-07'], 0);
      expect(
        layout.starts['2026-06'],
        timelineHeading + pending * (112 + timelineGap),
      );
      expect(monthAt(layout, layout.starts['2026-06']! + 1), '2026-06');
    });

    test('device photos merge in, once each', () {
      final remote = [
        RemoteMonth(
          month: '2026-07',
          count: 1,
          assets: [
            photo('a', 1, at: DateTime(2026, 7, 5, 12), device: 'device-1'),
          ],
        ),
      ];
      final local = [
        LocalPhoto(
          assetId: 'device-1',
          takenAt: DateTime(2026, 7, 5, 12),
          isVideo: false,
        ),
        LocalPhoto(
          assetId: 'device-2',
          takenAt: DateTime(2026, 7, 6, 12),
          isVideo: false,
        ),
        LocalPhoto(
          assetId: 'device-3',
          takenAt: DateTime(2025, 1, 2, 12),
          isVideo: true,
        ),
      ];
      final months = mergeTimeline(remote, local);
      expect([for (final month in months) month.month], ['2026-07', '2025-01']);
      expect(
        [for (final item in months.first.items!) item.key],
        ['l:device-2', 'r:a'],
      );
      expect(months.first.count, 2);
      expect(months.last.items!.single.key, 'l:device-3');
    });

    test('a month the library hasn’t sent yet waits for it', () {
      final months = mergeTimeline(
        [const RemoteMonth(month: '2026-07', count: 4)],
        [
          LocalPhoto(
            assetId: 'x',
            takenAt: DateTime(2026, 7, 9),
            isVideo: false,
          ),
        ],
      );
      expect(months.single.items, isNull);
      expect(months.single.count, 5);
    });
  });

  test('ThumbHashes decode as the web decodes them', () {
    // Sizes and corner pixels from `web/src/lib/photos/thumbhash.ts`.
    const golden = {
      '1QcSHQRnh493V4dIh4eXh1h4kJUI': (
        23,
        32,
        [64, 78, 113, 255, 67, 80, 115, 255],
        [0, 4, 40, 255],
      ),
      '3OcRJYB4d3h/iIeHeEh3eIhw+j3A': (
        32,
        23,
        [125, 137, 159, 255, 125, 137, 160, 255],
        [87, 99, 46, 255],
      ),
      'YJqGPQw7sFlslqhFafSE+Q6oJ1h2iHB2Rw==': (
        32,
        32,
        [229, 75, 52, 0, 227, 76, 54, 0],
        [255, 137, 0, 0],
      ),
    };
    for (final MapEntry(key: hash, value: (width, height, first, last))
        in golden.entries) {
      final decoded = decodeThumbHash(base64.decode(hash))!;
      expect((decoded.width, decoded.height), (width, height), reason: hash);
      expect(decoded.rgba.sublist(0, 8), first, reason: hash);
      expect(decoded.rgba.sublist(decoded.rgba.length - 4), last, reason: hash);
    }
  });
}
