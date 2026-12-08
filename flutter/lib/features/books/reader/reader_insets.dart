// SPDX-License-Identifier: AGPL-3.0-only
//
// What the reader keeps clear of: a camera's hole in the screen, and the
// system bars while its chrome shows. A book is laid out once for reading
// with the bars hidden, so its pages clear only what never moves; the chrome
// comes and goes with the bars and clears them too.

import 'dart:math' as math;
import 'dart:ui' show DisplayFeature, DisplayFeatureType;

import 'package:flutter/foundation.dart';
import 'package:flutter/widgets.dart';

/// The strip along each edge a display cutout takes, from the cutouts'
/// bounds in [features]: a hole at the top of a phone held upright, at a side
/// when it's turned.
EdgeInsets cutoutInsets(Size size, List<DisplayFeature> features) {
  var insets = EdgeInsets.zero;
  for (final feature in features) {
    if (feature.type != DisplayFeatureType.cutout) continue;
    final b = feature.bounds;
    // The edge it's nearest is the one it eats into.
    final edges = [
      (b.top, EdgeInsets.only(top: b.bottom)),
      (b.left, EdgeInsets.only(left: b.right)),
      (size.width - b.right, EdgeInsets.only(right: size.width - b.left)),
      (size.height - b.bottom, EdgeInsets.only(bottom: size.height - b.top)),
    ]..sort((x, y) => x.$1.compareTo(y.$1));
    insets = _max(insets, edges.first.$2);
  }
  return insets;
}

/// What a page's words and running heads keep clear of.
///
/// Android's `viewPadding` holds the system bars only while they show, so it
/// changes with every tap that brings the chrome up; laying the book out to
/// it would move the words each time. Its cutouts never move, and Android
/// reports them as display features. Elsewhere the safe area holds still
/// when the bars hide (an iPhone's notch stays in it), so it's used whole.
///
/// Reads only the size, display features and view padding, so a keyboard
/// coming and going doesn't rebuild what calls it.
EdgeInsets readerPageInsets(BuildContext context) {
  final cutouts = cutoutInsets(
    MediaQuery.sizeOf(context),
    MediaQuery.displayFeaturesOf(context),
  );
  if (defaultTargetPlatform == TargetPlatform.android) return cutouts;
  return _max(MediaQuery.viewPaddingOf(context), cutouts);
}

/// What the chrome (the bars along the top and foot) keeps clear of: the
/// system bars while they show and the cutout always. `viewPadding`, not
/// `padding`, which the keyboard eats into.
EdgeInsets readerChromeInsets(BuildContext context) =>
    _max(MediaQuery.viewPaddingOf(context), readerPageInsets(context));

EdgeInsets _max(EdgeInsets a, EdgeInsets b) => EdgeInsets.fromLTRB(
  math.max(a.left, b.left),
  math.max(a.top, b.top),
  math.max(a.right, b.right),
  math.max(a.bottom, b.bottom),
);
