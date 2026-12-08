// SPDX-License-Identifier: AGPL-3.0-only
//
// The app's one search. Entered from Photos it looks through the viewer's
// photos, until the Photos chip is cleared; otherwise it searches the
// server's titles, with the photos that match above them for whoever has
// Photos.

import 'dart:async';
import 'dart:math' as math;

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/search.req.gql.dart';
import '../../graphql/query.dart';
import '../../graphql/queries/__generated__/discover_search.req.gql.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../theme.dart';
import '../../utils/merge.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/work_grid.dart';
import '../discover/discover_widgets.dart';
import '../discover/requests.dart';
import '../photos/intelligence/search_page.dart';

const _modes = [
  (GSearchMode.HYBRID, 'Balanced'),
  (GSearchMode.LEXICAL, 'Exact words'),
  (GSearchMode.VECTOR, 'Meaning'),
];

const _examples = [
  'a rainy detective story',
  'heist gone wrong',
  'feel-good 90s comedy',
  'space survival',
  'jazz for a late night',
];

class SearchScreen extends StatefulWidget {
  const SearchScreen({super.key});

  @override
  State<SearchScreen> createState() => _SearchScreenState();
}

class _SearchScreenState extends State<SearchScreen>
    with AutomaticKeepAliveClientMixin {
  final _controller = TextEditingController();
  final _text = signal('');
  final _mode = signal(GSearchMode.HYBRID);
  Timer? _debounce;
  late final _graphql = getIt<GraphqlService>();
  final _photos = PhotoSearch();
  final _focus = FocusNode();
  late final void Function() _stopScope;
  late final void Function() _stopAsked;

  /// Whether Search looks through Photos alone.
  late final _inPhotos = computed(
    () =>
        getIt<NavService>().searchPhotos.value &&
        getIt<SessionService>().photosAvailable.value,
  );

  @override
  void initState() {
    super.initState();
    // A new scope searches what's typed again, in it.
    _stopScope = effect(() {
      _inPhotos.value;
      untracked(() => _search(_text.value));
    });
    var asked = getIt<NavService>().searchAsked.value;
    _stopAsked = effect(() {
      final now = getIt<NavService>().searchAsked.value;
      if (now == asked) return;
      asked = now;
      // Once the tab is on show: a hidden one can't take focus.
      WidgetsBinding.instance.addPostFrameCallback(
        (_) => _focus.requestFocus(),
      );
    });
  }

  void _search(String value) {
    final text = value.trim();
    if (text.length < 2) {
      unawaited(_photos.run(''));
      _outside.value = (query: '', items: const [], loading: false);
      return;
    }
    if (getIt<SessionService>().photosAvailable.value) {
      unawaited(_photos.run(text));
    }
    if (!_inPhotos.value) {
      unawaited(_pager.refresh());
      unawaited(_searchOutside(text));
    }
  }

  /// Titles the providers know that the library doesn't, after the
  /// library's own.
  final _outside = signal<_Outside>((
    query: '',
    items: const [],
    loading: false,
  ));

  Future<void> _searchOutside(String text) async {
    if (!getIt<RequestsService>().enabled.value) return;
    _outside.value = (
      query: _outside.value.query,
      items: _outside.value.items,
      loading: true,
    );
    try {
      final data = await _graphql.run(
        GDiscoverSearchReq((b) => b.vars.query = text),
      );
      if (_text.value.trim() != text) return;
      // Interleaved, so neither kind buries the other; what the library has
      // is above already.
      final lists = [data.movies.items.toList(), data.series.items.toList()];
      final longest = lists.map((list) => list.length).fold(0, math.max);
      final merged = <Discovered>[
        for (var index = 0; index < longest; index++)
          for (final list in lists)
            if (index < list.length && list[index].work == null)
              Discovered.from(list[index]),
      ];
      _outside.value = (
        query: text,
        items: merged.take(18).toList(),
        loading: false,
      );
    } on Exception {
      if (_text.value.trim() == text) {
        _outside.value = (query: text, items: const [], loading: false);
      }
    }
  }

  late final Pager<WorkSummary> _pager = Pager(_page);

  /// This server pages by cursor; a linked server's first page joins the first
  /// page here, merged by rank, since its deadline must not hold up scrolling.
  Future<(List<WorkSummary>, String?)> _page(String? after) async {
    final text = _text.value.trim();
    Future<List<WorkSummary>> elsewhere(ServerRef server) async {
      try {
        final data = await _graphql.run(
          GSearchReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.text = text
              ..vars.mode = _mode.value,
          ),
          server: server,
          timeout: const Duration(seconds: 20),
        );
        return [
          for (final hit in data.search.nodes)
            if (hit.work case final work?)
              WorkSummary.fromCard(
                work,
                overview: work.overview,
                seriesTitle: work.seriesTitle,
                server: server,
              ),
        ];
      } on Exception {
        return const [];
      }
    }

    final others = after == null
        ? Future.wait(
            getIt<SessionService>().connectedServers.value.map(elsewhere),
          )
        : Future.value(const <List<WorkSummary>>[]);
    final data = await _graphql.run(
      GSearchReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.text = text
          ..vars.mode = _mode.value
          ..vars.after = after
          ..vars.kinds = ListBuilder<GWorkKind>(),
      ).rebuild((b) => b.vars.kinds = null),
    );
    final own = [
      for (final hit in data.search.nodes)
        if (hit.work case final work?)
          WorkSummary.fromCard(
            work,
            overview: work.overview,
            seriesTitle: work.seriesTitle,
            seriesExternalIds: externalIdsOf(work.seriesExternalIds),
          ),
    ];
    final info = data.search.pageInfo;
    final merged = mergeRanked([own, ...await others]);
    return (merged, info.hasNextPage ? info.endCursor : null);
  }

  void _onChanged(String value) {
    _text.value = value;
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 320), () => _search(value));
  }

  void _useExample(String example) {
    _controller.text = example;
    _onChanged(example);
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _stopScope();
    _stopAsked();
    _focus.dispose();
    _controller.dispose();
    super.dispose();
  }

  List<Widget> _outsideSlivers(double gutter) {
    final requests = getIt<RequestsService>();
    final outside = _outside.value;
    if (!requests.enabled.value ||
        (outside.items.isEmpty && !outside.loading)) {
      return const [];
    }
    return [
      SliverPadding(
        padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 14),
        sliver: SliverToBoxAdapter(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              const Divider(height: 1),
              const SizedBox(height: 22),
              NfSectionHead(
                'Not in your library',
                trailing: outside.items.isEmpty
                    ? null
                    : Text(
                        requests.canRequestAny
                            ? 'Request one, or keep it on your watchlist'
                            : 'Keep one on your watchlist',
                        style: NfType.caption,
                      ),
              ),
            ],
          ),
        ),
      ),
      SliverPadding(
        padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 32),
        sliver: outside.items.isEmpty
            ? const SliverPosterSkeletons(rows: 1)
            : SliverOpacity(
                // Still the last search's, while the new one is asked.
                opacity: outside.query == _text.value.trim() ? 1 : 0.5,
                sliver: SliverDiscoverGrid(items: outside.items),
              ),
      ),
    ];
  }

  @override
  bool get wantKeepAlive => true;

  @override
  Widget build(BuildContext context) {
    super.build(context);
    final gutter = context.gutter;
    return SafeArea(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: EdgeInsets.fromLTRB(gutter, 14, gutter, 10),
            child: SignalBuilder(
              builder: (_) => NfField(
                controller: _controller,
                focusNode: _focus,
                hint: _inPhotos.value
                    ? 'Search your photos'
                    : 'Titles, people, or what it’s about',
                textInputAction: TextInputAction.search,
                onChanged: _onChanged,
                prefixIcon: const Icon(
                  PhosphorIconsRegular.magnifyingGlass,
                  size: 18,
                  color: NfColors.text3,
                ),
                suffix: SignalBuilder(
                  builder: (_) => _text.value.isEmpty
                      ? const SizedBox.shrink()
                      : IconButton(
                          tooltip: 'Clear',
                          icon: const Icon(
                            PhosphorIconsRegular.x,
                            size: 16,
                            color: NfColors.text2,
                          ),
                          onPressed: () {
                            _controller.clear();
                            _text.value = '';
                            _search('');
                          },
                        ),
                ),
              ),
            ),
          ),
          SizedBox(
            height: 38,
            child: SignalBuilder(
              builder: (_) => ListView(
                scrollDirection: Axis.horizontal,
                padding: EdgeInsets.symmetric(horizontal: gutter),
                children: [
                  if (_inPhotos.value)
                    NfChip(
                      'Photos',
                      size: NfChipSize.regular,
                      icon: PhosphorIconsRegular.images,
                      selected: true,
                      onRemove: () =>
                          getIt<NavService>().searchPhotos.value = false,
                    )
                  else ...[
                    if (getIt<SessionService>().photosAvailable.value)
                      Padding(
                        padding: const EdgeInsets.only(right: 8),
                        child: NfChip(
                          'Photos',
                          icon: PhosphorIconsRegular.images,
                          onTap: () =>
                              getIt<NavService>().searchPhotos.value = true,
                          size: NfChipSize.regular,
                        ),
                      ),
                    for (final (mode, label) in _modes)
                      Padding(
                        padding: const EdgeInsets.only(right: 8),
                        child: NfChip(
                          label,
                          selected: _mode.value == mode,
                          onTap: () {
                            _mode.value = mode;
                            if (_text.value.trim().length >= 2) {
                              unawaited(_pager.refresh());
                            }
                          },
                          size: NfChipSize.regular,
                        ),
                      ),
                  ],
                ],
              ),
            ),
          ),
          Expanded(
            child: SignalBuilder(
              builder: (_) {
                if (_inPhotos.value) {
                  return Padding(
                    padding: const EdgeInsets.only(top: 12),
                    child: PhotoSearchResults(search: _photos),
                  );
                }
                if (_text.value.trim().length < 2) {
                  return NfState(
                    icon: PhosphorIconsRegular.sparkle,
                    title: 'Search by meaning, not just words',
                    message: 'Describe what you’re in the mood for.',
                    child: Padding(
                      padding: const EdgeInsets.only(top: 16),
                      child: Wrap(
                        alignment: WrapAlignment.center,
                        spacing: 8,
                        runSpacing: 8,
                        children: [
                          for (final example in _examples)
                            NfChip(
                              example,
                              onTap: () => _useExample(example),
                              size: NfChipSize.regular,
                            ),
                        ],
                      ),
                    ),
                  );
                }
                return CustomScrollView(
                  slivers: [
                    if (getIt<SessionService>().photosAvailable.value)
                      SliverToBoxAdapter(
                        child: PhotoSearchStrip(
                          search: _photos,
                          onAll: () =>
                              getIt<NavService>().searchPhotos.value = true,
                        ),
                      ),
                    SliverWorkGrid(
                      pager: _pager,
                      emptyTitle: (_photos.hits.value?.isNotEmpty ?? false)
                          ? 'No titles match'
                          : 'No matches',
                      emptyMessage:
                          'Try different words, or switch how search matches.',
                    ),
                    ..._outsideSlivers(gutter),
                  ],
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

typedef _Outside = ({String query, List<Discovered> items, bool loading});
