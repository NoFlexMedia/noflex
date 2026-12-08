// SPDX-License-Identifier: AGPL-3.0-only
//
// A panorama or photo sphere seen from inside, as the web's
// `PanoramaView.svelte`: the picture is taken as equirectangular, a 2:1 one
// the whole sphere, a wider one wrapping all the way round and covering less
// up and down, a narrower one covering less of the way round. Drag to look
// about, pinch or scroll to zoom, arrow keys to turn. `shaders/panorama.frag`
// draws it.

import 'dart:async';
import 'dart:io';
import 'dart:math' as math;
import 'dart:ui' as ui;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../theme.dart';
import 'photo_tile.dart';

/// Where a sphere is looked at from inside, in radians.
@immutable
class SphereLook {
  const SphereLook({this.yaw = 0, this.pitch = 0, this.fov = _startFov});

  final double yaw;
  final double pitch;

  /// The vertical field of view.
  final double fov;

  static const _startFov = 75 * math.pi / 180;
  static const minFov = 25 * math.pi / 180;
  static const maxFov = 100 * math.pi / 180;

  /// How much of the way round and up a picture of [aspect] covers.
  static (double, double) spanOf(double aspect) => aspect >= 2
      ? (2 * math.pi, 2 * math.pi / aspect)
      : (math.pi * aspect, math.pi);

  /// Kept on the picture: up and down always, round only when it doesn't
  /// wrap.
  SphereLook settled((double, double) span) {
    final halfV = fov / 2;
    final maxPitch = math.max(0.0, span.$2 / 2 - halfV * 0.6);
    var yaw = this.yaw;
    if (span.$1 < 2 * math.pi - 0.001) {
      final maxYaw = math.max(0.0, span.$1 / 2 - halfV * 0.6);
      yaw = yaw.clamp(-maxYaw, maxYaw);
    }
    return SphereLook(
      yaw: yaw,
      pitch: pitch.clamp(-maxPitch, maxPitch),
      fov: fov,
    );
  }

  /// Dragged by [dx], [dy] logical pixels in a view [height] tall: what's
  /// under the finger stays under it.
  SphereLook dragged(double dx, double dy, double height) {
    final perPixel = fov / math.max(1, height);
    return SphereLook(
      yaw: yaw - dx * perPixel,
      pitch: pitch + dy * perPixel,
      fov: fov,
    );
  }

  SphereLook zoomed(double next) =>
      SphereLook(yaw: yaw, pitch: pitch, fov: next.clamp(minFov, maxFov));
}

class PanoramaView extends StatefulWidget {
  const PanoramaView({
    super.key,
    required this.url,
    this.sealed = false,
    this.label = 'Panorama',
  });

  /// A signed `/photos/assets/...` path to the picture.
  final String url;
  final bool sealed;
  final String label;

  @override
  State<PanoramaView> createState() => _PanoramaViewState();
}

class _PanoramaViewState extends State<PanoramaView> {
  static final Future<ui.FragmentProgram> _program =
      ui.FragmentProgram.fromAsset('shaders/panorama.frag');

  final _look = signal(const SphereLook());
  final _image = signal<ui.Image?>(null);
  final _failed = signal(false);
  final _focus = FocusNode(debugLabel: 'panorama');
  final _shader = signal<ui.FragmentShader?>(null);
  ImageStream? _stream;
  ImageStreamListener? _listener;
  (double, double) _span = (2 * math.pi, math.pi);
  double _height = 1;
  double _pinchFov = SphereLook._startFov;

  @override
  void initState() {
    super.initState();
    unawaited(
      _program.then((program) {
        if (mounted) _shader.value = program.fragmentShader();
      }),
    );
    _load();
  }

  @override
  void didUpdateWidget(PanoramaView old) {
    super.didUpdateWidget(old);
    if (old.url != widget.url) _load();
  }

