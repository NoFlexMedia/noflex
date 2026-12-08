// SPDX-License-Identifier: AGPL-3.0-only
//
// Books and Audiobooks on a shelf of covers that orders by title, author,
// series, when added or when released, and turns into the series (fanned
// covers, each opening the series page) or the authors (by surname). The
// server keeps every order and grouping, so each is read a page at a time
// as the viewer scrolls, however large the shelf. Its order and view stay
// as they were left for the session, as the web keeps them in the address.

import 'dart:async';
import 'dart:math' as math;

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/book_groups.req.gql.dart';
import '../../graphql/queries/__generated__/book_shelf.req.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../theme.dart';
import '../../widgets/artwork.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/person_photo.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_grid.dart';
import '../browse/work_browser.dart';
import '../discover/person_screen.dart';
import 'books.dart';
import 'series_screen.dart';

enum ShelfSort { title, author, series, added, released }

enum ShelfView { books, series, authors }

const _sortLabels = {
  ShelfSort.title: 'Title',
  ShelfSort.author: 'Author',
  ShelfSort.series: 'Series',
  ShelfSort.added: 'Recently added',
  ShelfSort.released: 'Release date',
};

const _sortOrders = {
  ShelfSort.title: GSortOrder.TITLE_ASC,
  ShelfSort.author: GSortOrder.AUTHOR_ASC,
  ShelfSort.series: GSortOrder.SERIES_ASC,
  ShelfSort.added: GSortOrder.DATE_ADDED_DESC,
  ShelfSort.released: GSortOrder.DATE_RELEASED_DESC,
};

/// The line under a book's title: its place in its series while the shelf
/// is ordered by series, else who wrote it.
String shelfLine(
  ShelfSort sort, {
  required List<BookPerson> authors,
  ({String name, String? position})? series,
}) => sort == ShelfSort.series && series != null
    ? seriesLine(series.position, series.name)
    : names(authors);

/// The letter an author heads under, from the name as the shelf orders it
/// ("Le Guin, Ursula K." under L).
String initialOf(String sortName) {
  final trimmed = sortName.trim();
  return trimmed.isEmpty ? '#' : trimmed.characters.first.toUpperCase();
}

/// An author or a series on the shelf, with its first covers.
class ShelfGroup {
  const ShelfGroup({
    required this.id,
    required this.name,
    required this.sortName,
    required this.count,
    required this.covers,
    this.authors = const [],
  });

  /// The group's tag: a `person` tag for an author, a `series` tag.
  final String id;
  final String name;
  final String sortName;
  final int count;
  final List<WorkSummary> covers;

  /// Who wrote the books among [covers], once each: a series' authors.
  final List<BookPerson> authors;
}

/// How a shelf was left this session, by library or category (and server),
/// so coming back to it finds the same order and view.
final _shelves = <String, ({ShelfSort sort, ShelfView view})>{};

class BookShelfScreen extends StatefulWidget {
  const BookShelfScreen({
    super.key,
    required this.title,
    this.category,
    this.libraryId,
    this.server,
  });

  final String title;
  final GContentCategory? category;
  final String? libraryId;
  final ServerRef? server;

  @override
  State<BookShelfScreen> createState() => _BookShelfScreenState();
}

class _BookShelfScreenState extends State<BookShelfScreen> {
  late final _left = _shelves[_key];
  late final _sort = signal(_left?.sort ?? ShelfSort.title);
  late final _view = signal(_left?.view ?? ShelfView.books);

  String get _key =>
      '${widget.server?.id ?? ''}/${widget.libraryId ?? widget.category?.name}';

  void _keep() => _shelves[_key] = (sort: _sort.peek(), view: _view.peek());

  /// Each book's line, as its page said it, by work id.
  final _lines = <String, String>{};
  late final _books = Pager<WorkSummary>(_bookPage);
  late final _series = Pager<ShelfGroup>(
    (after) => _groupPage(GBookGrouping.SERIES, after),
  );
  late final _authors = Pager<ShelfGroup>(
    (after) => _groupPage(GBookGrouping.AUTHOR, after),
  );

  @override
  void initState() {
    super.initState();
    unawaited(_books.refresh());
    if (_view.peek() != ShelfView.books) _show(_view.peek());
  }

