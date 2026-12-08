// SPDX-License-Identifier: AGPL-3.0-only
//
// The viewer's arrangement of the navigation: each destination a row to drag,
// move up or down, or hide. Every change shows in the navigation at once
// (`navigation.dart` keeps it on the server a moment later). In Account →
// Sidebar, and from the sidebar's own menu.

import 'package:material_ui/material_ui.dart';
import 'package:flutter/semantics.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import 'navigation.dart';

/// The editor in a sheet, over wherever the viewer is.
Future<void> openNavigationEditor() => getIt<NavService>().openSheet<void>(
  (context) => SingleChildScrollView(
    padding: const EdgeInsets.fromLTRB(20, 20, 20, 24),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: MainAxisSize.min,
      children: [
        Text('Customize sidebar', style: NfType.sectionTitle),
        const SizedBox(height: 12),
        const NavigationEditor(),
      ],
    ),
  ),
);

class NavigationEditor extends SignalWidget {
  const NavigationEditor({super.key});

  /// Drop the row at [from] at [to], counted among the rest, never above
  /// Home.
  void _reorder(List<Destination> rows, int from, int to) {
    if (from == 0) return;
    final moving = rows[from].id;
    final others = [
      for (final row in rows)
        if (row.id != moving) row.id,
    ];
    final at = to < 1 ? 1 : to;
    if (at >= others.length) {
      placeDestination(moving, others.last, after: true);
    } else {
      placeDestination(moving, others[at], after: false);
    }
  }

  @override
  Widget build(BuildContext context) {
    final rows = destinations();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text(
          'Drag a row, or use its arrows, to change the order. A hidden '
          'destination stays in Browse. On a phone, the bar holds Home and '
          'your first two; the rest are under Browse.',
          style: NfType.caption,
        ),
        const SizedBox(height: 12),
        ReorderableListView.builder(
          shrinkWrap: true,
          physics: const NeverScrollableScrollPhysics(),
          buildDefaultDragHandles: false,
          itemCount: rows.length,
          onReorderItem: (from, to) => _reorder(rows, from, to),
          proxyDecorator: (child, _, animation) => AnimatedBuilder(
            animation: animation,
            builder: (context, child) {
              final lift = NfMotion.easeOut.transform(animation.value);
              return Transform.scale(
                scale: 1 + 0.02 * lift,
                child: Material(
                  color: NfColors.surface3,
                  elevation: 10 * lift,
                  shadowColor: Colors.black,
                  borderRadius: BorderRadius.circular(NfRadii.m),
                  child: child,
                ),
              );
            },
            child: child,
          ),
          itemBuilder: (context, index) => _Row(
            key: ValueKey(rows[index].id),
            destination: rows[index],
            index: index,
            first: index <= 1,
            last: index == rows.length - 1,
          ),
        ),
        const SizedBox(height: 14),
        Align(
          alignment: Alignment.centerLeft,
          child: NfButton(
            label: 'Reset to default',
            style: NfButtonStyle.ghost,
            size: NfButtonSize.small,
            icon: const Icon(PhosphorIconsRegular.arrowCounterClockwise),
            onPressed: navigationArranged() ? resetNavigation : null,
          ),
        ),
      ],
    );
  }
}

class _Row extends StatelessWidget {
  const _Row({
    super.key,
    required this.destination,
    required this.index,
    required this.first,
    required this.last,
  });

  final Destination destination;
  final int index;

  /// Nothing above it but Home, which stays first.
  final bool first;
  final bool last;

  @override
  Widget build(BuildContext context) {
    final home = destination.id == homeId;
    final hidden = destination.hidden;
    return Semantics(
      label: destination.label,
      value: hidden ? 'Hidden' : 'Shown',
      customSemanticsActions: {
        if (!home && !first)
          const CustomSemanticsAction(label: 'Move up'): () =>
              moveDestination(destination.id, -1),
        if (!home && !last)
          const CustomSemanticsAction(label: 'Move down'): () =>
              moveDestination(destination.id, 1),
      },
      child: Material(
        color: Colors.transparent,
        child: Padding(
          padding: const EdgeInsets.symmetric(vertical: 2),
          child: Row(
            children: [
              SizedBox(
                width: 36,
                height: 44,
                child: home
                    ? const Tooltip(
                        message: 'Home stays first',
                        child: Icon(
                          PhosphorIconsRegular.lockSimple,
                          size: 16,
                          color: NfColors.text3,
                        ),
                      )
                    : ReorderableDragStartListener(
                        index: index,
                        child: const MouseRegion(
                          cursor: SystemMouseCursors.grab,
                          child: Icon(
                            PhosphorIconsRegular.dotsSixVertical,
                            size: 20,
                            color: NfColors.text3,
                          ),
                        ),
                      ),
              ),
              AnimatedOpacity(
                opacity: hidden ? 0.45 : 1,
                duration: MediaQuery.disableAnimationsOf(context)
                    ? Duration.zero
                    : NfMotion.fast,
                child: Icon(destination.icon, size: 19, color: NfColors.text2),
              ),
              const SizedBox(width: 12),
              Expanded(
                child: AnimatedDefaultTextStyle(
                  duration: MediaQuery.disableAnimationsOf(context)
                      ? Duration.zero
                      : NfMotion.fast,
                  style: nfText(
                    14.5,
                    weight: 550,
                    color: hidden ? NfColors.text3 : NfColors.text,
                  ),
                  child: Text(
                    destination.label,
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                  ),
                ),
              ),
              if (!home) ...[
                ExcludeSemantics(
                  child: NfIconButton(
                    icon: PhosphorIconsRegular.arrowUp,
                    label: 'Move up',
                    size: 36,
                    iconSize: 17,
                    color: NfColors.text2,
                    onPressed: first
                        ? null
                        : () => moveDestination(destination.id, -1),
                  ),
                ),
                ExcludeSemantics(
                  child: NfIconButton(
                    icon: PhosphorIconsRegular.arrowDown,
                    label: 'Move down',
                    size: 36,
                    iconSize: 17,
                    color: NfColors.text2,
                    onPressed: last
                        ? null
                        : () => moveDestination(destination.id, 1),
                  ),
                ),
                const SizedBox(width: 6),
              ],
              // Home always shows, so it has nothing to switch.
              if (home)
                const SizedBox(width: 52)
              else
                Switch(
                  value: !hidden,
                  onChanged: (show) =>
                      setDestinationHidden(destination.id, hidden: !show),
                ),
            ],
          ),
        ),
      ),
    );
  }
}
