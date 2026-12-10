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
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/discover_search.req.gql.dart';
import '../../graphql/queries/__generated__/search.data.gql.dart';
import '../../graphql/queries/__generated__/search.req.gql.dart';
import '../../graphql/queries/__generated__/server_libraries.req.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../utils/merge.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/work_grid.dart';
import '../discover/discover_widgets.dart';
import '../discover/requests.dart';
import '../music/ui/music_playlists.dart';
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
  // Ferry must not join an A → B → A edit to the first A still in flight.
  static int _requestSerial = 0;

  final _controller = TextEditingController();
  final _text = signal('');
  final _mode = signal(GSearchMode.HYBRID);
  Timer? _debounce;
  late final _graphql = getIt<GraphqlService>();
  late final _session = getIt<SessionService>();
  late final _linkedScope = computed(
    () => [
      for (final server in _session.connectedServers.value)
        (server.id, server.origin, server.apiKey),
    ],
  );
  final _filters = signal(_noFilters);
  final _pager = signal<Pager<WorkSummary>?>(null);
  final _meaning = signal<Set<WorkSummary>>(const {});
  final _outside = signal<_Outside?>(null);
  var _outsideTicket = 0;
  final _playlists = signal<List<MusicPlaylist>>(const []);
  var _playlistsTicket = 0;
  final _photos = PhotoSearch();
  final _focus = FocusNode();
  late final void Function() _stopScope;
  late final void Function() _stopAsked;

  /// Whether Search looks through Photos alone.
  late final _inPhotos = computed(
    () =>
        getIt<NavService>().searchPhotos.value &&
        _session.photosAvailable.value,
  );

  @override
  void initState() {
    super.initState();
    bool? wasInPhotos;
    var previousLinks = _linkedScope.value;
    _stopScope = effect(() {
      final inPhotos = _inPhotos.value;
      final links = _linkedScope.value;
      final photosChanged = inPhotos != wasInPhotos;
      final linksChanged = !listEquals(links, previousLinks);
      wasInPhotos = inPhotos;
      previousLinks = links;
      if (photosChanged) {
        untracked(_restart);
      } else if (linksChanged && !inPhotos) {
        untracked(() {
          _clearLibrary();
          final text = _text.value.trim();
          if (_debounce == null && text.length >= 2) _startLibrary(text);
        });
      }
    });
    var asked = getIt<NavService>().searchAsked.value;
    _stopAsked = effect(() {
      final now = getIt<NavService>().searchAsked.value;
      if (now == asked) return;
      asked = now;
      // Once the tab is on show: a hidden one can't take focus.
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted) _focus.requestFocus();
      });
    });
  }

  void _clearLibrary() {
    _playlistsTicket++;
    batch(() {
      _pager.value = null;
      _meaning.value = const {};
      _playlists.value = const [];
    });
  }

  /// Playlists live on the home server, outside any library, so they're
  /// looked for only while no library or year narrows the search.
  Future<void> _findPlaylists(String text, _Filters filters) async {
    final media = filters.media;
    if (filters.library != null ||
        filters.year != null ||
        (media != null && media != _Media.music)) {
      return;
    }
    final ticket = ++_playlistsTicket;
    final found = await searchMusicPlaylists(text);
    if (mounted && ticket == _playlistsTicket) _playlists.value = found;
  }

  void _invalidate() {
    _outsideTicket++;
    batch(() {
      _clearLibrary();
      _outside.value = null;
    });
  }

  void _restart({bool photos = true}) {
    final pending = _debounce != null;
    _debounce?.cancel();
    _debounce = null;
    _invalidate();
    final text = _text.value.trim();
    if (photos || pending) {
      unawaited(
        _photos.run(
          _session.photosAvailable.value && text.length >= 2 ? text : '',
        ),
      );
    }
    if (text.length >= 2 && !_inPhotos.value) _startLibrary(text);
  }

  Future<void> _searchOutside() async {
    final text = _text.value.trim();
    if (text.length < 2 ||
        _inPhotos.value ||
        !getIt<RequestsService>().enabled.value ||
        (_outside.value?.loading ?? false)) {
      return;
    }
    _focus.unfocus();
    final ticket = ++_outsideTicket;
    _outside.value = (items: const [], loading: true, failed: false);
    try {
      final data = await _graphql.run(
        GDiscoverSearchReq(
          (b) => b
            ..requestId = 'search-${_requestSerial++}'
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.query = text,
        ),
      );
      if (!mounted || ticket != _outsideTicket) return;
      // Interleave the two kinds, leaving titles that are already in the
      // library to the search above.
      final lists = [data.movies.items, data.series.items];
      final longest = lists.map((list) => list.length).fold(0, math.max);
      final merged = <Discovered>[
        for (var index = 0; index < longest; index++)
          for (final list in lists)
            if (index < list.length && list[index].work == null)
              Discovered.from(list[index]),
      ];
      _outside.value = (
        items: merged.take(18).toList(),
        loading: false,
        failed: false,
      );
    } on Exception {
      if (mounted && ticket == _outsideTicket) {
        _outside.value = (items: const [], loading: false, failed: true);
      }
    }
  }

  void _startLibrary(String text) {
    final filters = _filters.value;
    final mode = _mode.value;
    final linked = _session.connectedServers.value;
    final links = _linkedScope.value;
    final meaningHits = <WorkSummary>{};
    final wordKeys = <String>{};

    Future<GSearchData> fetch(ServerRef? server, String? after) => _graphql.run(
      GSearchReq((b) {
        b
          ..requestId = 'search-${_requestSerial++}'
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.text = text
          ..vars.mode = mode
          ..vars.after = after;
        if (filters.media != null) {
          b.vars.kinds = ListBuilder(filters.media!.kinds);
        }
        if (filters.library != null || filters.year != null) {
          b.vars.filters
            ..libraryId = filters.library?.id
            ..year = filters.year;
        }
      }),
      server: server,
      // A server gives a search 30 s, for an idle embedding model to load.
      timeout: const Duration(seconds: 35),
    );

    List<_Hit> hits(GSearchData data, ServerRef? server) => [
      for (final hit in data.search.nodes)
        if (hit.work case final work?)
          (
            work: WorkSummary.fromCard(
              work,
              overview: work.overview,
              seriesTitle: work.seriesTitle,
              seriesExternalIds: externalIdsOf(work.seriesExternalIds),
              server: server,
            ),
            meaning: hit.matchedFields.contains('meaning'),
            words: hit.matchedFields.any((field) => field != 'meaning'),
          ),
    ];

    Future<List<_Hit>> linkedPage(ServerRef server) async {
      try {
        return hits(await fetch(server, null), server);
      } on Exception {
        return const [];
      }
    }

    late final Pager<WorkSummary> pager;
    bool isCurrent() =>
        mounted &&
        identical(_pager.value, pager) &&
        listEquals(links, _linkedScope.value);

    pager = Pager((after) async {
      // A grid may already have queued a load-more callback when the query changes.
      if (!isCurrent()) {
        return (const <WorkSummary>[], null);
      }
      if (after == null) {
        meaningHits.clear();
        wordKeys.clear();
      }
      final serverId = filters.library?.serverId;
      final server = serverId == null
          ? null
          : linked.where((server) => server.id == serverId).firstOrNull;
      if (serverId != null && server == null) {
        throw const ApiError('This library’s server is no longer connected.');
      }
      // Unscoped search pages at home and folds in only the linked servers’
      // first pages. A selected library instead pages only on its own server.
      final others = after == null && filters.library == null
          ? Future.wait(linked.map(linkedPage))
          : Future.value(const <List<_Hit>>[]);
      final data = await fetch(server, after);
      final pages = [hits(data, server), ...await others];
      if (!isCurrent()) {
        return (const <WorkSummary>[], null);
      }
      for (final hit in pages.expand((page) => page)) {
        if (hit.words) wordKeys.addAll(providerKeys(hit.work));
        if (hit.meaning && !hit.words) meaningHits.add(hit.work);
      }
      // A title that also matched words on another server isn't meaning-only,
      // even when rank fusion keeps the server that found it by meaning.
      _meaning.value = {
        for (final work in meaningHits)
          if (!providerKeys(work).any(wordKeys.contains)) work,
      };
      final info = data.search.pageInfo;
      return (
        mergeRanked([
          for (final page in pages) [for (final hit in page) hit.work],
        ]),
        info.hasNextPage ? info.endCursor : null,
      );
    });
    _pager.value = pager;
    unawaited(pager.refresh());
    unawaited(_findPlaylists(text, filters));
  }

  Future<void> _pickFilters() async {
    _focus.unfocus();
    final filters = await getIt<NavService>().openSheet<_Filters>(
      (_) => _SearchFilterSheet(initial: _filters.value),
    );
    if (mounted && filters != null) _setFilters(filters);
  }

  void _setFilters(_Filters filters) {
    if (filters == _filters.value) return;
    _filters.value = filters;
    _restart(photos: false);
  }

  void _onChanged(String value) {
    _debounce?.cancel();
    _debounce = null;
    _text.value = value;
    _invalidate();
    if (value.trim().length < 2) {
      _restart();
    } else {
      _debounce = Timer(const Duration(milliseconds: 320), _restart);
    }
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

  List<Widget> _outsideSlivers(double gutter, RequestsService requests) {
    final outside = _outside.value;
    return [
      SliverToBoxAdapter(
        child: Padding(
          padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 18),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const Divider(height: 1),
              const SizedBox(height: 18),
              if (outside == null)
                NfButton(
                  label: 'Search outside your library',
                  icon: const Icon(PhosphorIconsRegular.compass),
                  onPressed: _searchOutside,
                )
              else ...[
                const NfSectionHead('Not in your library'),
                if (outside.loading)
                  Semantics(
                    liveRegion: true,
                    child: Text(
                      'Searching films and series…',
                      style: NfType.small,
                    ),
                  )
                else if (outside.items.isNotEmpty)
                  Text(
                    requests.canRequestAny
                        ? 'Request a title or keep it on your watchlist.'
                        : 'Keep a title on your watchlist.',
                    style: NfType.small,
                  ),
              ],
            ],
          ),
        ),
      ),
      if (outside != null)
        SliverPadding(
          padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 32),
          sliver: outside.loading
              ? const SliverPosterSkeletons(rows: 1)
              : outside.items.isNotEmpty
              ? SliverDiscoverGrid(items: outside.items)
              : SliverToBoxAdapter(
                  child: Semantics(
                    liveRegion: true,
                    child: Wrap(
                      crossAxisAlignment: WrapCrossAlignment.center,
                      spacing: 12,
                      runSpacing: 8,
                      children: [
                        Text(
                          outside.failed
                              ? 'Outside search didn’t load.'
                              : 'No titles found outside your library.',
                          style: NfType.bodyMuted,
                        ),
                        if (outside.failed)
                          NfButton(
                            label: 'Retry outside search',
                            onPressed: _searchOutside,
                          ),
                      ],
                    ),
                  ),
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
                voice: true,
                hint: _inPhotos.value
                    ? 'Search your photos'
                    : 'Titles, people, or what it’s about',
                textInputAction: TextInputAction.search,
                onChanged: _onChanged,
                onSubmitted: (_) {
                  if (_debounce != null) _restart();
                },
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
                            _onChanged('');
                          },
                        ),
                ),
              ),
            ),
          ),
          SignalBuilder(
            builder: (_) {
              final filters = _filters.value;
              return SingleChildScrollView(
                scrollDirection: Axis.horizontal,
                padding: EdgeInsets.fromLTRB(gutter, 3, gutter, 7),
                child: Row(
                  spacing: 8,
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
                      NfChip(
                        'Filters',
                        size: NfChipSize.regular,
                        icon: PhosphorIconsRegular.slidersHorizontal,
                        selected: filters != _noFilters,
                        onTap: _pickFilters,
                      ),
                      if (_session.photosAvailable.value)
                        NfChip(
                          'Photos',
                          icon: PhosphorIconsRegular.images,
                          onTap: () =>
                              getIt<NavService>().searchPhotos.value = true,
                          size: NfChipSize.regular,
                        ),
                      for (final (mode, label) in _modes)
                        NfChip(
                          label,
                          selected: _mode.value == mode,
                          onTap: () {
                            if (_mode.value == mode) return;
                            _mode.value = mode;
                            _restart(photos: false);
                          },
                          size: NfChipSize.regular,
                        ),
                    ],
                  ],
                ),
              );
            },
          ),
          SignalBuilder(
            builder: (_) {
              final filters = _filters.value;
              if (_inPhotos.value || filters == _noFilters) {
                return const SizedBox.shrink();
              }
              return Padding(
                padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 10),
                child: Wrap(
                  spacing: 8,
                  runSpacing: 6,
                  children: [
                    if (filters.media case final media?)
                      NfChip(
                        media.label,
                        selected: true,
                        onRemove: () => _setFilters((
                          media: null,
                          library: filters.library,
                          year: filters.year,
                        )),
                      ),
                    if (filters.library case final library?)
                      NfChip(
                        library.label,
                        selected: true,
                        onRemove: () => _setFilters((
                          media: filters.media,
                          library: null,
                          year: filters.year,
                        )),
                      ),
                    if (filters.year case final year?)
                      NfChip(
                        '$year',
                        fullLabel: 'Year $year',
                        selected: true,
                        onRemove: () => _setFilters((
                          media: filters.media,
                          library: filters.library,
                          year: null,
                        )),
                      ),
                  ],
                ),
              );
            },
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
                    icon: PhosphorIconsRegular.magnifyingGlass,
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
                final pager = _pager.value;
                final meaning = _meaning.value;
                final filtered = _filters.value != _noFilters;
                final requests = getIt<RequestsService>();
                final showOutside = requests.enabled.value && pager != null;
                final showPhotos =
                    !filtered &&
                    _session.photosAvailable.value &&
                    pager != null &&
                    _photos.query.value == _text.value.trim();
                final emptyTitle =
                    (showPhotos && (_photos.hits.value?.isNotEmpty ?? false)) ||
                        _playlists.value.isNotEmpty
                    ? 'No titles match'
                    : 'No matches in your library';
                final emptyMessage = filtered
                    ? 'Try different words or clear a filter.'
                    : 'Try different words or switch how search matches.';
                final localSettledEmpty =
                    pager != null &&
                    pager.items.value.isEmpty &&
                    !pager.loading.value &&
                    !pager.hasMore.value;
                return CustomScrollView(
                  key: ObjectKey(pager),
                  keyboardDismissBehavior:
                      ScrollViewKeyboardDismissBehavior.onDrag,
                  slivers: [
                    if (showPhotos)
                      SliverToBoxAdapter(
                        child: PhotoSearchStrip(
                          search: _photos,
                          onAll: () =>
                              getIt<NavService>().searchPhotos.value = true,
                        ),
                      ),
                    if (_playlists.value case final lists when lists.isNotEmpty)
                      SliverToBoxAdapter(
                        child: PlaylistSearchStrip(lists: lists),
                      ),
                    if (pager == null)
                      SliverPadding(
                        padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 32),
                        sliver: const SliverPosterSkeletons(),
                      )
                    else if (showOutside && localSettledEmpty)
                      SliverToBoxAdapter(
                        child: Padding(
                          padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 24),
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(emptyTitle, style: NfType.sectionTitle),
                              const SizedBox(height: 4),
                              Text(emptyMessage, style: NfType.bodyMuted),
                            ],
                          ),
                        ),
                      )
                    else
                      SliverWorkGrid(
                        pager: pager,
                        emptyTitle: emptyTitle,
                        emptyMessage: emptyMessage,
                        match: (work) =>
                            meaning.contains(work) ? 'Meaning match' : null,
                      ),
                    if (showOutside) ..._outsideSlivers(gutter, requests),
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

