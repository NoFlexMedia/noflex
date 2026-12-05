// SPDX-License-Identifier: AGPL-3.0-only
//
// A photo's edit recipe, as the server keeps it (`PhotoEditRecipe`), and the
// geometry the editor needs to change it: a port of the web's
// `web/src/lib/photos/edit/recipe.ts`. What each field does to the pixels is
// defined once, in `backend/crates/noflex-server/src/photos/edit.rs`;
// `shaders/photo_edit.frag` draws it the same way.

import 'dart:convert';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';

import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/fragments/__generated__/photo_edit_fields.data.gql.dart';

@immutable
class Crop {
  const Crop(this.x, this.y, this.width, this.height);
  final double x;
  final double y;
  final double width;
  final double height;

  @override
  bool operator ==(Object other) =>
      other is Crop &&
      other.x == x &&
      other.y == y &&
      other.width == width &&
      other.height == height;

  @override
  int get hashCode => Object.hash(x, y, width, height);

  @override
  String toString() => 'Crop($x, $y, $width, $height)';
}

const full = Crop(0, 0, 1, 1);
const maxStraighten = 45.0;
const _minCrop = 0.02;

/// Tone and colour, each from -1 to 1 with 0 leaving the picture as it was.
@immutable
class Adjustments {
  const Adjustments({
    this.exposure = 0,
    this.contrast = 0,
    this.highlights = 0,
    this.shadows = 0,
    this.saturation = 0,
    this.warmth = 0,
    this.tint = 0,
    this.vignette = 0,
  });

  factory Adjustments.fromMap(Map<String, double> values) => Adjustments(
    exposure: values['exposure'] ?? 0,
    contrast: values['contrast'] ?? 0,
    highlights: values['highlights'] ?? 0,
    shadows: values['shadows'] ?? 0,
    saturation: values['saturation'] ?? 0,
    warmth: values['warmth'] ?? 0,
    tint: values['tint'] ?? 0,
    vignette: values['vignette'] ?? 0,
  );

  final double exposure;
  final double contrast;
  final double highlights;
  final double shadows;
  final double saturation;
  final double warmth;
  final double tint;
  final double vignette;

  Map<String, double> toMap() => {
    'exposure': exposure,
    'contrast': contrast,
    'highlights': highlights,
    'shadows': shadows,
    'saturation': saturation,
    'warmth': warmth,
    'tint': tint,
    'vignette': vignette,
  };

  double operator [](String key) => toMap()[key]!;

  Adjustments withValue(String key, double value) =>
      Adjustments.fromMap({...toMap(), key: value});
}

const neutral = Adjustments();

const adjustmentLabels = [
  ('exposure', 'Exposure'),
  ('contrast', 'Contrast'),
  ('highlights', 'Highlights'),
  ('shadows', 'Shadows'),
  ('saturation', 'Saturation'),
  ('warmth', 'Warmth'),
  ('tint', 'Tint'),
  ('vignette', 'Vignette'),
];

/// Presets of the adjustments, the web's: picking one sets them, and the
/// sliders carry on from there.
@immutable
class EditFilter {
  const EditFilter(this.id, this.label, this.adjustments);
  final String id;
  final String label;
  final Adjustments adjustments;
}

const editFilters = [
  EditFilter(
    'vivid',
    'Vivid',
    Adjustments(contrast: 0.2, saturation: 0.35, shadows: 0.1),
  ),
  EditFilter(
    'warm',
    'Warm',
    Adjustments(warmth: 0.45, saturation: 0.1, highlights: -0.1),
  ),
  EditFilter(
    'cool',
    'Cool',
    Adjustments(warmth: -0.45, tint: -0.1, contrast: 0.1),
  ),
  EditFilter(
    'fade',
    'Fade',
    Adjustments(contrast: -0.35, shadows: 0.4, saturation: -0.2),
  ),
  EditFilter('mono', 'Mono', Adjustments(saturation: -1, contrast: 0.15)),
  EditFilter(
    'noir',
    'Noir',
    Adjustments(saturation: -1, contrast: 0.55, shadows: -0.3, vignette: 0.5),
  ),
  EditFilter(
    'vintage',
    'Vintage',
    Adjustments(
      warmth: 0.3,
      tint: 0.15,
      contrast: -0.15,
      saturation: -0.3,
      vignette: 0.35,
    ),
  ),
];

