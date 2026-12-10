// SPDX-License-Identifier: AGPL-3.0-only
//
// A work as the UI draws it. Generated GraphQL types differ per operation and
// can't carry a linked server or live in the offline manifest, so everything
// is mapped to this once, at the seam, right where a query's answer arrives.

import 'package:flutter/foundation.dart';

import '../graphql/__generated__/schema.schema.gql.dart';
import '../graphql/queries/fragments/__generated__/external_id_fields.data.gql.dart';
import '../graphql/queries/fragments/__generated__/work_card.data.gql.dart';
import '../utils/images.dart';

/// An id in a namespace (`imdb`, `isbn`, a plugin's own). Opaque: the app
/// never reads meaning into a namespace, and two ids name the same thing only
/// when both parts match and they're read with the same kind of title.
@immutable
class ExternalId {
  const ExternalId(this.namespace, this.value);
  factory ExternalId.of(GExternalIdFields id) =>
      ExternalId(id.namespace, id.value);
  final String namespace;
  final String value;

  @override
  bool operator ==(Object other) =>
      other is ExternalId &&
      other.namespace == namespace &&
      other.value == value;

  @override
  int get hashCode => Object.hash(namespace, value);
}

List<ExternalId> externalIdsOf(Iterable<GExternalIdFields> ids) => [
  for (final id in ids) ExternalId.of(id),
];

/// What makes two titles of [kind] the same: any id they share. One
/// provider's film and series ids may overlap, so the kind is part of it.
Iterable<String> idKeys(String kind, Iterable<ExternalId> ids) =>
    ids.map((id) => '$kind:${id.namespace}:${id.value}');

class WatchData {
  const WatchData({
    this.played = false,
    this.positionMs,
    this.favorite = false,
    this.bookProgress,
    this.rating,
    this.hidden = false,
  });

  factory WatchData.fromJson(Map<String, dynamic> json) => WatchData(
    played: json['played'] as bool? ?? false,
    positionMs: json['positionMs'] as int?,
    favorite: json['favorite'] as bool? ?? false,
    bookProgress: (json['bookProgress'] as num?)?.toDouble(),
    rating: (json['rating'] as num?)?.toDouble(),
    hidden: json['hidden'] as bool? ?? false,
  );

  final bool played;
  final int? positionMs;
  final bool favorite;

  /// How far through an ebook the reader is, 0 to 1.
  final double? bookProgress;

  /// The viewer's own rating, out of 10.
  final double? rating;

  /// A track the viewer hid ("Don't play this"): nothing picked for them
  /// plays it, and a play-through passes over it.
  final bool hidden;

  WatchData copyWith({
    bool? played,
    int? positionMs,
    bool? favorite,
    double? bookProgress,
    double? Function()? rating,
    bool? hidden,
  }) => WatchData(
    played: played ?? this.played,
    positionMs: positionMs ?? this.positionMs,
    favorite: favorite ?? this.favorite,
    bookProgress: bookProgress ?? this.bookProgress,
    rating: rating == null ? this.rating : rating(),
    hidden: hidden ?? this.hidden,
  );

  Map<String, dynamic> toJson() => {
    'played': played,
    'positionMs': positionMs,
    'favorite': favorite,
    'bookProgress': bookProgress,
    'rating': rating,
    'hidden': hidden,
  };
}

/// A linked server a work came from, reduced to what requests need.
class ServerRef {
  const ServerRef({
    required this.id,
    required this.name,
    required this.origin,
    required this.apiKey,
  });
  final String id;
  final String name;
  final String origin;
  final String apiKey;
}

const _containerKinds = {'SERIES', 'SEASON', 'ARTIST', 'ALBUM'};

class WorkSummary {
  const WorkSummary({
    required this.id,
    required this.kind,
    required this.libraryId,
    required this.title,
    this.parentId,
    this.seriesId,
    this.year,
    this.communityRating,
    this.indexNumber,
    this.indexEnd,
    this.parentIndex,
    this.runtimeMs,
    this.externalIds = const [],
    this.seriesExternalIds = const [],
    this.images = const [],
    this.userData,
    this.seriesTitle,
    this.overview,
    this.server,
    this.indexing,
  });

  factory WorkSummary.fromCard(
    GWorkCard card, {
    String? seriesTitle,
    String? seriesId,
    String? overview,
    List<ExternalId> seriesExternalIds = const [],
    ServerRef? server,
  }) => WorkSummary(
    id: card.id,
    kind: card.kind.name,
    parentId: card.parentId,
    seriesId: seriesId,
    libraryId: card.libraryId,
    title: card.title,
    year: card.year,
    communityRating: card.communityRating,
    indexNumber: card.indexNumber,
    indexEnd: card.indexEnd,
    parentIndex: card.parentIndex,
    runtimeMs: card.runtimeMs,
    externalIds: externalIdsOf(card.externalIds),
    seriesExternalIds: seriesExternalIds,
    images: [
      for (final image in card.images)
        ArtImage(image.kind.name, _absolute(image.url, server)),
    ],
    userData: card.userData == null
        ? null
        : WatchData(
            played: card.userData!.played,
            positionMs: card.userData!.positionMs,
            favorite: card.userData!.favorite,
            bookProgress: card.userData!.bookProgress,
            rating: card.userData!.rating,
            hidden: card.userData!.hidden,
          ),
    seriesTitle: seriesTitle,
    overview: overview,
    server: server,
    indexing: card.indexing?.name,
  );

