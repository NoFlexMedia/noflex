// SPDX-License-Identifier: AGPL-3.0-only
//
// Discover's filtered browsing, as the web's `$lib/discoverFilter.svelte.ts`
// has it: what a filter holds, what a fixed list means as one, and the
// names of the provider's ids, read through `discoverChoices` as they're
// shown.

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:flutter/painting.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/discover_choices.req.gql.dart';
import '../../services/graphql.dart';
import '../../theme.dart';

/// Something a filter can name: a genre, a studio, a streaming service, ...
class Choice {
  const Choice(this.id, this.name, this.imageUrl, [this.tone]);
  final String id;
  final String name;
  final String? imageUrl;

  /// How light a logo's marks are; null when not asked or unmeasured.
  final GImageTone? tone;
}

/// The tile a logo of [tone] reads on: light marks on [NfColors.surface],
/// dark and colourful ones on soft white, the rest on mid grey.
({Color fill, Color ink, bool outlined}) logoTile(GImageTone? tone) =>
    switch (tone) {
      GImageTone.LIGHT => (
        fill: NfColors.surface,
        ink: NfColors.text2,
        outlined: true,
      ),
      GImageTone.DARK => (
        fill: NfColors.logoLight,
        ink: NfColors.logoInk,
        outlined: false,
      ),
      _ => (fill: NfColors.logoMid, ink: NfColors.logoInk, outlined: false),
    };

enum DiscoverSort {
  popularity('Popularity', GDiscoverSort.POPULARITY),
  rating('Rating', GDiscoverSort.RATING),
  releaseDate('Release date', GDiscoverSort.RELEASE_DATE),
  title('Title', GDiscoverSort.TITLE);

  const DiscoverSort(this.label, this.api);
  final String label;
  final GDiscoverSort api;

  /// What the direction toggle reads for this sort.
  String direction({required bool ascending}) => switch (this) {
    DiscoverSort.title => ascending ? 'A to Z' : 'Z to A',
    DiscoverSort.releaseDate => ascending ? 'Oldest first' : 'Newest first',
    _ => ascending ? 'Lowest first' : 'Highest first',
  };
}

/// The lists a filter keeps, each with the facet that names its ids.
enum FilterList {
  genres(GDiscoverFacet.GENRE),
  studios(GDiscoverFacet.STUDIO),
  networks(GDiscoverFacet.NETWORK),
  keywords(GDiscoverFacet.KEYWORD),
  services(GDiscoverFacet.STREAMING_SERVICE);

  const FilterList(this.facet);
  final GDiscoverFacet facet;
}

/// A slice of the catalogue; see `DiscoverFilterInput`.
class DiscoverFilter {
  const DiscoverFilter({
    this.kind = GWorkKind.MOVIE,
    this.lists = const {},
    this.allGenres = false,
    this.from,
    this.to,
    this.minRating,
    this.minVotes,
    this.minRuntime,
    this.maxRuntime,
    this.language,
    this.sort = DiscoverSort.popularity,
    this.ascending = false,
  });

  /// One facet value's grid: a genre's, a studio's, a network's, a service's.
  factory DiscoverFilter.only(GWorkKind kind, FilterList list, String id) =>
      DiscoverFilter(
        kind: kind,
        lists: {
          list: [id],
        },
      );

  /// A fixed list as the filter that shows the same titles: where the sheet
  /// starts from one.
  factory DiscoverFilter.ofList(GDiscoverList list, GWorkKind kind) {
    final today = DateTime.now().toIso8601String().substring(0, 10);
    return switch (list) {
      GDiscoverList.TOP_RATED => DiscoverFilter(
        kind: kind,
        sort: DiscoverSort.rating,
      ),
      GDiscoverList.UPCOMING => DiscoverFilter(
        kind: kind,
        sort: DiscoverSort.releaseDate,
        ascending: true,
        from: today,
      ),
      GDiscoverList.NOW_SHOWING => DiscoverFilter(
        kind: kind,
        sort: DiscoverSort.releaseDate,
        to: today,
      ),
      _ => DiscoverFilter(kind: kind),
    };
  }

  final GWorkKind kind;
  final Map<FilterList, List<String>> lists;
  final bool allGenres;

  /// `YYYY-MM-DD`, inclusive.
  final String? from;
  final String? to;
  final double? minRating;
  final int? minVotes;