/// A video's kept span, in milliseconds; a null end runs to the end.
@immutable
class Trim {
  const Trim(this.startMs, this.endMs);
  final int startMs;
  final int? endMs;

  @override
  bool operator ==(Object other) =>
      other is Trim && other.startMs == startMs && other.endMs == endMs;

  @override
  int get hashCode => Object.hash(startMs, endMs);
}

@immutable
class Recipe {
  const Recipe({
    this.rotate = 0,
    this.flipHorizontal = false,
    this.flipVertical = false,
    this.straighten = 0,
    this.crop,
    this.adjustments = neutral,
    this.filter,
    this.trim,
  });

  /// What the server sent, filling in what it left out.
  factory Recipe.fromServer(GPhotoEditFields_recipe? recipe) {
    if (recipe == null) return const Recipe();
    final crop = recipe.crop;
    final a = recipe.adjustments;
    final trim = recipe.trim;
    return Recipe(
      rotate: recipe.rotate,
      flipHorizontal: recipe.flipHorizontal,
      flipVertical: recipe.flipVertical,
      straighten: recipe.straighten,
      crop: crop == null ? null : Crop(crop.x, crop.y, crop.width, crop.height),
      adjustments: Adjustments(
        exposure: a.exposure,
        contrast: a.contrast,
        highlights: a.highlights,
        shadows: a.shadows,
        saturation: a.saturation,
        warmth: a.warmth,
        tint: a.tint,
        vignette: a.vignette,
      ),
      filter: recipe.filter,
      trim: trim == null ? null : Trim(trim.startMs, trim.endMs),
    );
  }

  /// Quarter turns clockwise, 0 to 3.
  final int rotate;
  final bool flipHorizontal;
  final bool flipVertical;

  /// Degrees clockwise, -45 to 45.
  final double straighten;

  /// Null keeps the whole frame.
  final Crop? crop;
  final Adjustments adjustments;
  final String? filter;
  final Trim? trim;

  static const _unset = Object();

  Recipe copyWith({
    int? rotate,
    bool? flipHorizontal,
    bool? flipVertical,
    double? straighten,
    Object? crop = _unset,
    Adjustments? adjustments,
    Object? filter = _unset,
    Object? trim = _unset,
  }) => Recipe(
    rotate: rotate ?? this.rotate,
    flipHorizontal: flipHorizontal ?? this.flipHorizontal,
    flipVertical: flipVertical ?? this.flipVertical,
    straighten: straighten ?? this.straighten,
    crop: identical(crop, _unset) ? this.crop : crop as Crop?,
    adjustments: adjustments ?? this.adjustments,
    filter: identical(filter, _unset) ? this.filter : filter as String?,
    trim: identical(trim, _unset) ? this.trim : trim as Trim?,
  );

  /// The `PhotoEditRecipeInput` for saving, rounded as the web rounds it.
  Map<String, Object?> toInput() {
    double round(double value) => (value * 1e4).round() / 1e4;
    final kept = crop != null && !_isFull(crop!) ? crop : null;
    return {
      'rotate': rotate,
      'flipHorizontal': flipHorizontal,
      'flipVertical': flipVertical,
      'straighten': round(straighten),
      'crop': kept == null
          ? null
          : {
              'x': round(kept.x),
              'y': round(kept.y),
              'width': round(math.min(kept.width, 1 - round(kept.x))),
              'height': round(math.min(kept.height, 1 - round(kept.y))),
            },
      'adjustments': {
        for (final MapEntry(:key, :value) in adjustments.toMap().entries)
          key: round(value),
      },
      'filter': filter,
      'trim': trim == null
          ? null
          : {'startMs': trim!.startMs, 'endMs': trim!.endMs},
    };
  }

