// SPDX-License-Identifier: AGPL-3.0-only
//
// What titles outside the library are drawn with: their card, rails and
// grids of them.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/semantics.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../utils/images.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_press.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/poster_flight.dart';
import '../../widgets/rail.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import '../../widgets/work_grid.dart';
import 'requests.dart';
import 'title_screen.dart';

/// A discovered title's page: its library page once the viewer can play it.
void openDiscovered(Discovered item, {PosterFlight? flight}) {
  final work = item.work;
  if (work != null) {
    openWork(work, flight: flight);
    return;
  }
  // Nothing to ask the providers about.
  if (item.externalIds.isEmpty) return;
  unawaited(
    getIt<NavService>().push(DiscoverTitleScreen(seed: item, flight: flight)),
  );
}

/// A title from a discovery provider. One the viewer can play is the
/// library's own card; the rest open their page here, and offer to be
/// requested or kept on the watchlist.
class DiscoverCard extends StatefulWidget {
  const DiscoverCard({super.key, required this.item, this.meta});

  final Discovered item;

  /// The line under the title, in place of its year and kind.
  final String? meta;

  @override
  State<DiscoverCard> createState() => _DiscoverCardState();
}

class _DiscoverCardState extends State<DiscoverCard> {
  final _press = Press();
  final _hovered = signal(false);
  final _posterTag = Object();

  @override
  void dispose() {
    _press.dispose();
    super.dispose();
  }

  Future<void> _menu() async {
    final item = widget.item;
    final requests = getIt<RequestsService>();
    final saved = requests.discoveredSaved(item);
    final requestable =
        requests.requestFor(item) == null && requests.canRequest(item.kind);
    final choice = await pickOption<String>(
      title: item.title,
      subtitle: [
        if (item.year != null) '${item.year}',
        titleCase(item.kind.name),
      ].join(' · '),
      options: [
        const NfOption(
          'open',
          'Open',
          leading: Icon(PhosphorIconsRegular.arrowSquareOut, size: 18),
        ),
        if (requestable)
          const NfOption(
            'request',
            'Request',
            leading: Icon(PhosphorIconsRegular.plus, size: 18),
          ),
        NfOption(
          'watchlist',
          saved ? 'Remove from watchlist' : 'Add to watchlist',
          leading: Icon(
            saved
                ? PhosphorIconsFill.bookmarkSimple
                : PhosphorIconsRegular.bookmarkSimple,
            size: 18,
          ),
        ),
      ],
    );
    switch (choice) {
      case 'open':
        openDiscovered(item);
      case 'request':
        await requests.openRequest(item);
      case 'watchlist':
        await requests.toggleDiscovered(item);
    }
  }

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    final work = item.work;
    if (work != null) {
      return WorkCard(work: work, meta: widget.meta ?? item.credit);
    }
    final meta =
        widget.meta ??
        item.credit ??
        [
          if (item.year != null) '${item.year}',
          titleCase(item.kind.name),
        ].join(' · ');
    final still = MediaQuery.disableAnimationsOf(context);
    final pointer = !context.windowClass.isCompact;
    return SignalBuilder(
      builder: (context) {
        final requests = getIt<RequestsService>();
        final request = requests.requestFor(item);
        final saved = requests.discoveredSaved(item);
        final hovered = _hovered.value;
        // Says why the viewer's own request is there, as My requests does.
        final line =
            widget.meta == null &&
                item.credit == null &&
                request != null &&
                request.mine &&
                request.origin == GRequestOrigin.WATCHLIST
            ? 'From your Watchlist'
            : meta;
        final requestable = request == null && requests.canRequest(item.kind);
        final picture = AspectRatio(
          aspectRatio: 2 / 3,
          child: Stack(
            fit: StackFit.expand,
            children: [
              PosterHero(
                tag: _posterTag,
                work: item.art,
                kind: ArtKind.poster,
                radius: NfRadii.m,
              ),
              DecoratedBox(
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(NfRadii.m),
                  border: Border.all(color: NfColors.line),
                ),
              ),
              if (request != null)
                Positioned(
                  left: 8,
                  right: 8,
                  bottom: 8,
                  child: NfStatusChip.request(
                    request.status.name,
                    progress: request.progress,
                    solid: true,
                  ),
                ),
              // The bookmark shows while saved, and with a pointer over the
              // card; on touch it's always there, as the page has Request.
              Positioned(
                top: 8,
                right: 8,
                child: AnimatedOpacity(
                  opacity: saved || hovered || !pointer ? 1 : 0,
                  duration: still ? Duration.zero : NfMotion.fast,
                  child: _RoundButton(
                    icon: saved
                        ? PhosphorIconsFill.bookmarkSimple
                        : PhosphorIconsRegular.bookmarkSimple,
                    color: saved ? NfColors.accent : NfColors.text,
                    label: saved
                        ? 'Remove ${item.title} from your watchlist'
                        : 'Add ${item.title} to your watchlist',
                    onTap: () => unawaited(requests.toggleDiscovered(item)),
                  ),
                ),
              ),
              if (pointer && requestable)
                Positioned(
                  right: 10,
                  bottom: 12,
                  child: AnimatedScale(
                    scale: hovered ? 1 : 0.7,
                    duration: still ? Duration.zero : NfMotion.base,
                    curve: NfMotion.spring,
                    child: AnimatedOpacity(
                      opacity: hovered ? 1 : 0,
                      duration: still ? Duration.zero : NfMotion.fast,
                      child: IgnorePointer(
                        ignoring: !hovered,
                        child: _RoundButton(
                          icon: PhosphorIconsBold.plus,
                          label: 'Request ${item.title}',
                          size: 40,
                          light: true,
                          onTap: () => unawaited(requests.openRequest(item)),
                        ),
                      ),
                    ),
                  ),
                ),
            ],
          ),
        );
        return Semantics(
          button: true,
          label: [item.title, line].where((p) => p.isNotEmpty).join(', '),
          customSemanticsActions: {
            const CustomSemanticsAction(label: 'More actions'): () =>
                unawaited(_menu()),
          },
          child: InkWell(
            onTap: () {
              Rollout.settle(context);
              openDiscovered(
                item,
                flight: PosterFlight(
                  tag: _posterTag,
                  width: context.size!.width,
                ),
              );
            },
            onLongPress: () => unawaited(_menu()),
            onSecondaryTap: () => unawaited(_menu()),
            onHighlightChanged: _press.update,
            onHover: (hovering) => _hovered.value = hovering,
            hoverColor: Colors.transparent,
            borderRadius: BorderRadius.circular(NfRadii.m),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                NfSink(
                  press: _press,
                  child: AnimatedContainer(
                    duration: still ? Duration.zero : NfMotion.cardLift,
                    curve: NfMotion.easeOut,
                    transform: Matrix4.translationValues(
                      0,
                      hovered ? -NfMotion.cardLiftBy : 0,
                      0,
                    ),
                    child: picture,
                  ),
                ),
                const SizedBox(height: 8),
                Text(
                  item.title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(13.5, weight: 600, height: 1.25),
                ),
                if (line.isNotEmpty)
                  Text(
                    line,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    style: nfText(12, color: NfColors.text3, height: 1.3),
                  ),
              ],
            ),
          ),
        );
      },
    );
  }
}