typedef _Outside = ({List<Discovered> items, bool loading, bool failed});
typedef _Hit = ({WorkSummary work, bool meaning, bool words});

enum _Media {
  films('Films', [GWorkKind.MOVIE]),
  series('Series', [GWorkKind.SERIES, GWorkKind.SEASON]),
  episodes('Episodes', [GWorkKind.EPISODE]),
  music('Music', [GWorkKind.ARTIST, GWorkKind.ALBUM, GWorkKind.TRACK]),
  audiobooks('Audiobooks', [GWorkKind.AUDIO_BOOK]),
  books('Books', [GWorkKind.BOOK]);

  const _Media(this.label, this.kinds);
  final String label;
  final List<GWorkKind> kinds;
}

typedef _Library = ({
  String id,
  String name,
  String? serverId,
  String? serverName,
});

extension on _Library {
  String get label => serverId == null ? name : '$name · $serverName';
}

typedef _Filters = ({_Media? media, _Library? library, int? year});
const _Filters _noFilters = (media: null, library: null, year: null);

class _SearchFilterSheet extends StatefulWidget {
  const _SearchFilterSheet({required this.initial});
  final _Filters initial;

  @override
  State<_SearchFilterSheet> createState() => _SearchFilterSheetState();
}

class _SearchFilterSheetState extends State<_SearchFilterSheet> {
  late final _media = signal(widget.initial.media);
  late final _library = signal(widget.initial.library);
  late final _year = TextEditingController(
    text: widget.initial.year?.toString(),
  );
  final _invalidYear = signal(false);
  final _linked = signal<List<_Library>>(const []);
  final _loading = signal(false);
  final _failed = signal(false);
  late final _session = getIt<SessionService>();

