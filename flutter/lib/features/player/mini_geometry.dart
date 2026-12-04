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

/// The card's width, between [miniMinWidth] and the smaller of [miniMaxWidth],
/// 60% of the [window] and the [room] it has to sit in. Height follows at 16:9,
/// so a short window caps it too.
double clampMiniWidth(
  double width, {
  required double window,
  required Size room,
}) {
  final most = [
    miniMaxWidth,
    window * 0.6,
    room.width,
    room.height * miniAspect,
  ].reduce(math.min);
  return width.clamp(math.min(miniMinWidth, most), most).toDouble();
}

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
