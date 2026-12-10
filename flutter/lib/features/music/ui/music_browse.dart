// SPDX-License-Identifier: AGPL-3.0-only
//
// Browse: the genres, moods, styles, decades and labels the library's albums carry,
// each with how many albums, and a value's albums with its radio. A port of
// the web's browse pages and `lib/ts/music/browse.ts`; the albums come from
// the same `works` rules the server filters by, so every value listed has
// albums to show.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/music_albums.req.gql.dart';
import '../../../graphql/queries/__generated__/music_browse_choices.data.gql.dart';
import '../../../graphql/queries/__generated__/music_browse_choices.req.gql.dart';
import '../../../graphql/queries/__generated__/music_browse_choices.var.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_motion.dart';
import 'music_widgets.dart';

/// What Music can be browsed by, each with the radio that plays it.
enum BrowseKey {
  genre('Genres', 'Genre', GWorkFacet.GENRE, GRadioKind.GENRE),
  mood('Moods', 'Mood', GWorkFacet.MOOD, GRadioKind.MOOD),
  style('Styles', 'Style', GWorkFacet.STYLE, GRadioKind.STYLE),
  decade('Decades', 'Decade', GWorkFacet.YEARS, GRadioKind.DECADE),
  label('Labels', 'Label', GWorkFacet.LABEL, GRadioKind.LABEL);

  const BrowseKey(this.title, this.one, this.facet, this.radio);
  final String title;
  final String one;
  final GWorkFacet facet;
  final GRadioKind radio;
}

/// One value to browse: its slug (a decade as `1990-1999`), its name and
/// how many albums carry it.
typedef BrowseChoice = ({String value, String label, int count});

/// One facet's values as a browse list, most common first; a decade reads
/// "1990s", newest first.
List<BrowseChoice> browseValues(
  Iterable<({GWorkFacet facet, Iterable<BrowseChoice> values})> facets,
  BrowseKey key,
) {
  final values = [
    ...?facets.where((each) => each.facet == key.facet).firstOrNull?.values,
  ];
  if (key != BrowseKey.decade) {
    return values..sort(
      (a, b) => b.count != a.count
          ? b.count.compareTo(a.count)
          : a.label.compareTo(b.label),
    );
  }
  return [
    for (final value in values)
      if (_decadeOf(value.value) case final decade?)
        (value: value.value, label: '${decade}s', count: value.count),
  ]..sort((a, b) => _decadeOf(b.value)!.compareTo(_decadeOf(a.value)!));
}

int? _decadeOf(String value) =>
    int.tryParse(RegExp(r'^\d+').firstMatch(value)?.group(0) ?? '');

/// The `works` rules for one browse value's albums.
GWorkRuleGroupInput browseRules(BrowseKey key, String value) =>
    GWorkRuleGroupInput(
      (b) => b.rules.add(
        GWorkRuleInput(
          (r) => r
            ..facet = key.facet
            ..Gvalues = ListBuilder([value]),
        ),
      ),
    );

/// The station for one browse value: a decade's radio takes its first year.
GPlayQueueSourceInput browseRadio(BrowseKey key, String value) => radioSource(
  key.radio,
  value: key == BrowseKey.decade ? '${_decadeOf(value) ?? value}' : value,
);

List<({GWorkFacet facet, Iterable<BrowseChoice> values})> _facetsOf(
  GMusicBrowseChoicesData? data,
) => [
  for (final facet in [...?data?.workFacets])
    (
      facet: facet.facet,
      values: [
        for (final value in facet.Gvalues)
          (value: value.value, label: value.label, count: value.workCount),
      ],
    ),
];

/// Read once and kept for the session: it walks every album.
Query<GMusicBrowseChoicesData, GMusicBrowseChoicesVars> _choicesQuery() =>
    Query(
      getIt<GraphqlService>().client,
      GMusicBrowseChoicesReq((b) => b..fetchPolicy = FetchPolicy.CacheFirst),
    );

