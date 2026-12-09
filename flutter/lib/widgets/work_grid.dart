// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../graphql/query.dart';
import '../layout/window.dart';
import '../models/work.dart';
import 'nf_button.dart';
import 'nf_state.dart';
import 'rail.dart';
import 'rollout.dart';
import 'work_card.dart';

/// A paged poster grid as a sliver, loading more as it nears the end.
class SliverWorkGrid extends StatelessWidget {
  const SliverWorkGrid({
    super.key,
    required this.pager,
    this.emptyTitle = 'Nothing here yet',
    this.emptyMessage,
    this.meta,
    this.match,
  });

  final Pager<WorkSummary> pager;
  final String emptyTitle;
  final String? emptyMessage;

  /// The line under a card's title, where it isn't the card's own.
  final String? Function(WorkSummary work)? meta;

  /// Why search found a card, drawn in the accent ahead of its line.
  final String? Function(WorkSummary work)? match;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return SignalBuilder(
      builder: (context) {
        final items = pager.items.value;
        if (pager.waiting.value ||
            (items.isEmpty &&
                pager.hasMore.value &&
                pager.error.value == null)) {
          return SliverPadding(
            padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 32),
            sliver: SliverLayoutBuilder(
              builder: (context, constraints) {
                final columns = posterColumns(constraints.crossAxisExtent);
                return SliverGrid.builder(
                  gridDelegate: posterGridDelegate(
                    columns,
                    constraints.crossAxisExtent,
                  ),
                  itemCount: columns * 3,
                  itemBuilder: (_, _) => const PosterSkeleton(),
                );
              },
            ),
          );
        }
        final failure = pager.error.value;
        if (failure != null && items.isEmpty) {
          return SliverFillRemaining(
            hasScrollBody: false,
            child: NfState.error(
              title: 'This didn’t load',
              message: failure.toString(),
              retry: pager.refresh,
            ),
          );
        }
        if (items.isEmpty) {
          return SliverFillRemaining(
            hasScrollBody: false,
            child: NfState(title: emptyTitle, message: emptyMessage),
          );
        }
        // New results roll out afresh; a page appended rolls out on its own.
        return Rollout(
          key: ValueKey(pager.refreshes.value),
          length: items.length,
          child: SliverPadding(
            padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 32),
            sliver: SliverMainAxisGroup(
              slivers: [
                SliverLayoutBuilder(
                  builder: (context, constraints) {
                    final columns = posterColumns(constraints.crossAxisExtent);
                    return SliverGrid.builder(
                      gridDelegate: posterGridDelegate(
                        columns,
                        constraints.crossAxisExtent,
                      ),
                      itemCount: items.length,
                      itemBuilder: (context, index) {
                        // Failing rebuilds this, so asking again from here would
                        // retry for as long as the failure lasts. The button does.
                        if (failure == null &&
                            index >= items.length - columns * 3 &&
                            pager.hasMore.value) {
                          WidgetsBinding.instance.addPostFrameCallback(
                            (_) => pager.loadMore(),
                          );
                        }
                        return RolloutItem(
                          index: index,
                          child: WorkCard(
                            work: items[index],
                            meta: meta?.call(items[index]),
                            match: match?.call(items[index]),
                          ),
                        );
                      },
                    );
                  },
                ),
                if (failure != null)
                  SliverToBoxAdapter(
                    child: Padding(
                      padding: const EdgeInsets.only(top: 20),
                      child: Center(
                        child: NfButton(
                          label: 'Load more',
                          onPressed: pager.loadMore,
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        );
      },
    );
  }
}

/// [columns] poster cards across [width], each with room for its caption.
SliverGridDelegate posterGridDelegate(int columns, double width) {
  final cell = (width - (columns - 1) * 12) / columns;
  return SliverGridDelegateWithFixedCrossAxisCount(
    crossAxisCount: columns,
    crossAxisSpacing: 12,
    mainAxisSpacing: 16,
    mainAxisExtent: cell * 3 / 2 + 46,
  );
}
