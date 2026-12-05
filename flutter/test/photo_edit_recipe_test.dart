// SPDX-License-Identifier: AGPL-3.0-only
//
// The editor's recipe math against the web's own numbers: the expected
// values below are what `web/src/lib/photos/edit/recipe.ts`, and the
// formulas `render.ts` draws, give for the same recipe.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/editor/crop_frame.dart';
import 'package:noflex/features/photos/editor/editor_state.dart';
import 'package:noflex/features/photos/editor/recipe.dart';
import 'package:noflex/features/photos/editor/trim_bar.dart';

const w = 2048, h = 1536;

const recipe = Recipe(
  rotate: 1,
  flipHorizontal: true,
  straighten: 7.5,
  crop: Crop(0.1, 0.15, 0.7, 0.6),
  adjustments: Adjustments(
    exposure: 0.3,
    contrast: 0.2,
    highlights: -0.25,
    shadows: 0.4,
    saturation: -0.35,
    warmth: 0.45,
    tint: -0.1,
    vignette: 0.5,
  ),
  filter: 'warm',
);

Matcher near(double value) => closeTo(value, 1e-9);

void expectCrop(Crop actual, double x, double y, double width, double height) {
  expect(actual.x, near(x));
  expect(actual.y, near(y));
  expect(actual.width, near(width));
  expect(actual.height, near(height));
}

