// SPDX-License-Identifier: AGPL-3.0-only
//
// Discover: what's new and popular from the discovery providers, in the
// library or not, a whole list of one kind, and the viewer's watchlist.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/discover_home.data.gql.dart';
import '../../graphql/queries/__generated__/discover_browse_by.data.gql.dart';
import '../../graphql/queries/__generated__/discover_browse_by.req.gql.dart';
import '../../graphql/queries/__generated__/discover_home.req.gql.dart';
import '../../graphql/queries/__generated__/discover_list.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/discover_item_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rail.dart';
import '../../widgets/rollout.dart';
import '../admin/admin_controller.dart';
import '../admin/admin_screen.dart';
import '../admin/admin_widgets.dart';
import '../browse/work_browser.dart';
import 'browse_by.dart';
import 'discover_filter.dart';
import 'discover_widgets.dart';
import 'filter_sheet.dart';
import 'my_requests.dart';
import 'requests.dart';

typedef _Rail = ({
  String title,
  String? eyebrow,
  GWorkKind kind,
  GDiscoverList list,
  Iterable<GDiscoverItemFields> Function(GDiscoverHomeData data) items,
});

/// A rail of ways in: genres, services, studios or networks, after the
/// title rail at [after] in [_rails], as the web orders them.
typedef _Way = ({
  int after,
  String title,
  GWorkKind kind,
  FilterList list,
  ChoiceLook look,
  List<Choice> Function(GDiscoverBrowseByData data) items,
});

/// Each rail's selection is its own generated class. Only logos' images
/// ([toned]) select a tone.
List<Choice> _choices(Iterable<dynamic> list, {bool toned = false}) => [
  for (final choice in list)
    Choice(
      choice.value as String,
      choice.name as String,
      choice.image?.url as String?,
      toned ? choice.image?.tone as GImageTone? : null,
    ),
];

final List<_Way> _ways = [
  (
    after: 1,
    title: 'Film genres',
    kind: GWorkKind.MOVIE,
    list: FilterList.genres,
    look: ChoiceLook.genre,
    items: (data) => _choices(data.movieGenres),
  ),
  (
    after: 3,
    title: 'Streaming services',
    kind: GWorkKind.MOVIE,
    list: FilterList.services,
    look: ChoiceLook.icon,
    items: (data) => _choices(data.services),
  ),
  (
    after: 3,
    title: 'Series genres',
    kind: GWorkKind.SERIES,
    list: FilterList.genres,
    look: ChoiceLook.genre,
    items: (data) => _choices(data.seriesGenres),
  ),
  (
    after: 4,
    title: 'Studios',
    kind: GWorkKind.MOVIE,
    list: FilterList.studios,
    look: ChoiceLook.logo,
    items: (data) => _choices(data.studios, toned: true),
  ),
  (
    after: 5,
    title: 'Networks',
    kind: GWorkKind.SERIES,
    list: FilterList.networks,
    look: ChoiceLook.logo,
    items: (data) => _choices(data.networks, toned: true),
  ),
];

final List<_Rail> _rails = [
  (
    title: 'Trending films',
    eyebrow: 'This week',
    kind: GWorkKind.MOVIE,
    list: GDiscoverList.TRENDING_THIS_WEEK,
    items: (data) => data.movies.items,
  ),
  (
    title: 'Trending series',
    eyebrow: 'This week',
    kind: GWorkKind.SERIES,
    list: GDiscoverList.TRENDING_THIS_WEEK,
    items: (data) => data.series.items,
  ),
  (
    title: 'Coming soon',
    eyebrow: null,
    kind: GWorkKind.MOVIE,
    list: GDiscoverList.UPCOMING,
    items: (data) => data.upcoming.items,
  ),
  (
    title: 'On the air',
    eyebrow: null,
    kind: GWorkKind.SERIES,
    list: GDiscoverList.NOW_SHOWING,
    items: (data) => data.airing.items,
  ),
  (
    title: 'Popular films',
    eyebrow: null,
    kind: GWorkKind.MOVIE,
    list: GDiscoverList.POPULAR,
    items: (data) => data.popularMovies.items,
  ),
  (
    title: 'Popular series',
    eyebrow: null,
    kind: GWorkKind.SERIES,
    list: GDiscoverList.POPULAR,
    items: (data) => data.popularSeries.items,
  ),
];