  Future<(List<WorkSummary>, String?)> _bookPage(String? after) async {
    final sort = _sort.value;
    final data = await getIt<GraphqlService>().run(
      GBookShelfReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.category = widget.category
          ..vars.library = widget.libraryId
          ..vars.sort = _sortOrders[sort]
          ..vars.after = after,
      ),
      server: widget.server,
    );
    final books = <WorkSummary>[];
    for (final node in data.works.nodes) {
      final place = node.bookSeries.firstOrNull;
      _lines[node.id] = shelfLine(
        sort,
        authors: credited([
          for (final credit in node.credits)
            (personId: credit.personId, name: credit.name, role: credit.role),
        ], 'Author'),
        series: place == null
            ? null
            : (name: place.series.display, position: place.position),
      );
      books.add(WorkSummary.fromCard(node, server: widget.server));
    }
    final info = data.works.pageInfo;
    return (books, info.hasNextPage ? info.endCursor : null);
  }

  Future<(List<ShelfGroup>, String?)> _groupPage(
    GBookGrouping by,
    String? after,
  ) async {
    final data = await getIt<GraphqlService>().run(
      GBookGroupsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.by = by
          ..vars.category = widget.category
          ..vars.library = widget.libraryId
          ..vars.after = after,
      ),
      server: widget.server,
    );
    final info = data.bookGroups.pageInfo;
    return (
      [
        for (final group in data.bookGroups.nodes)
          ShelfGroup(
            id: group.id,
            name: group.tag.display,
            sortName: group.sortName,
            count: group.workCount,
            covers: [
              for (final work in group.works)
                WorkSummary.fromCard(work, server: widget.server),
            ],
            authors: credited([
              for (final work in group.works)
                for (final credit in work.credits)
                  (
                    personId: credit.personId,
                    name: credit.name,
                    role: credit.role,
                  ),
            ], 'Author'),
          ),
      ],
      info.hasNextPage ? info.endCursor : null,
    );
  }

  Pager<ShelfGroup>? _groupsOf(ShelfView view) => switch (view) {
    ShelfView.books => null,
    ShelfView.series => _series,
    ShelfView.authors => _authors,
  };

  void _show(ShelfView view) {
    _view.value = view;
    _keep();
    final groups = _groupsOf(view);
    // Read when first shown; after that, as they were left.
    if (groups != null && groups.items.value.isEmpty && groups.hasMore.value) {
      unawaited(groups.refresh());
    }
  }

  Future<void> _refresh() =>
      _groupsOf(_view.value)?.refresh() ?? _books.refresh();

  Future<void> _chooseSort() async {
    final choice = await pickOption(
      title: 'Order by',
      selected: _sort.value,
      options: [
        for (final entry in _sortLabels.entries)
          NfOption(entry.key, entry.value),
      ],
    );
    if (choice == null || choice == _sort.value) return;
    _sort.value = choice;
    _keep();
    unawaited(_books.refresh());
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: NfPageBar(title: widget.title),
    body: SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final view = _view.value;
        return RefreshIndicator(
          onRefresh: _refresh,
          child: CustomScrollView(
            slivers: [
              SliverToBoxAdapter(
                child: SizedBox(
                  height: 52,
                  child: ListView(
                    scrollDirection: Axis.horizontal,
                    padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 8),
                    children: [
                      for (final (choice, label) in const [
                        (ShelfView.books, 'All books'),
                        (ShelfView.series, 'Series'),
                        (ShelfView.authors, 'Authors'),
                      ])
                        Padding(
                          padding: const EdgeInsets.only(right: 8),
                          child: NfChip(
                            label,
                            selected: view == choice,
                            onTap: () => _show(choice),
                            size: NfChipSize.regular,
                          ),
                        ),
                      if (view == ShelfView.books) ...[
                        const SizedBox(width: 8),
                        NfChip(
                          _sortLabels[_sort.value]!,
                          icon: PhosphorIconsRegular.sortAscending,
                          onTap: _chooseSort,
                          size: NfChipSize.regular,
                        ),
                      ],
                    ],
                  ),
                ),
              ),
              switch (view) {
                ShelfView.books => SliverWorkGrid(
                  pager: _books,
                  emptyTitle: 'No books here yet',
                  emptyMessage: 'Books appear here once a scan finds them.',
                  meta: (work) => _lines[work.id],
                ),
                ShelfView.series => _GroupSliver(
                  pager: _series,
                  empty: const NfState(
                    icon: PhosphorIconsRegular.stack,
                    title: 'No series yet',
                    message:
                        'Books join a series once a provider or their files '
                        'say which.',
                  ),
                  builder: _seriesGrid,
                ),
                ShelfView.authors => _GroupSliver(
                  pager: _authors,
                  empty: const NfState(
                    icon: PhosphorIconsRegular.userCircle,
                    title: 'No authors yet',
                    message:
                        'Authors show once a book’s files or a metadata '
                        'provider name them.',
                  ),
                  builder: _authorList,
                ),
              },
            ],
          ),
        );
      },
    ),
  );

  Widget _seriesGrid(List<ShelfGroup> series, void Function(int) near) =>
      Rollout(
        key: ValueKey(_series.refreshes.value),
        length: series.length,
        child: SliverPadding(
          padding: EdgeInsets.fromLTRB(context.gutter, 8, context.gutter, 32),
          sliver: SliverLayoutBuilder(
            builder: (context, constraints) {
              final columns = math.max(
                2,
                posterColumns(constraints.crossAxisExtent) - 1,
              );
              final cell =
                  (constraints.crossAxisExtent - (columns - 1) * 16) / columns;
              return SliverGrid.builder(
                gridDelegate: SliverGridDelegateWithFixedCrossAxisCount(
                  crossAxisCount: columns,
                  crossAxisSpacing: 16,
                  mainAxisSpacing: 20,
                  mainAxisExtent: cell * 0.95 + 52,
                ),
                itemCount: series.length,
                itemBuilder: (context, index) {
                  near(index);
                  final group = series[index];
                  return RolloutItem(
                    index: index,
                    child: _SeriesTile(
                      name: group.name,
                      covers: group.covers.take(3).toList(),
                      count: group.count,
                      authors: group.authors,
                      onTap: widget.server != null
                          ? null
                          : () => openBookSeries(group.id, group.name),
                    ),
                  );
                },
              );
            },
          ),
        ),
      );

  Widget _authorList(List<ShelfGroup> authors, void Function(int) near) {
    const coverWidth = 52.0;
    return SliverPadding(
      padding: EdgeInsets.fromLTRB(context.gutter, 8, context.gutter, 32),
      sliver: SliverList.builder(
        itemCount: authors.length,
        itemBuilder: (context, index) {
          near(index);
          final author = authors[index];
          final letter = initialOf(author.sortName);
          final heads =
              index == 0 || initialOf(authors[index - 1].sortName) != letter;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              if (heads)
                Padding(
                  padding: const EdgeInsets.fromLTRB(4, 18, 4, 6),
                  child: ExcludeSemantics(
                    child: Text(letter, style: NfType.eyebrow),
                  ),
                ),
              InkWell(
                borderRadius: BorderRadius.circular(NfRadii.m),
                onTap: widget.server != null
                    ? null
                    : () => openPerson(tagId: author.id, name: author.name),
                child: Padding(
                  padding: const EdgeInsets.symmetric(
                    vertical: 10,
                    horizontal: 4,
                  ),
                  child: Row(
                    children: [
                      PersonPhoto(name: author.name, url: null, size: 52),
                      const SizedBox(width: 14),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(author.name, style: nfText(15, weight: 650)),
                            Text(
                              '${author.count} '
                              '${author.count == 1 ? 'book' : 'books'}',
                              style: NfType.caption,
                            ),
                          ],
                        ),
                      ),
                      for (final cover in author.covers.take(
                        context.windowClass.isCompact ? 2 : 5,
                      ))
                        Padding(
                          padding: const EdgeInsets.only(left: 8),
                          child: SizedBox(
                            width: coverWidth,
                            height: coverWidth * 3 / 2,
                            child: Artwork(work: cover, radius: NfRadii.s),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ],
          );
        },
      ),
    );
  }
}

