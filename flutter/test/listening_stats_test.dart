// SPDX-License-Identifier: AGPL-3.0-only
//
// Your listening's series and words, as `web/tests/musicStats.test.mjs`
// holds the web's and the TV's.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/listening_stats.dart';

/// [count] local days from 2026-01-01, each heard [listens] times for a
/// minute a listen.
List<ListeningPoint> _days(int count, {int listens = 1}) => [
  for (var index = 0; index < count; index++)
    (
      start: DateTime(2026, 1, 1 + index),
      listens: listens,
      listenedMs: listens * 60000,
    ),
];

void main() {
  test('a month or less is a bar a day', () {
    final series = listeningSeries(_days(31));
    expect(series.bucket, 'DAY');
    expect(series.points, hasLength(31));
  });

  test('a year is a bar a week, each from its first day, the last short', () {
    final series = listeningSeries(_days(366));
    expect(series.bucket, 'WEEK');
    expect(series.points, hasLength(53));
    expect(series.points[1].start, DateTime(2026, 1, 8));
    expect(series.points.first.listens, 7);
    expect(series.points.last.listens, 366 - 52 * 7);
    expect(
      series.points.fold(0, (sum, point) => sum + point.listenedMs),
      366 * 60000,
      reason: 'nothing is lost between bars',
    );
  });

  test('longer than a year is a calendar month a bar', () {
    final series = listeningSeries(_days(500));
    expect(series.bucket, 'MONTH');
    expect(series.points.first.listens, 31);
    expect(series.points[1].start, DateTime(2026, 2, 1));
    expect(series.points[1].listens, 28);
  });

  test(
    'time listened reads in minutes, then hours and minutes, then hours',
    () {
      expect(listenedTime(0), '0 min');
      expect(listenedTime(20000), '<1 min');
      expect(listenedTime(45 * 60000), '45 min');
      expect(listenedTime(200 * 60000), '3 h 20 min');
      expect(listenedTime(180 * 60000), '3 h');
      expect(listenedTime((1234.4 * 3600000).round()), '1,234 h');
      expect(listensLabel(1), '1 listen');
      expect(listensLabel(1200), '1,200 listens');
    },
  );
}