String _listTitle(GDiscoverList list, GWorkKind kind) => switch (list) {
  GDiscoverList.TRENDING_TODAY => 'Trending today',
  GDiscoverList.TRENDING_THIS_WEEK => 'Trending this week',
  GDiscoverList.POPULAR => 'Popular',
  GDiscoverList.UPCOMING => 'Coming soon',
  GDiscoverList.NOW_SHOWING =>
    kind == GWorkKind.SERIES ? 'On the air' : 'In cinemas',
  GDiscoverList.TOP_RATED => 'Top rated',
  _ => 'Discover',
};

class DiscoverScreen extends StatefulWidget {
  const DiscoverScreen({super.key});

  @override
  State<DiscoverScreen> createState() => _DiscoverScreenState();
}

class _DiscoverScreenState extends State<DiscoverScreen> {
  Query<GDiscoverHomeData, dynamic>? _home;
  Query<GDiscoverBrowseByData, dynamic>? _browseBy;

  @override
  void initState() {
    super.initState();
    getIt<RequestsService>().ensureWatchlist();
  }

  @override
  void dispose() {
    _home?.dispose();
    _browseBy?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    body: SafeArea(
      bottom: false,
      child: SignalBuilder(
        builder: (context) {
          final requests = getIt<RequestsService>();
          final gutter = context.gutter;
          final status = requests.status.value;
          final slivers = <Widget>[
            SliverPadding(
              padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 4),
              sliver: SliverToBoxAdapter(child: _Header(requests: requests)),
            ),
          ];
          if (status != null && !status.enabled) {
            final admin =
                getIt<SessionService>().viewer.value?.isAdmin ?? false;
            slivers.add(
              SliverFillRemaining(
                hasScrollBody: false,
                child: NfState(
                  icon: PhosphorIconsRegular.compass,
                  title: 'Discover is off',
                  message: admin
                      ? 'Turn it on in Administration → Requests. While it’s on, what viewers browse here is sent to the discovery provider.'
                      : 'An administrator hasn’t turned it on for you.',
                  actionLabel: admin ? 'Open request settings' : null,
                  onAction: admin
                      ? () => getIt<NavService>().open(
                          NavPlace.administration,
                          const AdminScreen(initial: AdminSection.requests),
                          fresh: true,
                        )
                      : null,
                ),
              ),
            );
          } else if (status != null) {
            final home = _home ??= Query(
              getIt<GraphqlService>().client,
              GDiscoverHomeReq(),
            );
            // The ways in are their own read, so a slow genre list never
            // holds up the titles.
            final browseBy = _browseBy ??= Query(
              getIt<GraphqlService>().client,
              GDiscoverBrowseByReq(),
            );
            final ways = browseBy.data.value;
            final waysFailed =
                ways == null &&
                browseBy.error.value != null &&
                !browseBy.loading.value;
            final region = status.region;
            final data = home.data.value;
            if (data == null &&
                home.error.value != null &&
                !home.loading.value) {
              slivers.add(
                SliverFillRemaining(
                  hasScrollBody: false,
                  child: NfState.error(
                    title: 'Discover couldn’t load',
                    message: home.error.value.toString(),
                    retry: home.refetch,
                  ),
                ),
              );
            } else if (data == null) {
              slivers.add(
                const SliverToBoxAdapter(
                  child: Column(
                    children: [RailSkeleton(), RailSkeleton(), RailSkeleton()],
                  ),
                ),
              );
            } else {
              slivers.add(
                SliverToBoxAdapter(
                  child: Rollout(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        const WatchlistRail(),
                        for (final (index, rail) in _rails.indexed) ...[
                          if (rail.items(data).isNotEmpty)
                            DiscoverRail(
                              title: rail.title,
                              eyebrow: rail.eyebrow,
                              items: rail
                                  .items(data)
                                  .map(Discovered.from)
                                  .toList(),
                              onHeader: () => unawaited(
                                getIt<NavService>().push(
                                  DiscoverListScreen(
                                    kind: rail.kind,
                                    list: rail.list,
                                  ),
                                ),
                              ),
                            ),
                          for (final way in _ways)
                            if (way.after == index &&
                                !waysFailed &&
                                (ways == null || way.items(ways).isNotEmpty))
                              ChoiceRail(
                                title: way.title,
                                eyebrow: way.list == FilterList.services
                                    ? regionName(region)
                                    : null,
                                look: way.look,
                                items: ways == null
                                    ? null
                                    : way.items(ways).take(40).toList(),
                                onOpen: (choice) {
                                  // The grid's heading names it at once.
                                  getIt<DiscoverChoices>().learn(
                                    way.kind,
                                    way.list.facet,
                                    [choice],
                                  );
                                  unawaited(
                                    getIt<NavService>().push(
                                      DiscoverListScreen(
                                        kind: way.kind,
                                        filter: DiscoverFilter.only(
                                          way.kind,
                                          way.list,
                                          choice.id,
                                        ),
                                      ),
                                    ),
                                  );
                                },
                              ),
                        ],
                      ],
                    ),
                  ),
                ),
              );
            }
          } else {
            slivers.add(
              const SliverToBoxAdapter(
                child: Column(children: [RailSkeleton(), RailSkeleton()]),
              ),
            );
          }
          slivers.add(const SliverToBoxAdapter(child: SizedBox(height: 40)));
          return RefreshIndicator(
            onRefresh: () async {
              await requests.loadDiscovery();
              _home?.refetch();
              _browseBy?.refetch();
            },
            child: CustomScrollView(slivers: slivers),
          );
        },
      ),
    ),
  );
}

