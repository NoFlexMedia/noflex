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
      // Five days' headings are guessed for thirty photos, spread across
      // the stand-in rows.
      expect(
        layout.starts['2026-06'],
        closeTo(
          timelineHeading +
              pending * (112 + timelineGap) +
              5 * (dayHeading + daySpacing),
          0.001,
        ),
      );
      expect(monthAt(layout, layout.starts['2026-06']! + 1), '2026-06');
    });

    test('a month read is grouped by day, each day picking its own', () {
      final items = [
        photo('a', 1, at: DateTime(2026, 7, 9, 20)),
        photo('b', 1, at: DateTime(2026, 7, 9, 8)),
        photo('c', 1, at: DateTime(2026, 7, 4, 12)),
      ];
      final layout = layoutTimeline([
        TimelineMonth(month: '2026-07', count: 3, items: items),
      ], 400);
      final days = layout.entries.whereType<DayHeading>().toList();
      expect([for (final day in days) day.day], ['2026-07-09', '2026-07-04']);
      expect(days.first.ids, ['a', 'b']);
      expect(days.last.ids, ['c']);
      // The second day's heading leaves room above it; the first doesn't.
      expect(days.first.extent, dayHeading);
      expect(days.last.extent, dayHeading + daySpacing);
      expect(layout.tops.length, layout.entries.length);
      expect(
        layout.height,
        layout.entries.fold<double>(0, (sum, entry) => sum + entry.extent),
      );
    });

    test('a day is the one where it was taken, when the camera said', () {
      // 23:30 in UTC+9 is still the 5th there, whatever the device's zone.
      final late = RemotePhoto(
        workId: 'x',
        takenAt: DateTime.utc(2026, 7, 5, 14, 30),
        takenOffsetMinutes: 9 * 60,
        isVideo: false,
      );
      expect(dayKeyOf(late), '2026-07-05');
      // And its time reads as that clock did, for the viewer's title.
      final at = takenLocal(late);
      expect((at.day, at.hour, at.minute), (5, 23, 30));
    });

    test('a point in the list finds the photo under it, or the nearest', () {
      final items = [photo('a', 1), photo('b', 1), photo('c', 1)];
      final layout = layoutTimeline([
        TimelineMonth(month: '2026-07', count: 3, items: items),
      ], 400);
      final index = layout.entries.indexWhere((entry) => entry is PhotoRow);
      final row = layout.entries[index] as PhotoRow;
      final y = layout.tops[index] + 10;
      final second = row.row.tiles[1];
      expect(
        (itemAt(layout, Offset(second.x + 5, y)) as RemotePhoto?)?.workId,
        'b',
      );
      // Past the last tile in the row: the last one.
      expect((itemAt(layout, Offset(399, y)) as RemotePhoto?)?.workId, 'c');
      // Over a heading: nothing.
      expect(itemAt(layout, const Offset(5, 5)), isNull);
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
