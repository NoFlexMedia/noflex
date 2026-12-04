// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the floating mini player sits and how big it may get. Kept apart from
// the widget so the snapping and clamping can be tested without a window.

import 'dart:math' as math;
import 'dart:ui';

enum MiniCorner {
  topLeft,
  topRight,
  bottomLeft,
  bottomRight;

  bool get left => this == topLeft || this == bottomLeft;
  bool get top => this == topLeft || this == topRight;

  static MiniCorner parse(String? name) => MiniCorner.values.firstWhere(
    (corner) => corner.name == name,
    orElse: () => bottomRight,
  );
}

const miniMinWidth = 240.0;
const miniMaxWidth = 720.0;
const miniDefaultWidth = 360.0;
const miniAspect = 16 / 9;

/// A phone's card may be smaller, and as wide as the room it has.
const miniCompactMinWidth = 160.0;

/// Where a card starts before the viewer has sized it: on a phone, a little
/// over half the window.
double miniStartWidth({required double window, required bool compact}) =>
    compact ? window * 0.55 : miniDefaultWidth;

/// The card's width. On wider windows, between [miniMinWidth] and the smaller
/// of [miniMaxWidth] and 60% of the [window]; on a [compact] one, from
/// [miniCompactMinWidth] up. Either way it fits the [room] it has to sit in,
/// and height follows at 16:9, so a short window caps it too.
double clampMiniWidth(
  double width, {
  required double window,
  required Size room,
  bool compact = false,
}) {
  final most = [
    if (!compact) ...[miniMaxWidth, window * 0.6],
    room.width,
    room.height * miniAspect,
  ].reduce(math.min);
  final least = compact ? miniCompactMinWidth : miniMinWidth;
  return width.clamp(math.min(least, most), most).toDouble();
}

/// Whether a card let go with its center at [point] was thrown past a side or
/// the bottom of [area], which puts it away. The top is the status bar's.
bool flungAway(Offset point, Rect area) =>
    point.dx < area.left || point.dx > area.right || point.dy > area.bottom;

/// The card's top left when it sits in [corner] of [area].
Offset miniOrigin(MiniCorner corner, Size card, Rect area) => Offset(
  corner.left ? area.left : area.right - card.width,
  corner.top ? area.top : area.bottom - card.height,
);

/// The corner of [area] a card centered on [point] settles into.
MiniCorner nearestCorner(Offset point, Rect area) {
  final left = point.dx < area.center.dx;
  final top = point.dy < area.center.dy;
  return top
      ? (left ? MiniCorner.topLeft : MiniCorner.topRight)
      : (left ? MiniCorner.bottomLeft : MiniCorner.bottomRight);
}
