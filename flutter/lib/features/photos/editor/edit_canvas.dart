// SPDX-License-Identifier: AGPL-3.0-only
//
// A picture drawn by an edit recipe live, through `shaders/photo_edit.frag`,
// as the web's `EditCanvas` draws it with WebGL. The server renders the
// saved edit by the same formulas.

import 'dart:async';
import 'dart:ui' as ui;

import 'package:material_ui/material_ui.dart';

import 'recipe.dart';

final Future<ui.FragmentProgram> editProgram = ui.FragmentProgram.fromAsset(
  'shaders/photo_edit.frag',
);

/// Decode [provider] once, for drawing by recipe.
Future<ui.Image> loadEditSource(ImageProvider provider) {
  final done = Completer<ui.Image>();
  final stream = provider.resolve(ImageConfiguration.empty);
  late final ImageStreamListener listener;
  listener = ImageStreamListener(
    (info, _) {
      if (!done.isCompleted) done.complete(info.image.clone());
      stream.removeListener(listener);
    },
    onError: (error, stack) {
      if (!done.isCompleted) done.completeError(error, stack);
      stream.removeListener(listener);
    },
  );
  stream.addListener(listener);
  return done.future;
}

/// [image] drawn by [uniforms], filling the box it's given; give it the
/// box's shape from [EditUniforms.size].
class EditPainter extends CustomPainter {
  EditPainter({
    required this.shader,
    required this.image,
    required this.uniforms,
  });

  final ui.FragmentShader shader;
  final ui.Image image;
  final EditUniforms uniforms;

  @override
  void paint(Canvas canvas, Size size) {
    shader
      ..setFloat(0, size.width)
      ..setFloat(1, size.height);
    final floats = uniforms.floats;
    for (var i = 0; i < floats.length; i++) {
      shader.setFloat(2 + i, floats[i]);
    }
    shader.setImageSampler(0, image, filterQuality: FilterQuality.low);
    canvas.drawRect(Offset.zero & size, Paint()..shader = shader);
  }

  @override
  bool shouldRepaint(EditPainter old) =>
      old.image != image || old.uniforms != uniforms;
}