  /// Minutes, inclusive.
  final int? minRuntime;
  final int? maxRuntime;

  /// ISO 639-1.
  final String? language;
  final DiscoverSort sort;
  final bool ascending;

  bool get isSeries => kind == GWorkKind.SERIES;

  /// The ids `list` holds; networks only for series.
  List<String> ids(FilterList list) =>
      list == FilterList.networks && !isSeries ? const [] : lists[list] ?? [];

  DiscoverFilter withIds(FilterList list, List<String> ids) =>
      copyWith(lists: {...lists, list: ids});

  DiscoverFilter toggle(FilterList list, String id) {
    final current = ids(list);
    return withIds(
      list,
      current.contains(id)
          ? [
              for (final other in current)
                if (other != id) other,
            ]
          : [...current, id],
    );
  }

  /// Everything cleared but the kind and the order.
  DiscoverFilter get cleared =>
      DiscoverFilter(kind: kind, sort: sort, ascending: ascending);

  /// How many conditions narrow it: what the Filters button counts.
  int get activeCount =>
      FilterList.values.fold(0, (sum, list) => sum + ids(list).length) +
      (from != null || to != null ? 1 : 0) +
      (minRating != null ? 1 : 0) +
      (minVotes != null ? 1 : 0) +
      (minRuntime != null || maxRuntime != null ? 1 : 0) +
      (language != null ? 1 : 0);

  /// The one condition, when there's only one id-list entry and nothing
  /// else: a genre's, studio's, network's or service's own grid.
  (FilterList, String)? get only {
    if (activeCount != 1) return null;
    for (final list in FilterList.values) {
      if (ids(list).length == 1) return (list, ids(list).first);
    }
    return null;
  }

  /// A filtered grid's heading, as every client names one. [nameOf] says
  /// what an id is called once known; "…" stands in until it is.
  ///
  /// One condition alone is its own grid ("Drama series", "On Netflix",
  /// "HBO"). Otherwise a single source leads ("Netflix · Drama series",
  /// "Netflix · Series"), and a single genre names the rest.
  String heading(String? Function(FilterList list, String id) nameOf) {
    final plural = isSeries ? 'series' : 'films';
    if (only case (final list, final id)) {
      final name = nameOf(list, id);
      if (name == null) return '…';
      return switch (list) {
        FilterList.genres => '$name $plural',
        FilterList.services => 'On $name',
        FilterList.keywords => '“$name”',
        _ => name,
      };
    }
    var rest = isSeries ? 'Series' : 'Films';
    final genres = ids(FilterList.genres);
    if (genres.length == 1) {
      final genre = nameOf(FilterList.genres, genres.single);
      if (genre == null) return '…';
      rest = '$genre $plural';
    }
    final sources = [
      for (final list in const [
        FilterList.services,
        FilterList.networks,
        FilterList.studios,
      ])
        for (final id in ids(list)) (list, id),
    ];
    if (sources.length != 1) return rest;
    final (list, id) = sources.single;
    final source = nameOf(list, id);
    return source == null ? '…' : '$source · $rest';
  }

  // `copyWith` can't clear a field with null, so clearing ones take a flag.
  DiscoverFilter copyWith({
    GWorkKind? kind,
    Map<FilterList, List<String>>? lists,
    bool? allGenres,
    String? from,
    String? to,
    double? minRating,
    int? minVotes,
    int? minRuntime,
    int? maxRuntime,
    String? language,
    DiscoverSort? sort,
    bool? ascending,
    bool clearDates = false,
    bool clearRating = false,
    bool clearVotes = false,
    bool clearRuntime = false,
    bool clearLanguage = false,
    bool clearFrom = false,
    bool clearTo = false,
    bool clearMinRuntime = false,
    bool clearMaxRuntime = false,
  }) => DiscoverFilter(
    kind: kind ?? this.kind,
    lists: lists ?? this.lists,
    allGenres: allGenres ?? this.allGenres,
    from: clearDates || clearFrom ? null : from ?? this.from,
    to: clearDates || clearTo ? null : to ?? this.to,
    minRating: clearRating ? null : minRating ?? this.minRating,
    minVotes: clearVotes ? null : minVotes ?? this.minVotes,
    minRuntime: clearRuntime || clearMinRuntime
        ? null
        : minRuntime ?? this.minRuntime,
    maxRuntime: clearRuntime || clearMaxRuntime
        ? null
        : maxRuntime ?? this.maxRuntime,
    language: clearLanguage ? null : language ?? this.language,
    sort: sort ?? this.sort,
    ascending: ascending ?? this.ascending,
  );

