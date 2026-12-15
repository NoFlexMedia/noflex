// SPDX-License-Identifier: AGPL-3.0-only
//
// An order with sections as one list (DESIGN.md, Browsing a long list): every
// title has its place from the start, and a section reads its titles from its
// own cursor once the grid builds its places.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/work_sections.data.gql.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../theme.dart';
import '../../widgets/rail.dart';
import '../../widgets/work_card.dart';
import '../../widgets/work_grid.dart';

/// The orders `workSections` divides. The rest stay a plain paged list.
final sectionedSorts = {
  GSortOrder.TITLE_ASC,
  GSortOrder.TITLE_DESC,
  GSortOrder.YEAR_ASC,
  GSortOrder.YEAR_DESC,
  GSortOrder.DATE_RELEASED_DESC,
};

class WorkSection {
  const WorkSection({
    required this.key,
    required this.label,
    required this.count,
    required this.after,
    required this.start,
  });

  final String key;
  final String label;
  final int count;

  /// The `works` cursor its first title follows; null for the first section.
  final String? after;

  /// Where its first title sits in the whole list.
  final int start;
}

/// A section's titles past this many further on are read before they show.
const _readAhead = 24;

/// How long a section that failed to read waits before it's asked again.
const _retryAfter = Duration(seconds: 5);

class SectionedWorks {
  SectionedWorks(Iterable<GWorkSectionsData_workSections> rows, this._fetch)
    : sections = _place(rows) {
    _read = [for (final _ in sections) signal<List<WorkSummary>>(const [])];
  }

  static List<WorkSection> _place(
    Iterable<GWorkSectionsData_workSections> rows,
  ) {
    var start = 0;
    return [
      for (final row in rows)
        if (row.count > 0)
          WorkSection(
            key: row.key,
            label: row.label,
            count: row.count,
            after: row.after,
            start: (start += row.count) - row.count,
          ),
    ];
  }

  final List<WorkSection> sections;
  final Future<(List<WorkSummary>, String?)> Function(String? after) _fetch;
  late final List<Signal<List<WorkSummary>>> _read;
  final _next = <int, String?>{};
  final _wanted = <int, int>{};
  final _reading = <int>{};
  final _failed = <int, DateTime>{};
  var _disposed = false;

  int get total =>
      sections.isEmpty ? 0 : sections.last.start + sections.last.count;

  /// The section holding the title at [index].
  int sectionAt(int index) {
    var low = 0;
    var high = sections.length - 1;
    while (low < high) {
      final mid = (low + high + 1) ~/ 2;
      if (sections[mid].start <= index) {
        low = mid;
      } else {
        high = mid - 1;
      }
    }
    return low;
  }

  /// The title at [index], or null until its section has read that far.
  /// Asking is what reads it, so call this from where the place is built.
  WorkSummary? at(int index) {
    final s = sectionAt(index);
    final within = index - sections[s].start;
    final read = _read[s].value;
    if (within + _readAhead >= read.length) _want(s, within + _readAhead);
    return within < read.length ? read[within] : null;
  }

  void _want(int s, int upTo) {
    final wanted = _wanted[s] ?? -1;
    if (upTo > wanted) _wanted[s] = upTo;
    final failed = _failed[s];
    if (failed != null && DateTime.now().difference(failed) < _retryAfter) {
      return;
    }
    if (_reading.add(s)) unawaited(_readSection(s));
  }

  Future<void> _readSection(int s) async {
    final section = sections[s];
    final into = _read[s];
    try {
      while (!_disposed) {
        final have = into.peek().length;
        if (have >= section.count || have > (_wanted[s] ?? -1)) return;
        if (have > 0 && _next[s] == null) return;
        final (page, next) = await _fetch(have == 0 ? section.after : _next[s]);
        if (_disposed) return;
        // A page runs on into the next section; the list may also have
        // changed since it was divided. Its places hold either way.
        final room = section.count - have;
        _next[s] = next;
        _failed.remove(s);
        into.value = [...into.peek(), ...page.take(room)];
        if (page.isEmpty) return;
      }
    } on Exception {
      _failed[s] = DateTime.now();
    } finally {
      _reading.remove(s);
    }
  }

  void dispose() => _disposed = true;
}

/// Where a [SliverSectionedGrid] laid its rows out, for jumping and for
/// telling which section is at the top.
typedef GridGeometry = ({double top, int columns, double row});

/// Every place of [works] as one grid, its cards in once their section reads
/// them and the app's poster skeletons until then.
class SliverSectionedGrid extends StatelessWidget {
  const SliverSectionedGrid({
    super.key,
    required this.works,
    required this.onLayout,
  });

  final SectionedWorks works;
  final void Function(GridGeometry geometry) onLayout;

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    return SliverLayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.crossAxisExtent;
        final columns = posterColumns(width);
        final delegate = posterGridDelegate(
          columns,
          width,
        ) as SliverGridDelegateWithFixedCrossAxisCount;
        onLayout((
          top: constraints.precedingScrollExtent,
          columns: columns,
          row: delegate.mainAxisExtent! + delegate.mainAxisSpacing,
        ));
        return SliverGrid.builder(
          gridDelegate: delegate,
          itemCount: works.total,
          itemBuilder: (context, index) => SignalBuilder(
            builder: (context) {
              final work = works.at(index);
              return AnimatedSwitcher(
                duration: still ? Duration.zero : NfMotion.fast,
                child: work == null
                    ? const PosterSkeleton()
                    : WorkCard(key: ValueKey(work.id), work: work),
              );
            },
          ),
        );
      },
    );
  }
}
