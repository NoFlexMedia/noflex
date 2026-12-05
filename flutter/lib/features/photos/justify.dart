// SPDX-License-Identifier: AGPL-3.0-only
//
// Justified rows, as the web lays them out (`web/src/lib/photos/layout.ts`):
// each row fills the width exactly, at about the target height, keeping every
// picture's shape.

import 'dart:math' as math;

class PlacedTile<T> {
  const PlacedTile(this.item, this.x, this.width);
  final T item;
  final double x;
  final double width;
}

class JustifiedRow<T> {
  const JustifiedRow(this.height, this.tiles);
  final double height;
  final List<PlacedTile<T>> tiles;
}

/// Very wide or tall pictures are cropped to these, so one can't swallow a row.
const _minAspect = 0.5;
const _maxAspect = 2.6;

double _clampAspect(double? aspect) =>
    (aspect == null || aspect <= 0 ? 1.0 : aspect).clamp(
      _minAspect,
      _maxAspect,
    );

List<JustifiedRow<T>> justify<T>(
  List<T> items,
  double? Function(T item) aspectOf, {
  required double width,
  required double target,
  required double gap,
}) {
  final rows = <JustifiedRow<T>>[];
  var row = <(T, double)>[];
  var sum = 0.0;
  void flush(double height) {
    var x = 0.0;
    final tiles = <PlacedTile<T>>[];
    for (var i = 0; i < row.length; i++) {
      final (item, aspect) = row[i];
      // The last tile takes what rounding left, so the right edge is straight.
      final w = i == row.length - 1 && height != target
          ? math.max(1.0, width - x)
          : (aspect * height).roundToDouble();
      tiles.add(PlacedTile(item, x, w));
      x += w + gap;
    }
    rows.add(JustifiedRow(height, tiles));
    row = [];
    sum = 0;
  }

  double fillOf(int count, double aspects) =>
      (width - gap * (count - 1)) / aspects;

  for (final item in items) {
    final aspect = _clampAspect(aspectOf(item));
    final fill = fillOf(row.length + 1, sum + aspect);
    if (fill <= target && row.isNotEmpty) {
      // Break where the row comes nearest the target: before this one, a
      // little taller, or with it, a little shorter.
      final without = fillOf(row.length, sum);
      if (without - target < target - fill) {
        flush(without.roundToDouble());
        row.add((item, aspect));
        sum = aspect;
        continue;
      }
    }
    row.add((item, aspect));
    sum += aspect;
    if (fill <= target) flush(fill.roundToDouble());
  }
  if (row.isNotEmpty) flush(target);
  return rows;
}

/// How many rows a month of [count] takes before its pictures are known.
int estimateRows(
  int count, {
  required double width,
  required double target,
  required double gap,
}) {
  final perRow = math.max(1.0, (width + gap) / (target * 1.3 + gap));
  return (count / perRow).ceil();
}
