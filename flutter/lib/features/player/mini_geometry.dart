// SPDX-License-Identifier: AGPL-3.0-only
//
// Where the floating mini player sits and how big it may get. Kept apart from
// the widget so the placing and clamping can be tested without a window.

import 'dart:math' as math;
import 'dart:ui';

import 'package:flutter/foundation.dart';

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

/// Let go this close to an edge, the card sits against it.
const miniSnap = 24.0;

/// Where the card sits: anywhere in the area, held by the [corner] it's
/// nearest and its [inset] from that corner's two edges. So a narrower window
/// keeps it against the edges it was near, and its handle grows it away from
/// that corner.
@immutable
class MiniPlace {
  const MiniPlace(this.corner, [this.inset = Offset.zero]);

  final MiniCorner corner;
  final Offset inset;

  @override
  bool operator ==(Object other) =>
      other is MiniPlace && other.corner == corner && other.inset == inset;

  @override
  int get hashCode => Object.hash(corner, inset);
}

/// The card's top left at [place] in [area], kept inside it.
Offset miniOrigin(MiniPlace place, Size card, Rect area) {
  final corner = place.corner;
  final x = corner.left
      ? area.left + place.inset.dx
      : area.right - card.width - place.inset.dx;
  final y = corner.top
      ? area.top + place.inset.dy
      : area.bottom - card.height - place.inset.dy;
  return Offset(
    x.clamp(area.left, math.max(area.left, area.right - card.width)),
    y.clamp(area.top, math.max(area.top, area.bottom - card.height)),
  );
}

/// Where a card let go with its center at [point] stays: there, inside
/// [area], and against an edge it's within [miniSnap] of.
MiniPlace placeMini(Offset point, Size card, Rect area) {
  final corner = nearestCorner(point, area);
  // As if held by the top left, then measured from the corner's own edges.
  final origin = miniOrigin(
    MiniPlace(
      MiniCorner.topLeft,
      point - card.center(Offset.zero) - area.topLeft,
    ),
    card,
    area,
  );
  double snap(double inset) => inset < miniSnap ? 0 : inset;
  return MiniPlace(
    corner,
    Offset(
      snap(
        corner.left
            ? origin.dx - area.left
            : area.right - card.width - origin.dx,
      ),
      snap(
        corner.top
            ? origin.dy - area.top
            : area.bottom - card.height - origin.dy,
      ),
    ),
  );
}

/// The corner of [area] a card centered on [point] is held by.
MiniCorner nearestCorner(Offset point, Rect area) {
  final left = point.dx < area.center.dx;
  final top = point.dy < area.center.dy;
  return top
      ? (left ? MiniCorner.topLeft : MiniCorner.topRight)
      : (left ? MiniCorner.bottomLeft : MiniCorner.bottomRight);
}