/// The Browse tab: a section of chips for each facet with anything in it.
class MusicBrowseView extends StatefulWidget {
  const MusicBrowseView({super.key});

  @override
  State<MusicBrowseView> createState() => _MusicBrowseViewState();
}

class _MusicBrowseViewState extends State<MusicBrowseView> {
  late final _query = _choicesQuery();

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final gutter = context.gutter;
      final data = _query.data.value;
      if (data == null) {
        if (!_query.waiting.value) {
          return NfState.error(
            title: 'Browse didn’t load',
            message: _query.error.value?.toString(),
            retry: _query.refetch,
          );
        }
        return Padding(
          padding: EdgeInsets.fromLTRB(gutter, 14, gutter, 0),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (var i = 0; i < 3; i++) ...const [
                NfSkeleton(width: 140, height: 18, radius: NfRadii.xs),
                SizedBox(height: 12),
                NfSkeleton(height: 36, radius: NfRadii.pill),
                SizedBox(height: 28),
              ],
            ],
          ),
        );
      }
      final facets = _facetsOf(data);
      final sections = [
        for (final key in BrowseKey.values)
          if (browseValues(facets, key) case final values
              when values.isNotEmpty)
            (key: key, values: values),
      ];
      if (sections.isEmpty) {
        return const MusicEmpty(
          'Nothing to browse yet. Genres, moods, decades and labels show here '
          'once albums carry them.',
        );
      }
      return Padding(
        padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 0),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            for (final section in sections) ...[
              Padding(
                padding: const EdgeInsets.only(top: 14, bottom: 12),
                child: Text(section.key.title, style: nfText(18, weight: 650)),
              ),
              Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final value in section.values)
                    Semantics(
                      label:
                          '${value.label}, ${value.count} '
                          '${value.count == 1 ? 'album' : 'albums'}',
                      excludeSemantics: true,
                      button: true,
                      child: NfChip(
                        value.label,
                        detail: '${value.count}',
                        size: NfChipSize.regular,
                        look: NfChipLook.outline,
                        onTap: () => openBrowseValue(
                          section.key,
                          value.value,
                          seed: value,
                        ),
                      ),
                    ),
                ],
              ),
              const SizedBox(height: 14),
            ],
          ],
        ),
      );
    },
  );
}

void openBrowseValue(BrowseKey key, String value, {BrowseChoice? seed}) =>
    unawaited(
      getIt<NavService>().push<void>(
        MusicBrowsePage(browseKey: key, value: value, seed: seed),
      ),
    );

const _sorts = {
  GSortOrder.TITLE_ASC: 'Title',
  GSortOrder.YEAR_DESC: 'Newest release',
  GSortOrder.YEAR_ASC: 'Oldest release',
  GSortOrder.DATE_ADDED_DESC: 'Recently added',
  GSortOrder.RANDOM: 'Shuffle',
};

/// One genre's, mood's, style's, decade's or label's albums, with its radio as the
/// primary action.
class MusicBrowsePage extends StatefulWidget {
  const MusicBrowsePage({
    super.key,
    required this.browseKey,
    required this.value,
    this.seed,
  });

  final BrowseKey browseKey;
  final String value;
  final BrowseChoice? seed;

  @override
  State<MusicBrowsePage> createState() => _MusicBrowsePageState();
}