  /// A key that changes whenever the titles it lets through could.
  String get signature => [
    kind.name,
    for (final list in FilterList.values) ids(list).join(','),
    allGenres,
    from,
    to,
    minRating,
    minVotes,
    minRuntime,
    maxRuntime,
    language,
    sort.name,
    ascending,
  ].join('|');

  /// Writes it into a `DiscoverFilterInput` builder.
  void build(GDiscoverFilterInputBuilder b) {
    b
      ..genres.replace(ids(FilterList.genres))
      ..genreMatch = allGenres ? GDiscoverMatch.ALL : GDiscoverMatch.ANY
      ..studios.replace(ids(FilterList.studios))
      ..networks.replace(ids(FilterList.networks))
      ..keywords.replace(ids(FilterList.keywords))
      ..streamingServices.replace(ids(FilterList.services))
      ..releasedFrom = from
      ..releasedTo = to
      ..minRating = minRating
      ..minVotes = minVotes
      ..minRuntime = minRuntime
      ..maxRuntime = maxRuntime
      ..originalLanguage = language
      ..sort = sort.api
      ..ascending = ascending;
  }
}

/// What the provider's ids are called, per kind, filled as choices arrive;
/// the one place screens and the sheet read choices through.
class DiscoverChoices {
  final names = signal<Map<String, Choice>>(const {});
  final _asked = <String>{};

  static String _key(GWorkKind kind, GDiscoverFacet facet, String id) {
    // Studios, keywords and languages mean the same for films and series.
    final shared =
        facet == GDiscoverFacet.STUDIO ||
        facet == GDiscoverFacet.KEYWORD ||
        facet == GDiscoverFacet.LANGUAGE ||
        facet == GDiscoverFacet.REGION;
    return '${shared ? '*' : kind.name}:${facet.name}:$id';
  }

  /// Remember what [choices] are called, as a sheet or rail loads them.
  void learn(GWorkKind kind, GDiscoverFacet facet, Iterable<Choice> choices) {
    names.value = {
      ...names.value,
      for (final choice in choices) _key(kind, facet, choice.id): choice,
    };
  }

  /// The choice [id] names once known, asking the provider for it
  /// otherwise. Reading it inside a reactive scope redraws once it arrives.
  Choice? of(GWorkKind kind, GDiscoverFacet facet, String id) {
    final key = _key(kind, facet, id);
    final known = names.value[key];
    if (known != null || !_asked.add(key)) return known;
    // Lists the provider answers whole come in one ask; the rest by id.
    final whole =
        facet == GDiscoverFacet.GENRE ||
        facet == GDiscoverFacet.LANGUAGE ||
        facet == GDiscoverFacet.STREAMING_SERVICE;
    fetch(kind, facet, ids: whole ? null : [id]).catchError((Object _) {
      _asked.remove(key);
      return const <Choice>[];
    });
    return null;
  }

  /// Choices for [facet]: featured, a search's, or the ones [ids] name.
  Future<List<Choice>> fetch(
    GWorkKind kind,
    GDiscoverFacet facet, {
    String? query,
    List<String>? ids,
  }) async {
    final data = await getIt<GraphqlService>().run(
      GDiscoverChoicesReq(
        (b) => b
          // Searches go to the provider each time; lists are read once.
          ..fetchPolicy = query == null
              ? FetchPolicy.CacheFirst
              : FetchPolicy.NetworkOnly
          ..vars.kind = kind
          ..vars.facet = facet
          ..vars.query = query
          ..vars.ids = ids == null ? null : ListBuilder<String>(ids)
          ..vars.logos =
              facet == GDiscoverFacet.STUDIO || facet == GDiscoverFacet.NETWORK,
      ),
    );
    final list = [
      for (final choice in data.discoverChoices)
        Choice(
          choice.value,
          choice.name,
          choice.image?.url,
          choice.image?.tone,
        ),
    ];
    learn(kind, facet, list);
    return list;
  }
}
