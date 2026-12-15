// SPDX-License-Identifier: AGPL-3.0-only
//
// A filterable grid over one category or library. The web's full rule editor
// stays on the web; this is the sort and the watched state you'd reach for on a
// couch.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/work_sections.data.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/session.dart';
import '../../theme.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/work_grid.dart';
import 'jump_rail.dart';
import 'work_sections.dart';

enum WatchFilter { all, unwatched, watched, favorites }

const sortLabels = {
  GSortOrder.DATE_ADDED_DESC: 'Recently added',
  GSortOrder.TITLE_ASC: 'Title A–Z',
  GSortOrder.TITLE_DESC: 'Title Z–A',
  GSortOrder.YEAR_DESC: 'Newest',
  GSortOrder.YEAR_ASC: 'Oldest',
  GSortOrder.DATE_RELEASED_DESC: 'Recently released',
  GSortOrder.RANDOM: 'Shuffle',
};

GWorkFilterInput? buildFilter(WatchFilter filter) {
  final user = getIt<SessionService>().viewer.value?.id;
  if (user == null) return null;
  return switch (filter) {
    WatchFilter.all => null,
    WatchFilter.favorites => GWorkFilterInput((b) => b.favoriteFor = user),
    WatchFilter.watched || WatchFilter.unwatched => GWorkFilterInput(
      (b) => b.watched
        ..userId = user
        ..watched = filter == WatchFilter.watched,
    ),
  };
}

typedef WorkPage = Future<(List<WorkSummary>, String?)> Function(
  String? after,
  GWorkFilterInput? filter,
  GSortOrder sort,
);

typedef WorkSectionsPage =
    Future<Iterable<GWorkSectionsData_workSections>> Function(
      GWorkFilterInput? filter,
      GSortOrder sort,
    );

/// The sort and filter chips above the grid.
const _toolbarHeight = 52.0;

/// The space above the grid's first row.
const _gridTop = 8.0;

class WorkBrowser extends StatefulWidget {
  const WorkBrowser({
    super.key,
    required this.page,
    this.sections,
    this.sortKey,
    this.header,
  });

  final WorkPage page;

  /// How the list divides in an order with sections, for one continuous grid
  /// with the jump rail.
  final WorkSectionsPage? sections;

  /// The preference remembering this place's order: [librarySortKey] or
  /// [categorySortKey].
  final String? sortKey;
  final Widget? header;

  @override
  State<WorkBrowser> createState() => _WorkBrowserState();
}

class _WorkBrowserState extends State<WorkBrowser> {
  late final _sort = signal(
    getIt<SessionService>().browseSorts.peek()[widget.sortKey] ??
        GSortOrder.DATE_ADDED_DESC,
  );
  final _filter = signal(WatchFilter.all);
  late final _pager = Pager<WorkSummary>(
    (after) => widget.page(after, buildFilter(_filter.value), _sort.value),
  );
  final _scroll = ScrollController();

  /// The list as sections, while its order has them; null for a plain list.
  final _works = signal<SectionedWorks?>(null);

  /// The section at the top of the grid.
  final _current = signal(0);
  GridGeometry? _geometry;

  /// Where the last jump landed: its section stays lit there, even when the
  /// row at the top starts with the section before.
  ({int section, double offset})? _landed;
  var _generation = 0;

  @override
  void initState() {
    super.initState();
    _scroll.addListener(_follow);
    unawaited(_refresh());
  }

  @override
  void dispose() {
    _scroll.dispose();
    _works.peek()?.dispose();
    super.dispose();
  }

  Future<void> _refresh() async {
    final generation = ++_generation;
    final sort = _sort.value;
    final filter = buildFilter(_filter.value);
    final divide = widget.sections;
    SectionedWorks? works;
    if (divide != null && sectionedSorts.contains(sort)) {
      try {
        works = SectionedWorks(
          await divide(filter, sort),
          (after) => widget.page(after, filter, sort),
        );
      } on Exception {
        // A linked server from before sections lists its titles plainly.
      }
      if (generation != _generation) {
        works?.dispose();
        return;
      }
    }
    _works.peek()?.dispose();
    _landed = null;
    batch(() {
      _works.value = works != null && works.total > 0 ? works : null;
      _current.value = 0;
    });
    if (_works.peek() == null) await _pager.refresh();
  }

  void _changed() {
    if (_scroll.hasClients) _scroll.jumpTo(0);
    unawaited(_refresh());
  }

  Future<void> _chooseSort() async {
    final choice = await pickOption(
      title: 'Sort by',
      selected: _sort.value,
      options: [
        for (final entry in sortLabels.entries)
          NfOption(entry.key, entry.value),
      ],
    );
    if (choice == null) return;
    _sort.value = choice;
    final key = widget.sortKey;
    if (key != null) {
      unawaited(getIt<SessionService>().rememberSort(key, choice));
    }
    _changed();
  }

