// SPDX-License-Identifier: AGPL-3.0-only
//
// The equalizer's curve: a smooth line through the ten bands' gains, drawn
// on a log-frequency axis from 20 Hz to 20 kHz, as the ear hears octaves.

import 'dart:math' as math;

import 'package:flutter/widgets.dart';

import '../../../theme.dart';
import '../engine/audio_chain.dart';

const _low = 20.0;
const _high = 20000.0;

/// Where [hz] sits across the axis, from 0 (20 Hz) to 1 (20 kHz).
double eqFraction(double hz) {
  final at =
      (math.log(hz) - math.log(_low)) / (math.log(_high) - math.log(_low));
  return at.clamp(0.0, 1.0);
}

/// The curve's level at [hz]: each band's gain at its centre, a
/// Catmull-Rom spline between them in log frequency, and the end bands'
/// gains held beyond them.
double eqLevelAt(List<double> gains, double hz) {
  if (gains.isEmpty) return 0;
  final x = math.log(hz);
  final centres = [for (final band in eqBands) math.log(band.toDouble())];
  if (x <= centres.first) return gains.first;
  if (x >= centres.last) return gains.last;
  var i = 0;
  while (x > centres[i + 1]) {
    i++;
  }
  final t = (x - centres[i]) / (centres[i + 1] - centres[i]);
  final p0 = gains[math.max(i - 1, 0)];
  final p1 = gains[i];
  final p2 = gains[i + 1];
  final p3 = gains[math.min(i + 2, gains.length - 1)];
  final t2 = t * t;
  final t3 = t2 * t;
  return 0.5 *
      (2 * p1 +
          (-p0 + p2) * t +
          (2 * p0 - 5 * p1 + 4 * p2 - p3) * t2 +
          (-p0 + 3 * p1 - 3 * p2 + p3) * t3);
}

/// Paints the curve across its box, 0 dB through the middle.
class EqCurvePainter extends CustomPainter {
  const EqCurvePainter(this.gains, {required this.enabled});

  final List<double> gains;
  final bool enabled;

  double _y(double db, Size size) =>
      size.height / 2 - (db / eqRangeDb) * (size.height / 2 - 4);

  @override
  void paint(Canvas canvas, Size size) {
    final grid = Paint()
      ..color = NfColors.line
      ..strokeWidth = 1;
    canvas.drawLine(
      Offset(0, size.height / 2),
      Offset(size.width, size.height / 2),
      grid..color = NfColors.lineStrong,
    );
    for (final band in eqBands) {
      final x = eqFraction(band.toDouble()) * size.width;
      canvas.drawLine(
        Offset(x, 0),
        Offset(x, size.height),
        grid..color = NfColors.line,
      );
    }
    final path = Path();
    const steps = 160;
    for (var s = 0; s <= steps; s++) {
      final fraction = s / steps;
      final hz = _low * math.pow(_high / _low, fraction);
      final point = Offset(
        fraction * size.width,
        _y(eqLevelAt(gains, hz), size),
      );
      if (s == 0) {
        path.moveTo(point.dx, point.dy);
      } else {
        path.lineTo(point.dx, point.dy);
      }
    }
    final ink = enabled ? NfColors.accent : NfColors.text3;
    final fill = Path.from(path)
      ..lineTo(size.width, size.height / 2)
      ..lineTo(0, size.height / 2)
      ..close();
    canvas
      ..drawPath(fill, Paint()..color = ink.withValues(alpha: 0.12))
      ..drawPath(
        path,
        Paint()
          ..color = ink
          ..style = PaintingStyle.stroke
          ..strokeWidth = 2
          ..strokeJoin = StrokeJoin.round,
      );
    for (var i = 0; i < eqBands.length && i < gains.length; i++) {
      canvas.drawCircle(
        Offset(
          eqFraction(eqBands[i].toDouble()) * size.width,
          _y(gains[i], size),
        ),
        3,
        Paint()..color = ink,
      );
    }
  }

  @override
  bool shouldRepaint(EqCurvePainter old) =>
      old.enabled != enabled || !_same(old.gains, gains);

  static bool _same(List<double> a, List<double> b) {
    if (a.length != b.length) return false;
    for (var i = 0; i < a.length; i++) {
      if (a[i] != b[i]) return false;
    }
    return true;
  }
}