class _Header extends StatelessWidget {
  const _Header({required this.requests});
  final RequestsService requests;

  @override
  Widget build(BuildContext context) {
    final asks = requests.canRequestAny;
    final words = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text('BEYOND YOUR LIBRARY', style: NfType.eyebrow),
        const SizedBox(height: 4),
        Text('Discover', style: NfType.pageTitle),
        const SizedBox(height: 6),
        Text(
          'What’s new and popular, whether or not it’s here yet.'
          '${asks ? ' Ask for what you’d like to watch.' : ''}',
          style: NfType.bodyMuted,
        ),
      ],
    );
    final actions = Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        if (asks)
          NfButton(
            label: 'My requests',
            icon: const Icon(PhosphorIconsRegular.tray),
            onPressed: () =>
                unawaited(getIt<NavService>().push(const MyRequestsScreen())),
          ),
        NfButton(
          label: 'Watchlist',
          style: NfButtonStyle.ghost,
          icon: const Icon(PhosphorIconsRegular.bookmarkSimple),
          onPressed: () =>
              unawaited(getIt<NavService>().push(const WatchlistScreen())),
        ),
      ],
    );
    return LayoutBuilder(
      builder: (context, constraints) => constraints.maxWidth < 640
          ? Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [words, const SizedBox(height: 14), actions],
            )
          : Row(
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                Expanded(child: words),
                const SizedBox(width: 16),
                actions,
              ],
            ),
    );
  }
}

/// The viewer's watchlist as a rail, newest first; nothing while it's empty.
class WatchlistRail extends SignalWidget {
  const WatchlistRail({super.key, this.title = 'Your watchlist'});
  final String title;

  @override
  Widget build(BuildContext context) {
    final requests = getIt<RequestsService>()..ensureWatchlist();
    final entries = requests.watchlist.value;
    if (entries.isEmpty) return const SizedBox.shrink();
    return DiscoverRail(
      title: title,
      items: entries.take(24).map(Discovered.fromWatchlist).toList(),
      onHeader: () =>
          unawaited(getIt<NavService>().push(const WatchlistScreen())),
    );
  }
}

/// One whole list of one kind, a page at a time as it's scrolled: a fixed
/// list, or the titles a [filter] lets through. Changing a fixed list's
/// filters turns it into a filtered one.
class DiscoverListScreen extends StatefulWidget {
  const DiscoverListScreen({
    super.key,
    required this.kind,
    this.list = GDiscoverList.FILTERED,
    this.filter,
  });

  final GWorkKind kind;
  final GDiscoverList list;
  final DiscoverFilter? filter;

  @override
  State<DiscoverListScreen> createState() => _DiscoverListScreenState();
}