  void _laidOut(GridGeometry geometry) {
    if (geometry == _geometry) return;
    _geometry = geometry;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _follow();
    });
  }

  void _follow() {
    final works = _works.peek();
    final geometry = _geometry;
    if (works == null || geometry == null || !_scroll.hasClients) return;
    final offset = _scroll.offset;
    final landed = _landed;
    if (landed != null && (offset - landed.offset).abs() < 1) {
      _current.value = landed.section;
      return;
    }
    _landed = null;
    // A row counts as passed once most of it has scrolled away.
    final row = math.max(
      0,
      ((offset - geometry.top) / geometry.row + 0.3).floor(),
    );
    _current.value = works.sectionAt(
      math.min(works.total - 1, row * geometry.columns),
    );
  }

  /// Scrolls the grid so [section]'s first title is in the top row.
  void _jump(int section) {
    final works = _works.peek();
    final geometry = _geometry;
    if (works == null || geometry == null || !_scroll.hasClients) return;
    final row = works.sections[section].start ~/ geometry.columns;
    // The grid's own top padding stays above the row, as at the start.
    final offset = row == 0
        ? 0.0
        : math.min(
            geometry.top + row * geometry.row - _gridTop,
            _scroll.position.maxScrollExtent,
          );
    _landed = (section: section, offset: offset);
    _scroll.jumpTo(offset);
    _current.value = section;
  }

  KeyEventResult _typed(FocusNode node, KeyEvent event) {
    final works = _works.peek();
    final typed = event.character;
    final keyboard = HardwareKeyboard.instance;
    if (works == null ||
        event is! KeyDownEvent ||
        typed == null ||
        typed.length != 1 ||
        keyboard.isControlPressed ||
        keyboard.isMetaPressed ||
        keyboard.isAltPressed) {
      return KeyEventResult.ignored;
    }
    final key = RegExp(r'\d').hasMatch(typed) ? '#' : typed.toUpperCase();
    final section = works.sections.indexWhere((s) => s.key == key);
    if (section < 0) return KeyEventResult.ignored;
    _jump(section);
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final compact = context.windowClass.isCompact;
    return Focus(
      autofocus: true,
      onKeyEvent: _typed,
      child: SignalBuilder(
        builder: (context) {
          final works = _works.value;
          final labels = [
            for (final section in works?.sections ?? const <WorkSection>[])
              section.label,
          ];
          final railed = labels.length > 1;
          final right = railed
              ? math.max(gutter, jumpRailWidth(labels, compact: compact))
              : gutter;
          return Stack(
            children: [
              RefreshIndicator(
                onRefresh: _refresh,
                child: CustomScrollView(
                  controller: _scroll,
                  // The rail stands in for a scrollbar.
                  scrollBehavior: railed
                      ? ScrollConfiguration.of(context)
                            .copyWith(scrollbars: false)
                      : null,
                  slivers: [
                    ?widget.header,
                    SliverToBoxAdapter(
                      child: SizedBox(
                        height: _toolbarHeight,
                        child: SignalBuilder(
                          builder: (_) => ListView(
                            scrollDirection: Axis.horizontal,
                            padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 8),
                            children: [
                              NfChip(
                                sortLabels[_sort.value] ?? 'Sort',
                                icon: PhosphorIconsRegular.sortAscending,
                                onTap: _chooseSort,
                                size: NfChipSize.regular,
                              ),
                              const SizedBox(width: 8),
                              for (final (filter, label) in const [
                                (WatchFilter.all, 'All'),
                                (WatchFilter.unwatched, 'Unwatched'),
                                (WatchFilter.watched, 'Watched'),
                                (WatchFilter.favorites, 'Favorites'),
                              ])
                                Padding(
                                  padding: const EdgeInsets.only(right: 8),
                                  child: NfChip(
                                    label,
                                    selected: _filter.value == filter,
                                    onTap: () {
                                      _filter.value = filter;
                                      _changed();
                                    },
                                    size: NfChipSize.regular,
                                  ),
                                ),
                            ],
                          ),
                        ),
                      ),
                    ),
                    if (works != null)
                      SliverPadding(
                        padding: EdgeInsets.fromLTRB(
                          gutter,
                          _gridTop,
                          right,
                          32,
                        ),
                        sliver: SliverSectionedGrid(
                          works: works,
                          onLayout: _laidOut,
                        ),
                      )
                    else
                      SliverWorkGrid(
                        pager: _pager,
                        emptyTitle: 'Nothing matches',
                        emptyMessage: 'Try another filter.',
                      ),
                  ],
                ),
              ),
              if (railed)
                Positioned(
                  top: _toolbarHeight,
                  bottom: 16,
                  right: 0,
                  width: right,
                  child: JumpRail(
                    labels: labels,
                    current: _current,
                    onJump: _jump,
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

/// A plain title bar for pages pushed from the shell.
class NfPageBar extends StatelessWidget implements PreferredSizeWidget {
  const NfPageBar({super.key, required this.title, this.actions});

  final String title;
  final List<Widget>? actions;

  @override
  Size get preferredSize => const Size.fromHeight(56);

  @override
  Widget build(BuildContext context) => AppBar(
    backgroundColor: NfColors.bg,
    surfaceTintColor: Colors.transparent,
    foregroundColor: NfColors.text,
    title: Text(title, style: nfText(17, weight: 650, letterSpacing: -0.3)),
    actions: actions,
  );
}
