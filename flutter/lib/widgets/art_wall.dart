// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../theme.dart';

/// Columns of tiles drifting on a tilted plane behind a welcome, as the web's
/// `ArtWall.svelte`: hues spread so it reads as a shelf of artwork without
/// needing any. Still under reduced motion.
class ArtWall extends StatefulWidget {
  const ArtWall({super.key});

  @override
  State<ArtWall> createState() => _ArtWallState();
}

class _ArtWallState extends State<ArtWall> with SingleTickerProviderStateMixin {
  // The slowest column's lap; the others run at their own speeds within it.
  late final _clock = AnimationController(
    vsync: this,
    duration: const Duration(seconds: 1),
  );
  final _stopwatch = Stopwatch();

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (MediaQuery.disableAnimationsOf(context)) {
      _clock.stop();
      _stopwatch.stop();
    } else if (!_clock.isAnimating) {
      _stopwatch.start();
      unawaited(_clock.repeat());
    }
  }

  @override
  void dispose() {
    _clock.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => ExcludeSemantics(
    child: Stack(
      fit: StackFit.expand,
      children: [
        ClipRect(
          child: OverflowBox(
            maxWidth: double.infinity,
            maxHeight: double.infinity,
            child: Transform(
              alignment: Alignment.center,
              transform: Matrix4.identity()
                ..setEntry(3, 2, 1 / 1400)
                ..rotateX(32 * math.pi / 180)
                ..rotateZ(-14 * math.pi / 180),
              child: RepaintBoundary(
                child: CustomPaint(
                  size: const Size(8 * 188.0, 1500),
                  painter: _WallPainter(_clock, _stopwatch),
                ),
              ),
            ),
          ),
        ),
        // Dark towards the reading side, so text over it stays legible.
        const DecoratedBox(
          decoration: BoxDecoration(
            gradient: RadialGradient(
              center: Alignment(0.5, 0),
              radius: 0.95,
              colors: [Color(0x8C07080B), Color(0xEB07080B)],
              stops: [0, 0.7],
            ),
          ),
        ),
        const DecoratedBox(
          decoration: BoxDecoration(
            gradient: LinearGradient(
              colors: [Color(0xEB07080B), Color(0x6607080B), Color(0xBF07080B)],
              stops: [0.1, 0.55, 1],
            ),
          ),
        ),
      ],
    ),
  );
}

class _WallPainter extends CustomPainter {
  _WallPainter(Animation<double> clock, this._time) : super(repaint: clock);

  final Stopwatch _time;

  static const _columns = 8;
  static const _rows = 7;
  static const _gap = 18.0;
  static const _width = 170.0;

  static double _height(int column, int row) =>
      (column + row) % 3 == 0 ? 300 : 240;

  @override
  void paint(Canvas canvas, Size size) {
    final seconds = _time.elapsedMicroseconds / 1e6;
    for (var column = 0; column < _columns; column++) {
      final heights = [
        for (var row = 0; row < _rows; row++) _height(column, row),
      ];
      final lap = heights.fold(0.0, (sum, h) => sum + h + _gap);
      final speed = 48 + (column % 3) * 14;
      var shift = (seconds / speed % 1) * lap;
      if (column.isOdd) shift = lap - shift;
      final x = column * (_width + _gap);
      var y = -shift;
      // Twice round, so the column never runs out as it drifts.
      for (var pass = 0; pass < 3; pass++) {
        for (var row = 0; row < _rows; row++) {
          final h = heights[row];
          if (y + h > -200 && y < size.height + 200) {
            _tile(canvas, Rect.fromLTWH(x, y, _width, h), column, row);
          }
          y += h + _gap;
        }
      }
    }
  }

  void _tile(Canvas canvas, Rect rect, int column, int row) {
    final hue = ((column * 47 + row * 83) % 360).toDouble();
    final shape = RRect.fromRectAndRadius(rect, const Radius.circular(16));
    canvas
      ..drawRRect(
        shape,
        Paint()..color = HSLColor.fromAHSL(1, hue, 0.30, 0.12).toColor(),
      )
      ..drawRRect(
        shape,
        Paint()
          ..shader = RadialGradient(
            center: const Alignment(-0.6, -0.8),
            radius: 0.9,
            colors: [
              HSLColor.fromAHSL(1, hue, 0.55, 0.38).toColor(),
              HSLColor.fromAHSL(0, hue, 0.55, 0.38).toColor(),
            ],
          ).createShader(rect),
      )
      ..drawRRect(
        shape,
        Paint()
          ..shader = RadialGradient(
            center: const Alignment(0.8, 1),
            radius: 0.85,
            colors: [
              HSLColor.fromAHSL(1, (hue + 50) % 360, 0.45, 0.24).toColor(),
              HSLColor.fromAHSL(0, (hue + 50) % 360, 0.45, 0.24).toColor(),
            ],
          ).createShader(rect),
      )
      ..drawRRect(
        shape.deflate(0.5),
        Paint()
          ..style = PaintingStyle.stroke
          ..color = NfColors.line,
      );
  }

  @override
  bool shouldRepaint(_WallPainter old) => false;
}
