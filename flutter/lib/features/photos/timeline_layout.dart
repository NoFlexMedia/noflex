// SPDX-License-Identifier: AGPL-3.0-only
//
// The timeline as one list of fixed-height rows: a month's heading, a day's
// heading and its justified rows, or rows standing in for a month not read
// yet. Every row's
// height is known up front, so the scrubber can jump anywhere at once and a
// list builds only what's near the screen.

import 'package:flutter/foundation.dart';
import 'package:flutter/painting.dart' show Offset;

import 'justify.dart';
import 'photo_models.dart';

const timelineHeading = 52.0;
const timelineSpacing = 28.0;
const timelineGap = 4.0;
const dayHeading = 34.0;

/// Between one day's last row (which ends in [timelineGap]) and the next.
const daySpacing = 10.0;

/// Row height to aim for, by width.
double timelineTarget(double width) =>
    width >= 1100 ? 220 : (width >= 640 ? 170 : 112);

@immutable
sealed class TimelineEntry {
  const TimelineEntry(this.month, this.extent);
  final TimelineMonth month;
  final double extent;
}

class MonthHeading extends TimelineEntry {
  const MonthHeading(super.month, super.extent, {required this.first});
  final bool first;
}

/// A day within a month, which picks all of its photos at once.
class DayHeading extends TimelineEntry {
  const DayHeading(
    super.month,
    super.extent, {
    required this.day,
    required this.ids,
    required this.first,
  });

  /// `YYYY-MM-DD`.
  final String day;

  /// The library's photos in it, for picking the day.
  final List<String> ids;
  final bool first;
}

class PhotoRow extends TimelineEntry {
  const PhotoRow(super.month, super.extent, this.row);
  final JustifiedRow<PhotoItem> row;
}

/// A row of a month not read yet; drawing it asks for the month.
class PendingRow extends TimelineEntry {
  const PendingRow(super.month, super.extent);
}

/// A month that couldn't be read.
class FailedRow extends TimelineEntry {
  const FailedRow(super.month, super.extent);
}

/// A month's photos as days, each justified on its own.
typedef DayRows = ({
  String day,
  List<String> ids,
  List<JustifiedRow<PhotoItem>> rows,
});

@immutable
class TimelineLayout {
  const TimelineLayout(
    this.entries,
    this.starts,
    this.height, [
    this.tops = const [],
  ]);

  final List<TimelineEntry> entries;

  /// Where each entry begins, from the top of the list.
  final List<double> tops;

  /// Where each month begins, from the top of the list.
  final Map<String, double> starts;
  final double height;

  static const empty = TimelineLayout([], {}, 0);
}

/// [items] (newest first) grouped into days in order, each justified.
List<DayRows> layoutDays(List<PhotoItem> items, double width, double target) {
  final groups = <(String, List<PhotoItem>)>[];
  for (final item in items) {
    final day = dayKeyOf(item);
    if (groups.isNotEmpty && groups.last.$1 == day) {
      groups.last.$2.add(item);
    } else {
      groups.add((day, [item]));
    }
  }
  return [
    for (final (day, photos) in groups)
      (
        day: day,
        ids: [
          for (final photo in photos)
            if (photo is RemotePhoto) photo.workId,
        ],
        rows: justify(
          photos,
          (item) => item.aspectRatio,
          width: width,
          target: target,
          gap: timelineGap,
        ),
      ),
  ];
}

/// Months laid out at [width]. Justifying is the costly part, so a month
/// whose photos haven't changed keeps its rows from [previous] layouts.
TimelineLayout layoutTimeline(
  List<TimelineMonth> months,
  double width, {
  Map<Object, List<DayRows>>? cache,
}) {
  final target = timelineTarget(width);
  final entries = <TimelineEntry>[];
  final tops = <double>[];
  final starts = <String, double>{};
  var top = 0.0;
  void add(TimelineEntry entry) {
    entries.add(entry);
    tops.add(top);
    top += entry.extent;
  }

  for (final (index, month) in months.indexed) {
    starts[month.month] = top;
    add(
      MonthHeading(
        month,
        timelineHeading + (index == 0 ? 0 : timelineSpacing),
        first: index == 0,
      ),
    );
    final items = month.items;
    if (items != null) {
      final key = (items, width);
      final days = cache?[key] ?? layoutDays(items, width, target);
      cache?[key] = days;
      for (final (index, day) in days.indexed) {
        add(
          DayHeading(
            month,
            dayHeading + (index == 0 ? 0 : daySpacing),
            day: day.day,
            ids: day.ids,
            first: index == 0,
          ),
        );
        for (final row in day.rows) {
          add(PhotoRow(month, row.height + timelineGap, row));
        }
      }
    } else if (month.error != null) {
      add(FailedRow(month, target));
    } else {
      final count = estimateRows(
        month.count,
        width: width,
        target: target,
        gap: timelineGap,
      );
      // About one day for every six photos, until the days are known.
      final days = (month.count / 6).round().clamp(1, 1 << 20);
      final perRow = days * (dayHeading + daySpacing) / count;
      for (var i = 0; i < count; i++) {
        add(PendingRow(month, target + timelineGap + perRow));
      }
    }
  }
  return TimelineLayout(entries, starts, top, tops);
}

/// The entry at [y] down the list.
int? entryAt(TimelineLayout layout, double y) {
  final tops = layout.tops;
  if (tops.isEmpty || y < 0 || y >= layout.height) return null;
  var low = 0;
  var high = tops.length - 1;
  while (low < high) {
    final mid = (low + high + 1) >> 1;
    if (tops[mid] <= y) {
      low = mid;
    } else {
      high = mid - 1;
    }
  }
  return low;
}

/// The photo under [at] (list coordinates), or the nearest one in its row
/// when [at] falls between two; null over a heading or a pending row.
PhotoItem? itemAt(TimelineLayout layout, Offset at) {
  final index = entryAt(layout, at.dy);
  if (index == null) return null;
  final entry = layout.entries[index];
  if (entry is! PhotoRow) return null;
  PlacedTile<PhotoItem>? nearest;
  var distance = double.infinity;
  for (final tile in entry.row.tiles) {
    if (at.dx >= tile.x && at.dx <= tile.x + tile.width) return tile.item;
    final away = at.dx < tile.x ? tile.x - at.dx : at.dx - tile.x - tile.width;
    if (away < distance) {
      distance = away;
      nearest = tile;
    }
  }
  return nearest?.item;
}

/// The month at [offset] down the list.
String? monthAt(TimelineLayout layout, double offset) {
  String? found;
  for (final MapEntry(:key, :value) in layout.starts.entries) {
    if (value <= offset) {
      found = key;
    } else {
      break;
    }
  }
  return found;
}