/// A paged list of groups as a sliver: placeholders while the first page
/// comes, a failure or [empty] when there's nothing, and the next page asked
/// for as the viewer nears the end of what [builder] lays out.
class _GroupSliver extends StatelessWidget {
  const _GroupSliver({
    required this.pager,
    required this.empty,
    required this.builder,
  });

  final Pager<ShelfGroup> pager;
  final Widget empty;
  final Widget Function(List<ShelfGroup> groups, void Function(int) near)
  builder;

  /// How close to the end, in groups, the next page is asked for.
  static const _ahead = 12;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final groups = pager.items.value;
      final failure = pager.error.value;
      if (groups.isEmpty && failure == null && pager.hasMore.value) {
        return SliverPadding(
          padding: EdgeInsets.fromLTRB(context.gutter, 8, context.gutter, 32),
          sliver: const SliverToBoxAdapter(child: NfSkeletonRows(count: 6)),
        );
      }
      if (groups.isEmpty && failure != null) {
        return SliverFillRemaining(
          hasScrollBody: false,
          child: NfState.error(
            title: 'The shelf didn’t load',
            message: failure.toString(),
            retry: pager.refresh,
          ),
        );
      }
      if (groups.isEmpty) {
        return SliverFillRemaining(hasScrollBody: false, child: empty);
      }
      void near(int index) {
        // Failing rebuilds this, so asking again from here would retry for
        // as long as the failure lasts; the button does instead.
        if (failure == null &&
            pager.hasMore.value &&
            index >= groups.length - _ahead) {
          WidgetsBinding.instance.addPostFrameCallback((_) => pager.loadMore());
        }
      }

