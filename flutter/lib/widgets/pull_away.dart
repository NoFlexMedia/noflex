// SPDX-License-Identifier: AGPL-3.0-only
//
// Dragging a player down to put it away, and a bar up to open it: the video's
// upright page pulled into picture-in-picture or the mini player, and the
// audiobook between its full view and its bar. One set of numbers, so every
// such drag lets go, flings, resists and ticks alike.

import 'dart:math' as math;

import 'package:flutter/services.dart';

abstract final class PullAway {
  /// The share of the drag's extent that, let go past, completes it.
  static const distance = 0.22;

  /// A throw this fast, in logical pixels a second, completes it from
  /// anywhere; one this fast the other way calls it off.
  static const fling = 900.0;

  /// How much of a drag past either end still moves things: they give a
  /// little and slow, rather than stopping dead.
  static const _give = 0.55;

  /// [overshoot] pixels past an end, as far as it shows: less the further
  /// it goes, never more than a quarter of [extent].
  static double rubberBand(double overshoot, double extent) {
    if (overshoot <= 0 || extent <= 0) return 0;
    final limit = extent / 4;
    return limit * (1 - 1 / (overshoot * _give / limit + 1));
  }

  /// Whether a drag [pulled] pixels of [extent], let go at [velocity] (in the
  /// drag's own direction, pixels a second), completes.
  static bool completes({
    required double pulled,
    required double extent,
    required double velocity,
  }) => velocity > fling || (pulled > extent * distance && velocity > -fling);

  /// The tick a drag gives as it crosses [distance] either way, so the viewer
  /// feels where letting go changes what happens.
  static void crossed() => HapticFeedback.selectionClick();

  /// Whether going from [before] to [after] pixels crossed [distance] of
  /// [extent].
  static bool crosses(double before, double after, double extent) {
    final at = extent * distance;
    return (before - at).sign != (after - at).sign &&
        math.max(before, after) > 0;
  }
}