class _RoundButton extends StatelessWidget {
  const _RoundButton({
    required this.icon,
    required this.label,
    required this.onTap,
    this.color = NfColors.text,
    this.size = 32,
    this.light = false,
  });

  final IconData icon;
  final String label;
  final VoidCallback onTap;
  final Color color;
  final double size;
  final bool light;

  @override
  Widget build(BuildContext context) => Tooltip(
    message: label,
    child: Semantics(
      button: true,
      label: label,
      excludeSemantics: true,
      child: NfPressable(
        scale: NfMotion.pressScaleSmall,
        builder: (context, onPress) => Material(
          color: light ? const Color(0xEBFFFFFF) : const Color(0x9E07080B),
          shape: const CircleBorder(),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: onTap,
            onHighlightChanged: onPress,
            child: SizedBox.square(
              dimension: size,
              child: Icon(
                icon,
                size: size / 2,
                color: light ? const Color(0xFF0B0C0F) : color,
              ),
            ),
          ),
        ),
      ),
    ),
  );
}

/// `Rail`'s look for discovered titles.
class DiscoverRail extends StatelessWidget {
  const DiscoverRail({
    super.key,
    required this.title,
    required this.items,
    this.eyebrow,
    this.onHeader,
    this.inset = true,
  });

  final String title;
  final String? eyebrow;
  final List<Discovered> items;
  final VoidCallback? onHeader;

  /// Whether it brings the window's gutter, rather than sitting in a page's.
  final bool inset;

  @override
  Widget build(BuildContext context) {
    final gutter = inset ? context.gutter : 0.0;
    final (cardWidth, height) = railCardSize(context, wide: false);
    return RailFrame(
      inset: inset,
      head: NfSectionHead(title, eyebrow: eyebrow, onTap: onHeader),
      height: height,
      list: ListView.separated(
        scrollDirection: Axis.horizontal,
        padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 0),
        itemCount: items.length,
        separatorBuilder: (_, _) => const SizedBox(width: 12),
        itemBuilder: (_, index) => SizedBox(
          width: cardWidth,
          child: RolloutItem(
            index: index,
            child: DiscoverCard(
              key: ValueKey(items[index].key),
              item: items[index],
            ),
          ),
        ),
      ),
    );
  }
}

/// Discovered titles in a poster grid, as a sliver.
class SliverDiscoverGrid extends StatelessWidget {
  const SliverDiscoverGrid({
    super.key,
    required this.items,
    this.meta,
    this.onEnd,
  });

  final List<Discovered> items;
  final String? Function(Discovered item)? meta;

  /// Called as the grid nears its end, for the next page.
  final VoidCallback? onEnd;

  @override
  Widget build(BuildContext context) => SliverLayoutBuilder(
    builder: (context, constraints) {
      final columns = posterColumns(constraints.crossAxisExtent);
      return SliverGrid.builder(
        gridDelegate: posterGridDelegate(columns, constraints.crossAxisExtent),
        itemCount: items.length,
        itemBuilder: (context, index) {
          if (onEnd != null && index >= items.length - columns * 2) {
            WidgetsBinding.instance.addPostFrameCallback((_) => onEnd!());
          }
          final item = items[index];
          return RolloutItem(
            index: index,
            child: DiscoverCard(
              key: ValueKey(item.key),
              item: item,
              meta: meta?.call(item),
            ),
          );
        },
      );
    },
  );
}

/// A poster grid while it loads.
class SliverPosterSkeletons extends StatelessWidget {
  const SliverPosterSkeletons({super.key, this.rows = 3});
  final int rows;

  @override
  Widget build(BuildContext context) => SliverLayoutBuilder(
    builder: (context, constraints) {
      final columns = posterColumns(constraints.crossAxisExtent);
      return SliverGrid.builder(
        gridDelegate: posterGridDelegate(columns, constraints.crossAxisExtent),
        itemCount: columns * rows,
        itemBuilder: (_, _) => const PosterSkeleton(),
      );
    },
  );
}