void main() {
  group('geometry, as the web works it out', () {
    test('a turn swaps the frame', () {
      expect(turned(recipe, w, h), (1536.0, 2048.0));
      expect(outputSize(recipe, w, h), (1075, 1229));
    });

    test('a point of the frame maps back to the source', () {
      final corner = toSource(recipe, w, h, 0, 0);
      expect(corner.$1, near(0.053224891395614204));
      expect(corner.$2, near(-0.08273989216693955));
      final inner = toSource(recipe, w, h, 0.3, 0.8);
      expect(inner.$1, near(0.8170123872451509));
      expect(inner.$2, near(0.35392150461325844));
      final edge = toSource(recipe, w, h, 1, 0.5);
      expect(edge.$1, near(0.45105267791748066));
      expect(edge.$2, near(0.9957224306869051));
      expect(inside(recipe, w, h, recipe.crop!), isTrue);
    });

    test('a crop shrinks onto the picture, and takes a shape', () {
      expectCrop(
        fit(recipe, w, h, full),
        0.07090634107589722,
        0.07090634107589722,
        0.8581873178482056,
        0.8581873178482056,
      );
      expectCrop(
        withRatio(recipe, w, h, recipe.crop!, 16 / 9),
        0.038535088300704956,
        0.25531949037685986,
        0.9229298233985901,
        0.3893610192462802,
      );
    });

    test('turning and mirroring carry the crop and flips along', () {
      final turnedOnce = turnClockwise(recipe);
      expect(turnedOnce.rotate, 2);
      expect(turnedOnce.flipHorizontal, isFalse);
      expect(turnedOnce.flipVertical, isTrue);
      expectCrop(turnedOnce.crop!, 0.25, 0.1, 0.6, 0.7);
      final mirrored = mirror(recipe, vertical: true);
      expect(mirrored.flipHorizontal, isTrue);
      expect(mirrored.flipVertical, isTrue);
      expect(mirrored.straighten, -7.5);
      expectCrop(mirrored.crop!, 0.1, 0.25, 0.7, 0.6);
    });

    test('the input rounds as the web sends it', () {
      final input = recipe
          .copyWith(straighten: 7.123456, crop: const Crop(0, 0, 1, 1))
          .toInput();
      expect(input['straighten'], 7.1235);
      // A crop of everything is no crop.
      expect(input['crop'], isNull);
      expect(recipe.changesPixels, isTrue);
      expect(const Recipe(filter: 'warm').changesPixels, isFalse);
    });
  });

  group('colour, as the shader draws it', () {
    final uniforms = EditUniforms.of(recipe, w, h);

    test('the uniforms', () {
      expect(uniforms.gains.$1, near(1.624504792712471));
      expect(uniforms.gains.$2, near(1.5422108254079405));
      expect(uniforms.gains.$3, near(1.389918219842337));
      expect(uniforms.tone, (0.4, -0.25, 1.15, 0.65));
      expect(uniforms.vignette.$2, near(0.8746948738812043));
      expect(uniforms.size, (1075, 1229));
      expect(uniforms.floats, hasLength(26));
      // Cropping draws the whole frame, darkened past the picture.
      final cropping = EditUniforms.of(recipe, w, h, wholeFrame: true);
      expect(cropping.crop, full);
      expect(cropping.shown, recipe.crop);
      expect(cropping.outside, isTrue);
    });

    test('a pixel through every step', () {
      void expectColour(
        (double, double, double) actual,
        double r,
        double g,
        double b,
      ) {
        expect(actual.$1, near(r));
        expect(actual.$2, near(g));
        expect(actual.$3, near(b));
      }

      expectColour(
        adjustColor(uniforms, (0.2, 0.5, 0.8)),
        0.37486363071289647,
        0.6091337777037281,
        0.835376035519833,
      );
      expectColour(
        adjustColor(uniforms, (0.9, 0.85, 0.1), u: 0.05, v: 0.9),
        0.774889501053031,
        0.774889501053031,
        0.30828452915909405,
      );
      expectColour(
        adjustColor(uniforms, (0.02, 0.01, 0.03), u: 0.7, v: 0.2),
        0,
        0,
        0,
      );
    });
  });

  group('the editor', () {
    test('a drag lands as one step to undo, and redo brings it back', () {
      final state = EditorState(video: false)..source.value = (w, h);
      expect(state.dirty.value, isFalse);
      for (final value in [0.1, 0.2, 0.3]) {
        state.adjust('exposure', value);
      }
      state.land();
      expect(state.recipe.value.adjustments.exposure, 0.3);
      expect(state.canUndo.value, isTrue);
      state.undo();
      expect(state.recipe.value.adjustments.exposure, 0);
      expect(state.dirty.value, isFalse);
      state.redo();
      expect(state.recipe.value.adjustments.exposure, 0.3);
      state.turn();
      expect(state.recipe.value.rotate, 1);
      state.undo();
      expect(state.recipe.value.rotate, 0);
      expect(state.canRedo.value, isTrue);
      // A new change forgets what could be redone.
      state.flip();
      expect(state.canRedo.value, isFalse);
    });

    test('a filter sets the adjustments, and none puts them back', () {
      final state = EditorState(video: false);
      state.pickFilter(editFilters.firstWhere((f) => f.id == 'noir'));
      expect(state.recipe.value.filter, 'noir');
      expect(state.recipe.value.adjustments.saturation, -1);
      expect(state.recipe.value.adjustments.vignette, 0.5);
      state.pickFilter(null);
      expect(state.recipe.value.filter, isNull);
      expect(
        state.recipe.value.adjustments.toMap().values.every((v) => v == 0),
        isTrue,
      );
    });

    test('a ratio preset crops to its shape', () {
      final state = EditorState(video: false)..source.value = (w, h);
      state.pickRatio(1);
      final crop = state.recipe.value.crop!;
      // Square in pixels: shares of a 4:3 frame.
      expect(crop.width * w, closeTo(crop.height * h, 1e-6));
      expect(crop.height, closeTo(1, 1e-9));
    });

    test('the crop box keeps its shape and stays on the picture', () {
      const start = Crop(0.2, 0.2, 0.4, 0.4);
      final wider = reshapeCrop(start, CropHandle.se, 0.1, 0, shape: 1);
      expectCrop(wider, 0.2, 0.2, 0.5, 0.5);
      final moved = furthest(
        (k) => reshapeCrop(start, CropHandle.move, 0.8 * k, 0),
        (crop) => crop.x + crop.width <= 1,
      );
      expect(moved.x + moved.width, closeTo(1, 1e-4));
    });

    test('a trim keeps at least a moment, and everything is no trim', () {
      expect(
        movedTrim(null, start: true, ms: 2000, durationMs: 10000),
        const Trim(2000, null),
      );
      expect(
        movedTrim(
          const Trim(2000, null),
          start: false,
          ms: 2100,
          durationMs: 10000,
        ),
        const Trim(2000, 2300),
      );
      expect(
        movedTrim(const Trim(2000, 8000), start: true, ms: 0, durationMs: 8001),
        isNull,
      );
    });
  });
}