  @override
  void initState() {
    super.initState();
    unawaited(_loadLinked());
  }

  @override
  void dispose() {
    _year.dispose();
    super.dispose();
  }

  Future<void> _loadLinked() async {
    final servers = _session.connectedServers.value;
    if (servers.isEmpty) return;
    _loading.value = true;
    final fetched = await Future.wait(
      servers.map((server) async {
        try {
          final data = await getIt<GraphqlService>().run(
            GServerLibrariesReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
            server: server,
            timeout: const Duration(seconds: 8),
          );
          return <_Library>[
            for (final library in data.libraries)
              if (library.kind != GLibraryKind.PHOTOS)
                (
                  id: library.id,
                  name: library.name,
                  serverId: server.id,
                  serverName: server.name,
                ),
          ];
        } on Exception {
          return null;
        }
      }),
    );
    if (!mounted) return;
    batch(() {
      _linked.value = [for (final list in fetched) ...?list];
      _failed.value = fetched.contains(null);
      _loading.value = false;
    });
  }

  Future<void> _pickLibrary() async {
    const _Library any = (id: '', name: '', serverId: null, serverName: null);
    final selected = await pickOption<_Library>(
      title: 'Library',
      selected: _library.value ?? any,
      options: [
        const NfOption(any, 'Any library'),
        for (final library in _session.libraries.value)
          if (library.kind != GLibraryKind.PHOTOS)
            NfOption(
              (
                id: library.id,
                name: library.name,
                serverId: null,
                serverName: null,
              ),
              library.name,
              detail: 'This server',
            ),
        for (final library in _linked.value)
          NfOption(library, library.name, detail: library.serverName),
      ],
    );
    if (mounted && selected != null) {
      _library.value = selected == any ? null : selected;
    }
  }