  /// The input as Ferry builds it.
  GPhotoEditRecipeInput toGraphql() {
    final input = toInput();
    final crop = input['crop'] as Map<String, double>?;
    final a = input['adjustments']! as Map<String, double>;
    return GPhotoEditRecipeInput(
      (b) => b
        ..version = 1
        ..rotate = rotate
        ..flipHorizontal = flipHorizontal
        ..flipVertical = flipVertical
        ..straighten = input['straighten']! as double
        ..crop = crop == null
            ? null
            : (GPhotoCropInputBuilder()
                ..x = crop['x']
                ..y = crop['y']
                ..width = crop['width']
                ..height = crop['height'])
        ..adjustments.exposure = a['exposure']
        ..adjustments.contrast = a['contrast']
        ..adjustments.highlights = a['highlights']
        ..adjustments.shadows = a['shadows']
        ..adjustments.saturation = a['saturation']
        ..adjustments.warmth = a['warmth']
        ..adjustments.tint = a['tint']
        ..adjustments.vignette = a['vignette']
        ..filter = filter
        ..trim = trim == null
            ? null
            : (GPhotoTrimInputBuilder()
                ..startMs = trim!.startMs
                ..endMs = trim!.endMs),
    );
  }

  bool same(Recipe other) =>
      jsonEncode(toInput()) == jsonEncode(other.toInput());

  /// Whether a still's recipe changes anything at all.
  bool get changesPixels => !same(Recipe(trim: trim, filter: filter));

  bool get geometryChanged =>
      rotate != 0 ||
      flipHorizontal ||
      flipVertical ||
      straighten != 0 ||
      (crop != null && !copyWith(crop: null).same(this));
}

bool _isFull(Crop crop) =>
    crop.x <= 1e-4 &&
    crop.y <= 1e-4 &&
    crop.width >= 1 - 1e-4 &&
    crop.height >= 1 - 1e-4;

/// The turned frame's size for a source of [width] × [height].
(double, double) turned(Recipe recipe, num width, num height) =>
    recipe.rotate.isOdd
    ? (height.toDouble(), width.toDouble())
    : (width.toDouble(), height.toDouble());

/// The source's normalized point the turned, flipped and straightened frame
/// shows at normalized `(s, t)`: steps 3 to 5 of the server's geometry.
(double, double) toSource(
  Recipe recipe,
  num width,
  num height,
  double s,
  double t,
) {
  final (tw, th) = turned(recipe, width, height);
  final theta = recipe.straighten * math.pi / 180;
  final sin = math.sin(theta), cos = math.cos(theta);
  final dx = s * tw - tw / 2, dy = t * th - th / 2;
  var u = (tw / 2 + cos * dx + sin * dy) / tw;
  var v = (th / 2 - sin * dx + cos * dy) / th;
  if (recipe.flipHorizontal) u = 1 - u;
  if (recipe.flipVertical) v = 1 - v;
  return switch (recipe.rotate % 4) {
    1 => (v, 1 - u),
    2 => (1 - u, 1 - v),
    3 => (1 - v, u),
    _ => (u, v),
  };
}

/// Whether every corner of [crop] shows the picture, not what's past its
/// edge.
bool inside(Recipe recipe, num width, num height, Crop crop) {
  const slack = 1e-4;
  final corners = [
    (crop.x, crop.y),
    (crop.x + crop.width, crop.y),
    (crop.x, crop.y + crop.height),
    (crop.x + crop.width, crop.y + crop.height),
  ];
  return corners.every((corner) {
    final (a, b) = toSource(recipe, width, height, corner.$1, corner.$2);
    return a >= -slack && a <= 1 + slack && b >= -slack && b <= 1 + slack;
  });
}

/// [crop] shrunk about its centre until it shows only the picture.
Crop fit(Recipe recipe, num width, num height, Crop crop) {
  final clamped = clampToFrame(crop);
  if (inside(recipe, width, height, clamped)) return clamped;
  final cx = clamped.x + clamped.width / 2, cy = clamped.y + clamped.height / 2;
  Crop scaled(double k) => Crop(
    cx - clamped.width * k / 2,
    cy - clamped.height * k / 2,
    clamped.width * k,
    clamped.height * k,
  );
  var lo = 0.0, hi = 1.0;
  for (var i = 0; i < 24; i++) {
    final mid = (lo + hi) / 2;
    if (inside(recipe, width, height, scaled(mid))) {
      lo = mid;
    } else {
      hi = mid;
    }
  }
  return scaled(lo);
}