class _MusicBrowsePageState extends State<MusicBrowsePage> {
  late final _choices = _choicesQuery();
  final _sort = signal(GSortOrder.TITLE_ASC);
  late final _albums = Pager<MusicAlbum>((after) async {
    final data = await getIt<GraphqlService>().run(
      GMusicAlbumsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.after = after
          ..vars.sort = _sort.peek()
          ..vars.rules = browseRules(
            widget.browseKey,
            widget.value,
          ).toBuilder(),
      ),
    );
    final info = data.works.pageInfo;
    return (
      [for (final node in data.works.nodes) MusicAlbum.of(node)],
      info.hasNextPage ? info.endCursor : null,
    );
  });

  String get _busyKey => 'browse:${widget.browseKey.name}:${widget.value}';

  @override
  void initState() {
    super.initState();
    unawaited(_albums.refresh());
  }

  @override
  void dispose() {
    _choices.dispose();
    super.dispose();
  }

  Future<void> _chooseSort() async {
    final choice = await pickOption(
      title: 'Order by',
      selected: _sort.value,
      options: [
        for (final entry in _sorts.entries) NfOption(entry.key, entry.value),
      ],
    );
    if (choice == null || choice == _sort.value) return;
    _sort.value = choice;
    await _albums.refresh();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: NfPageBar(title: widget.browseKey.one),
    body: SignalBuilder(
      builder: (context) {
        final key = widget.browseKey;
        // The name as the library writes it, from the list Browse shows.
        final found =
            browseValues(
              _facetsOf(_choices.data.value),
              key,
            ).where((each) => each.value == widget.value).firstOrNull ??
            widget.seed;
        final name =
            found?.label ??
            (key == BrowseKey.decade
                ? '${_decadeOf(widget.value) ?? widget.value}s'
                : widget.value);
        final gutter = context.gutter;
        final music = getIt<MusicService>();
        final items = _albums.items.value;
        return NotificationListener<ScrollNotification>(
          onNotification: (note) {
            if (note.metrics.extentAfter < 600 &&
                _albums.hasMore.peek() &&
                !_albums.loading.peek()) {
              unawaited(_albums.loadMore());
            }
            return false;
          },
          child: CustomScrollView(
            slivers: [
              SliverPadding(
                padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 8),
                sliver: SliverToBoxAdapter(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(name, style: NfType.pageTitle),
                      if (found != null) ...[
                        const SizedBox(height: 4),
                        Text(
                          '${found.count} '
                          '${found.count == 1 ? 'album' : 'albums'}',
                          style: NfType.small,
                        ),
                      ],
                      const SizedBox(height: 16),
                      Wrap(
                        spacing: 10,
                        runSpacing: 10,
                        crossAxisAlignment: WrapCrossAlignment.center,
                        children: [
                          NfButton(
                            label: '$name radio',
                            style: NfButtonStyle.primary,
                            busy: music.preparing.value == _busyKey,
                            icon: const Icon(
                              PhosphorIconsRegular.radio,
                              size: 16,
                            ),
                            onPressed: () => unawaited(
                              music.playSource(
                                browseRadio(key, widget.value),
                                label: _busyKey,
                              ),
                            ),
                          ),
                          NfChip(
                            _sorts[_sort.value]!,
                            icon: PhosphorIconsRegular.sortAscending,
                            onTap: _chooseSort,
                            size: NfChipSize.regular,
                          ),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
              if (items.isEmpty)
                SliverToBoxAdapter(
                  child: Padding(
                    padding: EdgeInsets.symmetric(horizontal: gutter),
                    child: _albums.loading.value
                        ? const MusicGridSkeleton()
                        : _albums.error.value != null
                        ? NfState.error(
                            title: 'Couldn’t load these albums',
                            message: _albums.error.value.toString(),
                            retry: () => unawaited(_albums.refresh()),
                          )
                        : const MusicEmpty(
                            'No albums here. Nothing in the library carries '
                            'this any more.',
                          ),
                  ),
                )
              else
                SliverPadding(
                  padding: EdgeInsets.symmetric(
                    horizontal: gutter,
                    vertical: 8,
                  ),
                  sliver: SliverGrid.builder(
                    gridDelegate: musicGrid(MediaQuery.sizeOf(context).width),
                    itemCount: items.length,
                    itemBuilder: (context, index) =>
                        AlbumCard(album: items[index]),
                  ),
                ),
              const SliverToBoxAdapter(child: SizedBox(height: 120)),
            ],
          ),
        );
      },
    ),
  );
}
