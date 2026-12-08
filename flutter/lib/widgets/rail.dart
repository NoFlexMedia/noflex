// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';

import '../layout/window.dart';
import '../models/work.dart';
import '../theme.dart';
import 'nf_state.dart';
import 'rollout.dart';
import 'work_card.dart';

/// A titled horizontal shelf of cards. Card size follows the window, so an
/// unfolded phone shows more of them rather than bigger ones.
class Rail extends StatelessWidget {
  const Rail({
    super.key,
    required this.title,
    required this.items,
    this.eyebrow,
    this.wide = false,
    this.onHeader,
  });

  final String title;
  final String? eyebrow;
  final List<WorkSummary> items;
  final bool wide;
  final VoidCallback? onHeader;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final (cardWidth, height) = railCardSize(context, wide: wide);
    return RailFrame(
      head: NfSectionHead(title, eyebrow: eyebrow, onTap: onHeader),
      height: height,
      list: ListView.separated(
        scrollDirection: Axis.horizontal,
        // Room for a hovered card to lift inside the list's clip.
        padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 0),
        itemCount: items.length,
        separatorBuilder: (_, _) => const SizedBox(width: 12),
        itemBuilder: (_, index) => SizedBox(
          width: cardWidth,
          child: RolloutItem(
            index: index,
            child: WorkCard(work: items[index], wide: wide),
          ),
        ),
      ),
    );
  }
}

/// A rail's cards: wider in a wider window, so it shows more of them rather
/// than bigger ones. Returns the card's width and the row's height.
(double, double) railCardSize(BuildContext context, {required bool wide}) {
  final width = MediaQuery.sizeOf(context).width;
  final cardWidth = wide
      ? (width * 0.72).clamp(240.0, 340.0)
      : (width * 0.34).clamp(116.0, 176.0);
  return (cardWidth, wide ? cardWidth * 9 / 16 : cardWidth * 3 / 2 + 46);
}

/// A rail's title above its row of cards, for rails of something else than
/// library works.
class RailFrame extends StatelessWidget {
  const RailFrame({
    super.key,
    required this.head,
    required this.height,
    required this.list,
    this.inset = true,
  });

  final Widget head;
  final double height;
  final Widget list;

  /// Whether the head brings the window's gutter, rather than sitting in a
  /// page's.
  final bool inset;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 28),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: EdgeInsets.symmetric(horizontal: inset ? context.gutter : 0),
          child: head,
        ),
        const SizedBox(height: 6),
        SizedBox(height: height + 6, child: list),
      ],
    ),
  );
}

/// A rail while its shelf loads, card for card in the shape of the one coming.
class RailSkeleton extends StatelessWidget {
  const RailSkeleton({super.key, this.wide = false});

  final bool wide;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final (cardWidth, height) = railCardSize(context, wide: wide);
    return RailFrame(
      // A section title's line.
      head: const SizedBox(
        height: 21,
        child: Align(
          alignment: Alignment.centerLeft,
          child: NfSkeleton(width: 200, height: 20, radius: NfRadii.xs),
        ),
      ),
      height: height,
      list: ListView.separated(
        scrollDirection: Axis.horizontal,
        physics: const NeverScrollableScrollPhysics(),
        padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 0),
        itemCount: 12,
        separatorBuilder: (_, _) => const SizedBox(width: 12),
        itemBuilder: (_, _) => SizedBox(
          width: cardWidth,
          child: wide ? const NfSkeleton() : const PosterSkeleton(),
        ),
      ),
    );
  }
}

/// A poster card while it loads: the picture, then its caption's two lines.
class PosterSkeleton extends StatelessWidget {
  const PosterSkeleton({super.key});

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const AspectRatio(aspectRatio: 2 / 3, child: NfSkeleton()),
        const SizedBox(height: 10),
        NfSkeleton(
          height: 12,
          width: constraints.maxWidth * 0.72,
          radius: NfRadii.xs,
        ),
        const SizedBox(height: 7),
        NfSkeleton(
          height: 10,
          width: constraints.maxWidth * 0.45,
          radius: NfRadii.xs,
        ),
      ],
    ),
  );
}