class _DiscoverListScreenState extends State<DiscoverListScreen> {
  final _items = signal<List<Discovered>>(const []);
  final _loading = signal(false);
  final _error = signal<String?>(null);
  final _total = signal<int?>(null);
  late final _filtered = signal(
    widget.filter != null || widget.list == GDiscoverList.FILTERED,
  );
  late final _filter = signal(
    widget.filter ?? DiscoverFilter.ofList(widget.list, widget.kind),
  );
  late String _asked = _filter.value.signature;
  void Function()? _stop;
  var _next = 1;
  var _pages = 1;
  var _generation = 0;

  @override
  void initState() {
    super.initState();
    unawaited(_more());
    // A change from the sheet or a chip starts the grid again.
    _stop = effect(() {
      final signature = _filter.value.signature;
      if (signature == _asked) return;
      _asked = signature;
      untracked(_restart);
    });
  }

  @override
  void dispose() {
    _stop?.call();
    super.dispose();
  }

  void _restart() {
    _generation++;
    _next = 1;
    _pages = 1;
    batch(() {
      _filtered.value = true;
      _items.value = const [];
      _total.value = null;
      _error.value = null;
      _loading.value = false;
    });
    unawaited(_more());
  }

  GWorkKind get _kind => _filtered.value ? _filter.value.kind : widget.kind;

  // Pages are numbered, not cursors, and every page is a fresh ask of the
  // provider.
  Future<void> _more() async {
    if (_loading.value || _next > _pages) return;
    final generation = _generation;
    batch(() {
      _loading.value = true;
      _error.value = null;
    });
    final filtered = _filtered.value;
    final filter = _filter.value;
    try {
      final data = await getIt<GraphqlService>().run(
        GDiscoverListReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.kind = _kind
            ..vars.list = filtered ? GDiscoverList.FILTERED : widget.list
            ..vars.input.update((input) {
              if (filtered) filter.build(input.filter);
            })
            ..vars.page = _next,
        ),
      );
      if (!mounted || generation != _generation) return;
      final seen = {for (final item in _items.value) item.key};
      batch(() {
        _items.value = [
          ..._items.value,
          for (final item in data.discover.items.map(Discovered.from))
            if (seen.add(item.key)) item,
        ];
        _total.value = data.discover.totalResults;
      });
      _pages = data.discover.totalPages;
      _next = data.discover.page + 1;
    } on Exception catch (cause) {
      if (mounted && generation == _generation) _error.value = cause.toString();
    } finally {
      if (mounted && generation == _generation) _loading.value = false;
    }
  }

  String _heading() {
    if (!_filtered.value) return _listTitle(widget.list, widget.kind);
    final filter = _filter.value;
    return filter.heading(
      (list, id) =>
          getIt<DiscoverChoices>().of(filter.kind, list.facet, id)?.name,
    );
  }

  void _openSheet() => unawaited(
    openFilterSheet(filter: _filter, total: _total, loading: _loading),
  );

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final gutter = context.gutter;
      final items = _items.value;
      final error = _error.value;
      final filtered = _filtered.value;
      final filter = _filter.value;
      final count = filter.activeCount;
      final total = _total.value;
      final plural = _kind == GWorkKind.SERIES ? 'series' : 'films';
      final slivers = <Widget>[
        SliverPadding(
          padding: EdgeInsets.fromLTRB(gutter, 4, gutter, 14),
          sliver: SliverToBoxAdapter(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(switch (total) {
                  null =>
                    '${_kind == GWorkKind.SERIES ? 'Series' : 'Films'}, in and out of your library.',
                  0 => 'No $plural match.',
                  1 =>
                    '1 ${_kind == GWorkKind.SERIES ? 'series' : 'film'}, in and out of your library.',
                  final n =>
                    '${thousands(n)} $plural, in and out of your library.',
                }, style: NfType.bodyMuted),
                if (filtered && count > 0) ...[
                  const SizedBox(height: 12),
                  FilterChips(filter: _filter),
                ],
              ],
            ),
          ),
        ),
      ];
      if (items.isEmpty && error != null) {
        slivers.add(
          SliverFillRemaining(
            hasScrollBody: false,
            child: NfState.error(
              title: 'This list couldn’t load',
              message: error,
              retry: () => unawaited(_more()),
            ),
          ),
        );
      } else if (items.isEmpty && (_loading.value || _next == 1)) {
        slivers.add(
          SliverPadding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            sliver: const SliverPosterSkeletons(),
          ),
        );
      } else if (items.isEmpty && filtered) {
        slivers.add(
          SliverFillRemaining(
            hasScrollBody: false,
            child: NfState(
              icon: PhosphorIconsRegular.funnelSimple,
              title: 'Nothing matches these filters',
              message: 'Loosen one, or start again from everything.',
              actionLabel: count > 0 ? 'Clear filters' : 'Change filters',
              onAction: count > 0
                  ? () => _filter.value = filter.cleared
                  : _openSheet,
            ),
          ),
        );
      } else if (items.isEmpty) {
        slivers.add(
          const SliverFillRemaining(
            hasScrollBody: false,
            child: NfState(
              icon: PhosphorIconsRegular.compass,
              title: 'Nothing here right now',
              message: 'The provider has nothing on this list. Try another from Discover.',
            ),
          ),
        );
      } else {
        slivers
          ..add(
            Rollout(
              key: ValueKey(_generation),
              child: SliverPadding(
                padding: EdgeInsets.symmetric(horizontal: gutter),
                sliver: SliverDiscoverGrid(
                  items: items,
                  onEnd: error == null ? () => unawaited(_more()) : null,
                ),
              ),
            ),
          )
          ..add(
            SliverToBoxAdapter(
              child: Padding(
                padding: const EdgeInsets.symmetric(vertical: 24),
                child: Center(
                  child: _loading.value
                      ? const SizedBox.square(
                          dimension: 22,
                          child: CircularProgressIndicator(strokeWidth: 2),
                        )
                      : error != null
                      ? NfButton(
                          label: 'Try again',
                          size: NfButtonSize.small,
                          onPressed: () => unawaited(_more()),
                        )
                      : const SizedBox.shrink(),
                ),
              ),
            ),
          );
      }
      return Scaffold(
        appBar: NfPageBar(
          title: _heading(),
          actions: [
            Padding(
              padding: EdgeInsets.only(right: gutter - 4),
              child: Stack(
                clipBehavior: Clip.none,
                children: [
                  NfButton(
                    label: 'Filters',
                    size: NfButtonSize.small,
                    icon: const Icon(PhosphorIconsRegular.funnelSimple),
                    onPressed: _openSheet,
                  ),
                  if (filtered && count > 0)
                    Positioned(
                      top: -6,
                      right: -6,
                      child: NfBadge(count, label: '$count filters on'),
                    ),
                ],
              ),
            ),
          ],
        ),
        body: CustomScrollView(slivers: slivers),
      );
    },
  );
}

