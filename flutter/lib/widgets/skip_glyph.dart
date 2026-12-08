// SPDX-License-Identifier: AGPL-3.0-only
//
// A skip button's arrow with the seconds it moves inside its circle, so the
// button says how far it goes.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../theme.dart';

/// Phosphor's circular arrow with [seconds] inside it. Everything is in
/// proportion to [size]: the circle's clear inside is 31% of the icon across,
/// and the arrowhead's bar reaches into it above the middle on its own side,
/// so the digits sit a little low and stay clear of both at any size.
class SkipGlyph extends StatelessWidget {
  const SkipGlyph({
    super.key,
    required this.seconds,
    required this.forward,
    this.size = 28,
    this.color = NfColors.text,
  });

  final int seconds;
  final bool forward;
  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) => SizedBox.square(
    dimension: size,
    child: Stack(
      children: [
        Icon(
          forward
              ? PhosphorIconsRegular.arrowClockwise
              : PhosphorIconsRegular.arrowCounterClockwise,
          size: size,
          color: color,
        ),
        Positioned.fill(
          child: CustomPaint(
            painter: _Seconds('$seconds', size: size, color: color),
          ),
        ),
      ],
    ),
  );
}

class _Seconds extends CustomPainter {
  _Seconds(this.text, {required this.size, required this.color});

  final String text;
  final double size;
  final Color color;

  /// Inter's figures stand 0.727 em tall.
  static const _figureHeight = 0.727;

  @override
  void paint(Canvas canvas, Size box) {
    final fontSize = size * 0.30;
    // Never scaled with the system's text size: it has to fit the circle.
    final painter = TextPainter(
      text: TextSpan(
        text: text,
        style: nfText(
          fontSize,
          weight: 700,
          color: color,
          height: 1,
          features: NfType.tabular,
        ),
      ),
      textDirection: TextDirection.ltr,
      textScaler: TextScaler.noScaling,
    )..layout();
    final baseline = painter.computeDistanceToActualBaseline(
      TextBaseline.alphabetic,
    );
    final figuresMiddle = size * 0.52;
    painter.paint(
      canvas,
      Offset(
        (box.width - painter.width) / 2,
        figuresMiddle + fontSize * _figureHeight / 2 - baseline,
      ),
    );
    painter.dispose();
  }

  @override
  bool shouldRepaint(_Seconds old) =>
      old.text != text || old.size != size || old.color != color;
}