  void _load() {
    _unlisten();
    // Past what a GPU takes as one texture: shrink it, keeping its shape.
    final largest = Platform.isAndroid || Platform.isIOS ? 4096 : 8192;
    final stream = ResizeImage(
      photoImage(widget.url, sealed: widget.sealed),
      width: largest,
      height: largest,
      policy: ResizeImagePolicy.fit,
    ).resolve(ImageConfiguration.empty);
    final listener = ImageStreamListener((info, _) {
      final image = info.image;
      _span = SphereLook.spanOf(image.width / image.height);
      batch(() {
        _image.value = image;
        _look.value = _look.peek().settled(_span);
      });
    }, onError: (_, _) => _failed.value = true);
    stream.addListener(listener);
    _stream = stream;
    _listener = listener;
  }

  void _unlisten() {
    final listener = _listener;
    if (listener != null) _stream?.removeListener(listener);
    _stream = null;
    _listener = null;
  }

  @override
  void dispose() {
    _unlisten();
    _shader.peek()?.dispose();
    _focus.dispose();
    super.dispose();
  }

  void _set(SphereLook next) => _look.value = next.settled(_span);

  KeyEventResult _onKey(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final look = _look.value;
    final step = look.fov / 8;
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowLeft:
        _set(
          SphereLook(yaw: look.yaw - step, pitch: look.pitch, fov: look.fov),
        );
      case LogicalKeyboardKey.arrowRight:
        _set(
          SphereLook(yaw: look.yaw + step, pitch: look.pitch, fov: look.fov),
        );
      case LogicalKeyboardKey.arrowUp:
        _set(
          SphereLook(yaw: look.yaw, pitch: look.pitch + step, fov: look.fov),
        );
      case LogicalKeyboardKey.arrowDown:
        _set(
          SphereLook(yaw: look.yaw, pitch: look.pitch - step, fov: look.fov),
        );
      case LogicalKeyboardKey.equal || LogicalKeyboardKey.add:
        _set(look.zoomed(look.fov * 0.85));
      case LogicalKeyboardKey.minus:
        _set(look.zoomed(look.fov / 0.85));
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) => Focus(
    focusNode: _focus,
    onKeyEvent: _onKey,
    child: Semantics(
      label: '${widget.label}: drag to look around',
      child: Listener(
        onPointerDown: (_) => _focus.requestFocus(),
        onPointerSignal: (event) {
          if (event is PointerScrollEvent) {
            _set(
              _look.value.zoomed(
                _look.value.fov * math.exp(event.scrollDelta.dy * 0.0015),
              ),
            );
          }
        },
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onScaleStart: (_) => _pinchFov = _look.value.fov,
          onScaleUpdate: (details) {
            if (details.pointerCount > 1) {
              _set(_look.value.zoomed(_pinchFov / details.scale));
            } else {
              final delta = details.focalPointDelta;
              _set(_look.value.dragged(delta.dx, delta.dy, _height));
            }
          },
          child: LayoutBuilder(
            builder: (context, constraints) {
              _height = constraints.maxHeight;
              return SignalBuilder(
                builder: (context) {
                  final image = _image.value;
                  final shader = _shader.value;
                  if (_failed.value) {
                    return Center(
                      child: Text(
                        'The panorama didn’t load.',
                        style: NfType.bodyMuted,
                      ),
                    );
                  }
                  if (image == null || shader == null) {
                    return const Center(child: CircularProgressIndicator());
                  }
                  return SizedBox.expand(
                    child: CustomPaint(
                      painter: _SpherePainter(
                        shader: shader,
                        image: image,
                        look: _look.value,
                        span: _span,
                      ),
                    ),
                  );
                },
              );
            },
          ),
        ),
      ),
    ),
  );
}

class _SpherePainter extends CustomPainter {
  _SpherePainter({
    required this.shader,
    required this.image,
    required this.look,
    required this.span,
  });

  final ui.FragmentShader shader;
  final ui.Image image;
  final SphereLook look;
  final (double, double) span;

  @override
  void paint(Canvas canvas, Size size) {
    shader
      ..setFloat(0, size.width)
      ..setFloat(1, size.height)
      ..setFloat(2, look.yaw)
      ..setFloat(3, look.pitch)
      ..setFloat(4, look.fov)
      ..setFloat(5, span.$1)
      ..setFloat(6, span.$2)
      ..setImageSampler(0, image);
    canvas.drawRect(Offset.zero & size, Paint()..shader = shader);
  }

  @override
  bool shouldRepaint(_SpherePainter old) =>
      old.look != look || old.image != image || old.span != span;
}
