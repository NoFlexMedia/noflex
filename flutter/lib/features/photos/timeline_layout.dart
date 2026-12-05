// SPDX-License-Identifier: AGPL-3.0-only
//
// The timeline as one list of fixed-height rows: a month's heading, its
// justified rows, or rows standing in for a month not read yet. Every row's
// height is known up front, so the scrubber can jump anywhere at once and a
// list builds only what's near the screen.

import 'package:flutter/foundation.dart';

import 'justify.dart';
import 'photo_models.dart';

const timelineHeading = 52.0;
const timelineSpacing = 28.0;
const timelineGap = 4.0;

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

@immutable
class TimelineLayout {
  const TimelineLayout(this.entries, this.starts, this.height);

  final List<TimelineEntry> entries;

  /// Where each month begins, from the top of the list.
  final Map<String, double> starts;
  final double height;

  static const empty = TimelineLayout([], {}, 0);
}

/// Months laid out at [width]. Justifying is the costly part, so a month
/// whose photos haven't changed keeps its rows from [previous] layouts.
TimelineLayout layoutTimeline(
  List<TimelineMonth> months,
  double width, {
  Map<Object, List<JustifiedRow<PhotoItem>>>? cache,
}) {
  final target = timelineTarget(width);
  final entries = <TimelineEntry>[];
  final starts = <String, double>{};
  var top = 0.0;
  for (final (index, month) in months.indexed) {
    starts[month.month] = top;
    final heading = MonthHeading(
      month,
      timelineHeading + (index == 0 ? 0 : timelineSpacing),
      first: index == 0,
    );
    entries.add(heading);
    top += heading.extent;
    final items = month.items;
    if (items != null) {
      final key = (items, width);
      final rows =
          cache?[key] ??
          justify(
            items,
            (item) => item.aspectRatio,
            width: width,
            target: target,
            gap: timelineGap,
          );
      cache?[key] = rows;
      for (final row in rows) {
        entries.add(PhotoRow(month, row.height + timelineGap, row));
        top += row.height + timelineGap;
      }
    } else if (month.error != null) {
      entries.add(FailedRow(month, target));
      top += target;
    } else {
      final count = estimateRows(
        month.count,
        width: width,
        target: target,
        gap: timelineGap,
      );
      for (var i = 0; i < count; i++) {
        entries.add(PendingRow(month, target + timelineGap));
        top += target + timelineGap;
      }
    }
  }
  return TimelineLayout(entries, starts, top);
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