  factory WorkSummary.fromJson(Map<String, dynamic> json) => WorkSummary(
    id: json['id'] as String,
    kind: json['kind'] as String,
    parentId: json['parentId'] as String?,
    libraryId: json['libraryId'] as String,
    title: json['title'] as String,
    year: json['year'] as int?,
    communityRating: (json['communityRating'] as num?)?.toDouble(),
    indexNumber: json['indexNumber'] as int?,
    indexEnd: json['indexEnd'] as int?,
    parentIndex: json['parentIndex'] as int?,
    runtimeMs: json['runtimeMs'] as int?,
    images: [
      for (final image in json['images'] as List? ?? const [])
        ArtImage.fromJson((image as Map).cast<String, dynamic>()),
    ],
    userData: json['userData'] == null
        ? null
        : WatchData.fromJson((json['userData'] as Map).cast<String, dynamic>()),
    seriesTitle: json['seriesTitle'] as String?,
    overview: json['overview'] as String?,
  );

  final String id;

  /// The `WorkKind` name; a string so a work can sit in the offline manifest.
  final String kind;
  final String? parentId;

  /// The show a season or an episode belongs to. Cards leave it out, as it
  /// costs the server a lookup for each; `placeOf` reads it when needed.
  final String? seriesId;
  final String libraryId;
  final String title;
  final int? year;
  final double? communityRating;
  final int? indexNumber;
  final int? indexEnd;
  final int? parentIndex;
  final int? runtimeMs;
  final List<ExternalId> externalIds;
  final List<ExternalId> seriesExternalIds;
  final List<ArtImage> images;
  final WatchData? userData;
  final String? seriesTitle;
  final String? overview;

  /// Null on the home server.
  final ServerRef? server;

  /// The `IndexingStage` name while the server is still working on this title.
  /// Left out of the offline manifest: it's only true of the moment it was read.
  final String? indexing;

  /// This work as [answer] has it now, keeping what only its list knew. Null
  /// means it's gone or out of reach, so nothing more is coming.
  WorkSummary updatedBy(WorkSummary? answer) => WorkSummary(
    id: id,
    kind: answer?.kind ?? kind,
    libraryId: libraryId,
    title: answer?.title ?? title,
    parentId: parentId,
    seriesId: seriesId,
    year: answer?.year ?? year,
    communityRating: answer?.communityRating ?? communityRating,
    indexNumber: indexNumber,
    indexEnd: indexEnd,
    parentIndex: parentIndex,
    runtimeMs: answer?.runtimeMs ?? runtimeMs,
    externalIds: answer?.externalIds ?? externalIds,
    seriesExternalIds: seriesExternalIds,
    images: answer?.images ?? images,
    userData: userData,
    seriesTitle: seriesTitle,
    overview: overview,
    server: server,
    indexing: answer?.indexing,
  );

  bool get isContainer => _containerKinds.contains(kind);
  bool get isEpisode => kind == GWorkKind.EPISODE.name;

  /// Where a list asks for the series, an episode or a season leads with it.
  bool get underSeries =>
      seriesTitle != null && (isEpisode || kind == GWorkKind.SEASON.name);

  String get heading => underSeries ? seriesTitle! : title;

  /// The episode's or season's own title, below its series. Unmatched
  /// episodes are only titled with their number.
  String get episodeTitle =>
      underSeries &&
          !RegExp(r'^episode \d+$', caseSensitive: false).hasMatch(title)
      ? title
      : '';

  /// "S1 · E2" for an episode, the year otherwise.
  String get subtitle {
    if (isEpisode && indexNumber != null) {
      final episode = indexEnd != null
          ? 'E$indexNumber–$indexEnd'
          : 'E$indexNumber';
      return parentIndex != null ? 'S$parentIndex · $episode' : episode;
    }
    return year?.toString() ?? '';
  }

  /// The offline manifest holds no credentials, so a downloaded work gets its
  /// linked server back from the session.
  WorkSummary withServer(ServerRef? server) => WorkSummary(
    id: id,
    kind: kind,
    parentId: parentId,
    seriesId: seriesId,
    libraryId: libraryId,
    title: title,
    year: year,
    communityRating: communityRating,
    indexNumber: indexNumber,
    indexEnd: indexEnd,
    parentIndex: parentIndex,
    runtimeMs: runtimeMs,
    externalIds: externalIds,
    seriesExternalIds: seriesExternalIds,
    images: images,
    userData: userData,
    seriesTitle: seriesTitle,
    overview: overview,
    server: server,
  );

  /// For the offline manifest. Image URLs stay as they are; the manifest keeps
  /// its own local copy of the art.
  Map<String, dynamic> toJson() => {
    'id': id,
    'kind': kind,
    'parentId': parentId,
    'libraryId': libraryId,
    'title': title,
    'year': year,
    'communityRating': communityRating,
    'indexNumber': indexNumber,
    'indexEnd': indexEnd,
    'parentIndex': parentIndex,
    'runtimeMs': runtimeMs,
    'images': [for (final image in images) image.toJson()],
    'userData': userData?.toJson(),
    'seriesTitle': seriesTitle,
    'overview': overview,
  };
}

/// Responses use paths relative to the server that sent them.
String _absolute(String url, ServerRef? server) =>
    server != null && url.startsWith('/') ? '${server.origin}$url' : url;
