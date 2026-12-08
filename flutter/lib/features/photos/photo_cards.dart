// SPDX-License-Identifier: AGPL-3.0-only
//
// What Photos' cards (albums, people, places) share with a poster: a ⋮ over
// the corner that a pointer reveals by hovering or focusing the card (touch
// has the long press, and a right click opens the same menu), the lift under
// a pointer, and a grid of them arriving.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../layout/window.dart';
import '../../theme.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/work_card.dart';

/// Whether a card is hovered or focused, which shows its ⋮.
class CardReveal {
  final hovered = signal(false);
  final focused = signal(false);
  late final revealed = computed(() => hovered.value || focused.value);
}

class CardMenuButton extends SignalWidget {
  const CardMenuButton({super.key, required this.reveal, required this.onTap});

  final CardReveal reveal;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    if (context.windowClass.isCompact) return const SizedBox.shrink();
    final shown = reveal.revealed.value;
    return AnimatedOpacity(
      opacity: shown ? 1 : 0,
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : NfMotion.fast,
      child: IgnorePointer(
        ignoring: !shown,
        child: CardCornerButton(
          icon: PhosphorIconsBold.dotsThreeVertical,
          label: 'More actions',
          onTap: onTap,
        ),
      ),
    );
  }
}

/// A card's picture rising under a pointer, as a poster's does, in place
/// of a hover tint.
class CardLift extends SignalWidget {
  const CardLift({
    super.key,
    required this.reveal,
    required this.child,
    this.radius = NfRadii.m,
    this.circle = false,
  });

  final CardReveal reveal;
  final Widget child;
  final double radius;
  final bool circle;

  @override
  Widget build(BuildContext context) {
    final hovered = reveal.hovered.value;
    return AnimatedContainer(
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : NfMotion.cardLift,
      curve: NfMotion.easeOut,
      transform: Matrix4.translationValues(
        0,
        hovered ? -NfMotion.cardLiftBy : 0,
        0,
      ),
      decoration: BoxDecoration(
        shape: circle ? BoxShape.circle : BoxShape.rectangle,
        borderRadius: circle ? null : BorderRadius.circular(radius),
        boxShadow: [
          hovered
              ? const BoxShadow(
                  color: Color(0xF2000000),
                  offset: Offset(0, 26),
                  blurRadius: 44,
                  spreadRadius: -18,
                )
              : const BoxShadow(
                  color: Color(0xE6000000),
                  offset: Offset(0, 8),
                  blurRadius: 22,
                  spreadRadius: -14,
                ),
        ],
      ),
      child: child,
    );
  }
}

/// Cards arriving, in their grid's shape: [count] squares (circles for
/// people) with a caption under each.
class CardGridSkeleton extends StatelessWidget {
  const CardGridSkeleton({
    super.key,
    this.count = 8,
    this.minWidth = 190,
    this.circle = false,
  });

  final int count;
  final double minWidth;
  final bool circle;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return LayoutBuilder(
      builder: (context, constraints) {
        final room = constraints.maxWidth - gutter * 2;
        final columns = (room / minWidth).floor().clamp(2, 8);
        const gap = 14.0;
        final width = (room - gap * (columns - 1)) / columns;
        final side = circle ? width * 0.72 : width;
        return ListView(
          physics: const NeverScrollableScrollPhysics(),
          padding: EdgeInsets.fromLTRB(gutter, 16, gutter, 0),
          children: [
            Wrap(
              spacing: gap,
              runSpacing: 20,
              children: [
                for (var i = 0; i < count; i++)
                  SizedBox(
                    width: width,
                    child: Column(
                      crossAxisAlignment: circle
                          ? CrossAxisAlignment.center
                          : CrossAxisAlignment.start,
                      children: [
                        NfSkeleton(
                          width: side,
                          height: side,
                          radius: circle ? side / 2 : NfRadii.m,
                        ),
                        const SizedBox(height: 10),
                        NfSkeleton(width: width * 0.6, height: 12),
                        const SizedBox(height: 6),
                        NfSkeleton(width: width * 0.35, height: 10),
                      ],
                    ),
                  ),
              ],
            ),
          ],
        );
      },
    );
  }
}