Crop clampToFrame(Crop crop) {
  final width = math.min(1.0, math.max(_minCrop, crop.width));
  final height = math.min(1.0, math.max(_minCrop, crop.height));
  return Crop(
    math.min(1 - width, math.max(0.0, crop.x)),
    math.min(1 - height, math.max(0.0, crop.y)),
    width,
    height,
  );
}

/// The largest crop of [ratio] (width over height, in pixels) centred on
/// [around]'s centre, inside the frame; a null ratio keeps [around].
Crop withRatio(
  Recipe recipe,
  num width,
  num height,
  Crop around,
  double? ratio,
) {
  if (ratio == null) return fit(recipe, width, height, around);
  final (tw, th) = turned(recipe, width, height);
  // In normalized units a crop of ratio r has width/height = r · th / tw.
  final shape = ratio * th / tw;
  var w = 1.0, h = w / shape;
  if (h > 1) {
    h = 1;
    w = shape;
  }
  final cx = around.x + around.width / 2, cy = around.y + around.height / 2;
  return fit(recipe, width, height, Crop(cx - w / 2, cy - h / 2, w, h));
}

/// A quarter turn clockwise of everything, crop included.
Recipe turnClockwise(Recipe recipe) {
  final crop = recipe.crop ?? full;
  // A turn on top of a flip is the other flip under the turn.
  return recipe.copyWith(
    rotate: (recipe.rotate + 1) % 4,
    flipHorizontal: recipe.flipVertical,
    flipVertical: recipe.flipHorizontal,
    crop: Crop(1 - crop.y - crop.height, crop.x, crop.height, crop.width),
  );
}

/// Mirrored left to right, or top to bottom, as it's seen now.
Recipe mirror(Recipe recipe, {bool vertical = false}) {
  final crop = recipe.crop ?? full;
  return recipe.copyWith(
    flipHorizontal: vertical ? recipe.flipHorizontal : !recipe.flipHorizontal,
    flipVertical: vertical ? !recipe.flipVertical : recipe.flipVertical,
    // A mirror turns a straighten the other way.
    straighten: -recipe.straighten,
    crop: vertical
        ? Crop(crop.x, 1 - crop.y - crop.height, crop.width, crop.height)
        : Crop(1 - crop.x - crop.width, crop.y, crop.width, crop.height),
  );
}

/// The edited picture's size, as the server will make it from a source
/// this size.
(int, int) outputSize(Recipe recipe, num width, num height) {
  final (tw, th) = turned(recipe, width, height);
  final crop = recipe.crop ?? full;
  return (
    math.max(1, (crop.width * tw).round()),
    math.max(1, (crop.height * th).round()),
  );
}

/// The shader's uniforms for drawing [recipe] from a [width] × [height]
/// source, as the web's `EditCanvas.draw` sets them: [wholeFrame] draws the
/// whole straightened frame for cropping, [plain] the source as it is.
@immutable
class EditUniforms {
  const EditUniforms({
    required this.crop,
    required this.shown,
    required this.frame,
    required this.sinCos,
    required this.turns,
    required this.flip,
    required this.gains,
    required this.tone,
    required this.vignette,
    required this.outside,
    required this.plain,
    required this.size,
  });