  void _apply() {
    final text = _year.text.trim();
    final year = int.tryParse(text);
    if (text.isNotEmpty && (text.length != 4 || year == null || year == 0)) {
      _invalidYear.value = true;
      return;
    }
    Navigator.of(context)
        .pop((media: _media.value, library: _library.value, year: year));
  }

  @override
  Widget build(BuildContext context) => SafeArea(
    top: false,
    minimum: EdgeInsets.only(
      bottom: context.windowClass.isCompact
          ? MediaQuery.viewInsetsOf(context).bottom
          : 0,
    ),
    child: SingleChildScrollView(
      padding: const EdgeInsets.fromLTRB(22, 20, 22, 20),
      child: SignalBuilder(
        builder: (_) => Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text('Search filters', style: NfType.sectionTitle),
            const SizedBox(height: 4),
            Text('Narrow matches in your library.', style: NfType.small),
            const SizedBox(height: 20),
            Text('Media type', style: NfType.label),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                NfChip(
                  'Any type',
                  size: NfChipSize.regular,
                  selected: _media.value == null,
                  onTap: () => _media.value = null,
                ),
                for (final media in _Media.values)
                  NfChip(
                    media.label,
                    size: NfChipSize.regular,
                    selected: _media.value == media,
                    onTap: () => _media.value = media,
                  ),
              ],
            ),
            const SizedBox(height: 18),
            Text('Library', style: NfType.label),
            const SizedBox(height: 8),
            NfButton(
              label: _library.value?.label ?? 'Any library',
              icon: const Icon(PhosphorIconsRegular.books),
              onPressed: _pickLibrary,
            ),
            if (_loading.value)
              Padding(
                padding: const EdgeInsets.only(top: 6),
                child: Text('Loading linked libraries…', style: NfType.caption),
              )
            else if (_failed.value)
              TextButton(
                onPressed: _loadLinked,
                child: const Text('Retry linked libraries'),
              ),
            const SizedBox(height: 18),
            NfField(
              label: 'Release or publication year',
              controller: _year,
              hint: 'Any year',
              keyboardType: TextInputType.number,
              inputFormatters: [
                FilteringTextInputFormatter.digitsOnly,
                LengthLimitingTextInputFormatter(4),
              ],
              textInputAction: TextInputAction.done,
              onSubmitted: (_) => _apply(),
              onChanged: (_) => _invalidYear.value = false,
            ),
            if (_invalidYear.value)
              Semantics(
                liveRegion: true,
                child: Padding(
                  padding: const EdgeInsets.only(top: 6),
                  child: Text(
                    'Enter a four-digit year or leave it blank.',
                    style: NfType.small.copyWith(color: NfColors.danger),
                  ),
                ),
              ),
            const SizedBox(height: 22),
            Align(
              alignment: AlignmentDirectional.centerEnd,
              child: Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  NfButton(
                    label: 'Clear filters',
                    style: NfButtonStyle.ghost,
                    onPressed: () => Navigator.of(context).pop(_noFilters),
                  ),
                  NfButton(
                    label: 'Apply filters',
                    style: NfButtonStyle.primary,
                    onPressed: _apply,
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    ),
  );
}