/// What narrows a filtered grid, each a chip that removes itself, then
/// Clear all.
class FilterChips extends StatelessWidget {
  const FilterChips({super.key, required this.filter});

  final Signal<DiscoverFilter> filter;

  String _day(BuildContext context, String iso) =>
      switch (DateTime.tryParse(iso)) {
        final day? => MaterialLocalizations.of(context).formatMediumDate(day),
        null => iso,
      };

  @override
  Widget build(BuildContext context) {
    final current = filter.value;
    final choices = getIt<DiscoverChoices>();
    final chips = <(String, DiscoverFilter)>[
      for (final list in FilterList.values)
        for (final id in current.ids(list))
          (
            switch (choices.of(current.kind, list.facet, id)?.name) {
              final name? when list == FilterList.keywords => '“$name”',
              final name? => name,
              null => '…',
            },
            current.withIds(list, [
              for (final other in current.ids(list))
                if (other != id) other,
            ]),
          ),
      if (current.from != null || current.to != null)
        (
          current.from != null && current.to != null
              ? '${_day(context, current.from!)} – ${_day(context, current.to!)}'
              : current.from != null
              ? 'From ${_day(context, current.from!)}'
              : 'Until ${_day(context, current.to!)}',
          current.copyWith(clearDates: true),
        ),
      if (current.minRating case final rating?)
        (
          'Rated ${rating == rating.roundToDouble() ? rating.round() : rating}+',
          current.copyWith(clearRating: true),
        ),
      if (current.minVotes case final votes?)
        ('${thousands(votes)}+ votes', current.copyWith(clearVotes: true)),
      if (current.minRuntime != null || current.maxRuntime != null)
        (
          current.minRuntime != null && current.maxRuntime != null
              ? '${current.minRuntime}–${current.maxRuntime} min'
              : current.minRuntime != null
              ? '${current.minRuntime} min or longer'
              : 'Up to ${current.maxRuntime} min',
          current.copyWith(clearRuntime: true),
        ),
      if (current.language case final language?)
        (
          choices.of(current.kind, GDiscoverFacet.LANGUAGE, language)?.name ??
              language,
          current.copyWith(clearLanguage: true),
        ),
    ];
    return Wrap(
      spacing: 6,
      runSpacing: 6,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        for (final (label, without) in chips)
          NfChip(
            label,
            selected: true,
            onRemove: () => filter.value = without,
            size: NfChipSize.regular,
          ),
        if (chips.length > 1)
          NfButton(
            label: 'Clear all',
            size: NfButtonSize.small,
            style: NfButtonStyle.ghost,
            onPressed: () => filter.value = current.cleared,
          ),
      ],
    );
  }
}