      return SliverMainAxisGroup(
        slivers: [
          builder(groups, near),
          if (failure != null)
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.only(bottom: 32),
                child: Center(
                  child: NfButton(
                    label: 'Load more',
                    onPressed: pager.loadMore,
                  ),
                ),
              ),
            ),
        ],
      );
    },
  );
}

/// A series as its first covers fanned out, with its name and size.
class _SeriesTile extends StatelessWidget {
  const _SeriesTile({
    required this.name,
    required this.covers,
    required this.count,
    required this.authors,
    required this.onTap,
  });

  final String name;
  final List<WorkSummary> covers;
  final int count;
  final List<BookPerson> authors;
  final VoidCallback? onTap;

  @override
  Widget build(BuildContext context) => InkWell(
    onTap: onTap,
    borderRadius: BorderRadius.circular(NfRadii.m),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Expanded(
          child: LayoutBuilder(
            builder: (context, constraints) {
              final height = constraints.maxHeight * 0.92;
              final width = height * 2 / 3;
              final spread = math.max(0.0, (constraints.maxWidth - width) / 2);
              // As wide as the cell, so the fan opens about its middle
              // rather than about the first cover's.
              return SizedBox(
                width: constraints.maxWidth,
                height: constraints.maxHeight,
                child: Stack(
                  alignment: Alignment.center,
                  children: [
                    for (var i = covers.length - 1; i >= 0; i--)
                      Transform.translate(
                        offset: Offset(
                          (i - (covers.length - 1) / 2) * spread * 0.8,
                          0,
                        ),
                        child: Transform.rotate(
                          angle: (i - (covers.length - 1) / 2) * 0.06,
                          child: Container(
                            width: width,
                            height: height,
                            decoration: BoxDecoration(
                              borderRadius: BorderRadius.circular(NfRadii.s),
                              boxShadow: const [
                                BoxShadow(
                                  color: Color(0xB3000000),
                                  offset: Offset(0, 8),
                                  blurRadius: 18,
                                  spreadRadius: -6,
                                ),
                              ],
                            ),
                            child: Artwork(work: covers[i], radius: NfRadii.s),
                          ),
                        ),
                      ),
                  ],
                ),
              );
            },
          ),
        ),
        const SizedBox(height: 10),
        Text(
          name,
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: nfText(14, weight: 650),
        ),
        Text(
          [
            '$count ${count == 1 ? 'book' : 'books'}',
            if (authors.isNotEmpty) names(authors, max: 1),
          ].join(' · '),
          maxLines: 1,
          overflow: TextOverflow.ellipsis,
          style: NfType.caption,
        ),
      ],
    ),
  );
}
