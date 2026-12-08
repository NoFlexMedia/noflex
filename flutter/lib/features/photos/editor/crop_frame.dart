// SPDX-License-Identifier: AGPL-3.0-only
//
// The crop box over the whole straightened frame, as the web's
// `CropFrame.svelte`: drag inside it to move it, a corner or an edge to
// size it, the shade dimming what it leaves out. A drag that would take it
// past the picture goes as far toward the finger as stays on it.

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import 'recipe.dart';

enum CropHandle { nw, n, ne, e, se, s, sw, w, move }

const _min = 0.04;

/// [start] with [handle] moved by [dx], [dy] shares of the frame; [shape]
/// locks width over height in those shares.
Crop reshapeCrop(
  Crop start,
  CropHandle handle,
  double dx,
  double dy, {
  double? shape,
}) {
  if (handle == CropHandle.move) {
    return Crop(start.x + dx, start.y + dy, start.width, start.height);
  }
  final name = handle.name;
  var left = start.x, top = start.y;
  var right = start.x + start.width, bottom = start.y + start.height;
  if (name.contains('w')) left = math.min(left + dx, right - _min);
  if (name.contains('e')) right = math.max(right + dx, left + _min);
  if (name.contains('n')) top = math.min(top + dy, bottom - _min);
  if (name.contains('s')) bottom = math.max(bottom + dy, top + _min);
  if (shape != null) {
    final cx = start.x + start.width / 2, cy = start.y + start.height / 2;
    if (handle == CropHandle.n || handle == CropHandle.s) {
      final width = (bottom - top) * shape;
      left = cx - width / 2;
      right = cx + width / 2;
    } else {
      final height = (right - left) / shape;
      if (handle == CropHandle.e || handle == CropHandle.w) {
        top = cy - height / 2;
        bottom = cy + height / 2;
      } else if (name.contains('n')) {
        top = bottom - height;
      } else {
        bottom = top + height;
      }
    }
  }
  return Crop(left, top, right - left, bottom - top);
}

/// As far as [at] goes toward 1 while [fits] holds, by halving.
Crop furthest(Crop Function(double k) at, bool Function(Crop crop) fits) {
  final whole = at(1);
  if (fits(whole)) return whole;
  var lo = 0.0, hi = 1.0;
  for (var i = 0; i < 18; i++) {
    final mid = (lo + hi) / 2;
    if (fits(at(mid))) {
      lo = mid;
    } else {
      hi = mid;
    }
  }
  return at(lo);
}

class CropFrame extends StatefulWidget {
  const CropFrame({
    super.key,
    required this.crop,
    required this.shape,
    required this.valid,
    required this.onChange,
    required this.onCommit,
  });

  final Crop crop;
  final double? shape;
  final bool Function(Crop crop) valid;
  final ValueChanged<Crop> onChange;
  final VoidCallback onCommit;

  @override
  State<CropFrame> createState() => _CropFrameState();
}

class _CropFrameState extends State<CropFrame> {
  CropHandle? _handle;
  Crop _start = full;
  Offset _from = Offset.zero;
  final _dragging = signal(false);

  bool _fits(Crop c) =>
      c.x >= -1e-6 &&
      c.y >= -1e-6 &&
      c.x + c.width <= 1 + 1e-6 &&
      c.y + c.height <= 1 + 1e-6 &&
      widget.valid(c);