  factory EditUniforms.of(
    Recipe recipe,
    num width,
    num height, {
    bool wholeFrame = false,
    bool plain = false,
  }) {
    final shown = recipe.crop ?? full;
    final crop = wholeFrame ? full : shown;
    final size = plain
        ? (width.toInt(), height.toInt())
        : outputSize(recipe.copyWith(crop: crop), width, height);
    final theta = recipe.straighten * math.pi / 180;
    final a = recipe.adjustments;
    final exposure = math.pow(2, 2 * a.exposure).toDouble();
    double stops(double value) => math.pow(2, value).toDouble();
    final (shownW, shownH) = outputSize(
      recipe.copyWith(crop: shown),
      width,
      height,
    );
    return EditUniforms(
      crop: crop,
      shown: shown,
      frame: turned(recipe, width, height),
      sinCos: (math.sin(theta), math.cos(theta)),
      turns: recipe.rotate % 4,
      flip: (recipe.flipHorizontal, recipe.flipVertical),
      gains: (
        exposure * stops(0.25 * a.warmth + 0.125 * a.tint),
        exposure * stops(-0.25 * a.tint),
        exposure * stops(-0.25 * a.warmth + 0.125 * a.tint),
      ),
      tone: (a.shadows, a.highlights, 1 + 0.75 * a.contrast, 1 + a.saturation),
      vignette: (a.vignette, shownW / shownH),
      outside: wholeFrame,
      plain: plain,
      size: size,
    );
  }

  final Crop crop;
  final Crop shown;

  /// The turned frame's size, in source pixels.
  final (double, double) frame;
  final (double, double) sinCos;
  final int turns;
  final (bool, bool) flip;
  final (double, double, double) gains;
  final (double, double, double, double) tone;
  final (double, double) vignette;
  final bool outside;
  final bool plain;

  /// What the drawing's pixels are, width and height.
  final (int, int) size;

  /// In `shaders/photo_edit.frag`'s order, after `uOut`.
  List<double> get floats => [
    crop.x,
    crop.y,
    crop.width,
    crop.height,
    shown.x,
    shown.y,
    shown.width,
    shown.height,
    frame.$1,
    frame.$2,
    sinCos.$1,
    sinCos.$2,
    turns.toDouble(),
    flip.$1 ? 1 : 0,
    flip.$2 ? 1 : 0,
    gains.$1,
    gains.$2,
    gains.$3,
    tone.$1,
    tone.$2,
    tone.$3,
    tone.$4,
    vignette.$1,
    vignette.$2,
    outside ? 1 : 0,
    plain ? 1 : 0,
  ];
}

/// One sRGB colour, 0–1 a channel, through the colour steps of the server's
/// formulas: what the shader does to each pixel, for checking it.
/// [u], [v] place it in the output, for the vignette.
(double, double, double) adjustColor(
  EditUniforms uniforms,
  (double, double, double) colour, {
  double u = 0.5,
  double v = 0.5,
}) {
  double toLinear(double x) =>
      x <= 0.04045 ? x / 12.92 : math.pow((x + 0.055) / 1.055, 2.4).toDouble();
  double toSrgb(double l) => l <= 0.0031308
      ? 12.92 * l
      : 1.055 * math.pow(l, 1 / 2.4).toDouble() - 0.055;
  final (gr, gg, gb) = uniforms.gains;
  final (shadows, highlights, contrast, saturation) = uniforms.tone;
  var channels = [
    toSrgb((toLinear(colour.$1) * gr).clamp(0.0, 1.0)),
    toSrgb((toLinear(colour.$2) * gg).clamp(0.0, 1.0)),
    toSrgb((toLinear(colour.$3) * gb).clamp(0.0, 1.0)),
  ];
  channels = [
    for (final x in channels)
      x +
          0.9 * shadows * x * (1 - x) * (1 - x) +
          0.9 * highlights * x * x * (1 - x),
  ];
  channels = [for (final x in channels) (x - 0.5) * contrast + 0.5];
  final luma =
      0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
  channels = [for (final x in channels) luma + (x - luma) * saturation];
  final (amount, aspect) = uniforms.vignette;
  if (amount != 0) {
    final dx = 2 * u - 1, dy = 2 * v - 1;
    final a2 = aspect * aspect;
    final rho = math.sqrt((dx * dx * a2 + dy * dy) / (a2 + 1));
    final t = ((rho - 0.3) / 0.7).clamp(0.0, 1.0);
    final smooth = t * t * (3 - 2 * t);
    channels = [for (final x in channels) x * (1 - 0.6 * amount * smooth)];
  }
  return (
    channels[0].clamp(0.0, 1.0),
    channels[1].clamp(0.0, 1.0),
    channels[2].clamp(0.0, 1.0),
  );
}
