// SPDX-License-Identifier: AGPL-3.0-only
//
// Favourite as a heart: filling it pops it on the spring with a ring
// breaking out of it, so the press reads as landing; emptying it just eases
// back. Reduced motion only swaps the fill.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../theme.dart';
import 'nf_button.dart';

class HeartButton extends StatefulWidget {
  const HeartButton({
    super.key,
    required this.on,
    required this.onPressed,
    required this.label,
    this.size = 44,
    this.iconSize = 22,
  });

  final bool on;
  final VoidCallback? onPressed;

  /// What the press does, for assistive tech: "Add to favorites".
  final String label;
  final double size;
  final double iconSize;

  @override
  State<HeartButton> createState() => _HeartButtonState();
}

class _HeartButtonState extends State<HeartButton>
    with SingleTickerProviderStateMixin {
  late final _pop = AnimationController(vsync: this, duration: NfMotion.slow);

  @override
  void didUpdateWidget(HeartButton old) {
    super.didUpdateWidget(old);
    if (widget.on && !old.on && !MediaQuery.disableAnimationsOf(context)) {
      unawaited(_pop.forward(from: 0));
    }
  }

  @override
  void dispose() {
    _pop.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final color = widget.on ? NfColors.heart : NfColors.text2;
    return NfIconButton(
      label: widget.label,
      size: widget.size,
      onPressed: widget.onPressed,
      glyph: AnimatedBuilder(
        animation: _pop,
        builder: (context, _) {
          final t = _pop.value;
          final popping = _pop.isAnimating;
          // Swells to 1.3, then springs back, dipping just under 1.
          final scale = !popping
              ? 1.0
              : t < 0.3
              ? 1 + 0.3 * NfMotion.easeOut.transform(t / 0.3)
              : 1.3 - 0.3 * NfMotion.spring.transform((t - 0.3) / 0.7);
          return CustomPaint(
            painter: popping ? _RingPainter(t, NfColors.heart) : null,
            child: Transform.scale(
              scale: scale,
              child: Icon(
                widget.on
                    ? PhosphorIconsFill.heart
                    : PhosphorIconsRegular.heart,
                size: widget.iconSize,
                color: color,
              ),
            ),
          );
        },
      ),
    );
  }
}

/// A ring that opens out of the heart and fades as it goes.
class _RingPainter extends CustomPainter {
  const _RingPainter(this.t, this.color);
  final double t;
  final Color color;

  @override
  void paint(Canvas canvas, Size size) {
    final grow = NfMotion.easeOut.transform(t);
    final radius = size.shortestSide * (0.4 + 0.55 * grow);
    canvas.drawCircle(
      size.center(Offset.zero),
      radius,
      Paint()
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.5 * (1 - grow) + 0.5
        ..color = color.withValues(alpha: 0.7 * (1 - grow)),
    );
  }

  @override
  bool shouldRepaint(_RingPainter old) => old.t != t;
}