  /// The handle under [at], in a box [size]: corners first, then edges,
  /// then inside the crop.
  CropHandle? _hit(Offset at, Size size) {
    final c = widget.crop;
    final left = c.x * size.width, top = c.y * size.height;
    final right = (c.x + c.width) * size.width;
    final bottom = (c.y + c.height) * size.height;
    const reach = 22.0;
    final nearL = (at.dx - left).abs() < reach;
    final nearR = (at.dx - right).abs() < reach;
    final nearT = (at.dy - top).abs() < reach;
    final nearB = (at.dy - bottom).abs() < reach;
    final withinX = at.dx > left - reach && at.dx < right + reach;
    final withinY = at.dy > top - reach && at.dy < bottom + reach;
    if (nearT && nearL) return CropHandle.nw;
    if (nearT && nearR) return CropHandle.ne;
    if (nearB && nearL) return CropHandle.sw;
    if (nearB && nearR) return CropHandle.se;
    if (nearT && withinX) return CropHandle.n;
    if (nearB && withinX) return CropHandle.s;
    if (nearL && withinY) return CropHandle.w;
    if (nearR && withinY) return CropHandle.e;
    if (at.dx > left && at.dx < right && at.dy > top && at.dy < bottom) {
      return CropHandle.move;
    }
    return null;
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final size = constraints.biggest;
      return GestureDetector(
        behavior: HitTestBehavior.opaque,
        onPanStart: (details) {
          _handle = _hit(details.localPosition, size);
          _start = widget.crop;
          _from = details.localPosition;
          _dragging.value = _handle != null;
        },
        onPanUpdate: (details) {
          final handle = _handle;
          if (handle == null) return;
          final moved = details.localPosition - _from;
          final dx = moved.dx / size.width, dy = moved.dy / size.height;
          widget.onChange(
            furthest(
              (k) => reshapeCrop(
                _start,
                handle,
                dx * k,
                dy * k,
                shape: widget.shape,
              ),
              _fits,
            ),
          );
        },
        onPanEnd: (_) => _end(),
        onPanCancel: _end,
        child: SignalBuilder(
          builder: (context) => CustomPaint(
            size: size,
            painter: _CropPainter(widget.crop, grid: _dragging.value),
          ),
        ),
      );
    },
  );

  void _end() {
    if (_handle == null) return;
    _handle = null;
    _dragging.value = false;
    widget.onCommit();
  }
}

class _CropPainter extends CustomPainter {
  _CropPainter(this.crop, {required this.grid});
  final Crop crop;
  final bool grid;

  @override
  void paint(Canvas canvas, Size size) {
    final box = Rect.fromLTWH(
      crop.x * size.width,
      crop.y * size.height,
      crop.width * size.width,
      crop.height * size.height,
    );
    canvas.drawPath(
      Path.combine(
        PathOperation.difference,
        Path()..addRect(Offset.zero & size),
        Path()..addRect(box),
      ),
      Paint()..color = const Color(0x8C000000),
    );
    canvas.drawRect(
      box,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 1
        ..color = const Color(0xE6FFFFFF),
    );
    if (grid) {
      final line = Paint()
        ..color = const Color(0x73FFFFFF)
        ..strokeWidth = 1;
      for (final k in [1 / 3, 2 / 3]) {
        final x = box.left + box.width * k, y = box.top + box.height * k;
        canvas
          ..drawLine(Offset(x, box.top), Offset(x, box.bottom), line)
          ..drawLine(Offset(box.left, y), Offset(box.right, y), line);
      }
    }
    final knob = Paint()..color = Colors.white;
    final shadow = Paint()
      ..color = const Color(0x80000000)
      ..maskFilter = const MaskFilter.blur(BlurStyle.normal, 2);
    for (final corner in [
      box.topLeft,
      box.topRight,
      box.bottomLeft,
      box.bottomRight,
    ]) {
      canvas
        ..drawCircle(corner + const Offset(0, 1), 6, shadow)
        ..drawCircle(corner, 5, knob);
    }
    for (final (center, horizontal) in [
      (box.topCenter, true),
      (box.bottomCenter, true),
      (box.centerLeft, false),
      (box.centerRight, false),
    ]) {
      final bar = Rect.fromCenter(
        center: center,
        width: horizontal ? 16 : 6,
        height: horizontal ? 6 : 16,
      );
      canvas.drawRRect(
        RRect.fromRectAndRadius(bar, const Radius.circular(3)),
        knob,
      );
    }
  }

  @override
  bool shouldRepaint(_CropPainter old) => old.crop != crop || old.grid != grid;
}
