// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos found some other way than a timeline scope (a person's, a place's,
// a dot on the map), laid out as the timeline lays out its own.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/photo_models.dart';
import 'package:noflex/features/photos/photo_set.dart';

RemotePhoto photo(String id, DateTime takenAt, {String? month}) => RemotePhoto(
  workId: id,
  takenAt: takenAt,
  takenMonth: month,
  isVideo: false,
  thumbUrl: '/t/$id',
);

void main() {
  test('a set is laid out by month, newest first, all of it at once', () {
    final set = PhotoSet();
    set.show([
      photo('old', DateTime.utc(2024, 3, 2), month: '2024-03'),
      photo('new', DateTime.utc(2026, 7, 9), month: '2026-07'),
      photo('newer', DateTime.utc(2026, 7, 20), month: '2026-07'),
      // A month the server didn't name comes from when it was taken.
      photo('unnamed', DateTime(2025, 1, 15)),
    ]);
    final timeline = set.timeline;
    expect(timeline.loaded.value, isTrue);
    expect(
      [for (final month in timeline.months.value) month.month],
      ['2026-07', '2025-01', '2024-03'],
    );
    expect(timeline.total.value, 4);
    // Every photo is read, so the viewer steps through the whole set.
    expect(timeline.order.value, ['newer', 'new', 'unnamed', 'old']);
    set.dispose();
  });

  test('showing a set again lets go of picks that left it', () {
    final set = PhotoSet();
    set.show([
      photo('a', DateTime.utc(2026, 7, 9), month: '2026-07'),
      photo('b', DateTime.utc(2026, 7, 8), month: '2026-07'),
    ]);
    final selection = set.controller.selection;
    selection.ids.value = {'a', 'b'};
    set.show([photo('b', DateTime.utc(2026, 7, 8), month: '2026-07')]);
    expect(selection.ids.value, {'b'});
    expect(set.timeline.order.value, ['b']);
    set.dispose();
  });
}