enum _Show { all, here, away }

/// Films and series the viewer means to watch, here yet or not.
class WatchlistScreen extends StatefulWidget {
  const WatchlistScreen({super.key});

  @override
  State<WatchlistScreen> createState() => _WatchlistScreenState();
}

class _WatchlistScreenState extends State<WatchlistScreen> {
  final _show = signal(_Show.all);

  @override
  void initState() {
    super.initState();
    getIt<RequestsService>().ensureWatchlist();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: const NfPageBar(title: 'Watchlist'),
    body: SignalBuilder(
      builder: (context) {
        final requests = getIt<RequestsService>();
        final gutter = context.gutter;
        final entries = requests.watchlist.value;
        final here = entries.where((entry) => entry.work != null).length;
        final show = _show.value;
        final shown = [
          for (final entry in entries)
            if (show == _Show.all ||
                (show == _Show.here) == (entry.work != null))
              Discovered.fromWatchlist(entry),
        ];
        final slivers = <Widget>[
          SliverPadding(
            padding: EdgeInsets.fromLTRB(gutter, 4, gutter, 14),
            sliver: SliverToBoxAdapter(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    'Films and series you mean to watch'
                    '${requests.enabled.value ? ', whether they’re here yet or not' : ''}.',
                    style: NfType.bodyMuted,
                  ),
                  if (here > 0 && here < entries.length) ...[
                    const SizedBox(height: 14),
                    AdminSegments<_Show>(
                      items: [
                        (_Show.all, 'All'),
                        (_Show.here, 'Ready to watch · $here'),
                        (_Show.away, 'Not here yet'),
                      ],
                      value: show,
                      onChanged: (value) => _show.value = value,
                    ),
                  ],
                ],
              ),
            ),
          ),
        ];
        if (!requests.watchlistLoaded.value) {
          slivers.add(
            requests.watchlistError.value != null
                ? SliverFillRemaining(
                    hasScrollBody: false,
                    child: NfState.error(
                      title: 'Your watchlist didn’t load',
                      message: requests.watchlistError.value.toString(),
                      retry: () => unawaited(requests.loadWatchlist()),
                    ),
                  )
                : SliverPadding(
                    padding: EdgeInsets.symmetric(horizontal: gutter),
                    sliver: const SliverPosterSkeletons(rows: 2),
                  ),
          );
        } else if (entries.isEmpty) {
          slivers.add(
            SliverFillRemaining(
              hasScrollBody: false,
              child: NfState(
                icon: PhosphorIconsRegular.bookmarkSimple,
                title: 'Nothing on your watchlist',
                message: 'Add a film or series from its page or its card’s menu, and it waits for you here.',
                actionLabel: requests.enabled.value
                    ? 'Find something in Discover'
                    : null,
                onAction: requests.enabled.value ? openDiscover : null,
              ),
            ),
          );
        } else {
          slivers.add(
            Rollout(
              key: ValueKey(show),
              child: SliverPadding(
                padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 40),
                sliver: SliverDiscoverGrid(items: shown),
              ),
            ),
          );
        }
        return RefreshIndicator(
          onRefresh: requests.loadWatchlist,
          child: CustomScrollView(slivers: slivers),
        );
      },
    ),
  );
}

/// Discover, as the navigation opens it.
void openDiscover() =>
    getIt<NavService>().open(NavPlace.discover, const DiscoverScreen());
