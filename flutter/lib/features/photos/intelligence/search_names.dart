// SPDX-License-Identifier: AGPL-3.0-only
//
// The people, pets, places and albums whose names match a search of
// Photos, as the web's command palette lists them (`lib/photos/find.svelte.ts`):
// read once from what People, Places and Albums already ask for, and matched
// here as the query is typed.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/photo_albums.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_places.req.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../albums_page.dart' show AlbumPage, ThumbSquare;
import '../photos_service.dart';
import '../scope_view.dart' show pushPhotosPage;
import 'people_page.dart';
import 'places_page.dart';

enum NameKind {
  person('Person'),
  pet('Pet'),
  place('Place'),
  album('Album');

  const NameKind(this.label);
  final String label;
}

/// A person, pet, place or album whose name matched.
class NameHit {
  const NameHit({
    required this.kind,
    required this.name,
    required this.count,
    required this.picture,
    required this.open,
  });

  final NameKind kind;
  final String name;
  final int count;

  /// A face for people and pets, a cover for places and albums.
  final Widget Function(double size) picture;
  final VoidCallback open;
}

/// Every name there is to match, read once per search screen.
class PhotoNames {
  Future<List<NameHit>>? _all;

  void forget() => _all = null;

  Future<List<NameHit>> _read() async {
    final graphql = getIt<GraphqlService>();
    // People and places are the viewer's own library's; albums may be
    // shared with them without one.
    final own = getIt<PhotosService>().library.value != null;
    Future<T?> quietly<T>(Future<T> read) =>
        read.then<T?>((value) => value).catchError((Object _) => null);
    final (people, places, albums) = await (
      own
          ? quietly(loadPeople(policy: FetchPolicy.CacheFirst))
          : Future.value(),
      own
          ? quietly(
              graphql.run(
                GPhotoPlacesReq((b) => b..fetchPolicy = FetchPolicy.CacheFirst),
              ),
            )
          : Future.value(),
      quietly(
        graphql.run(
          GPhotoAlbumsReq((b) => b..fetchPolicy = FetchPolicy.CacheFirst),
        ),
      ),
    ).wait;
    final placeList = places?.photoPlaces.toList() ?? const <Place>[];
    return [
      if (people != null)
        for (final cluster in [...people.people, ...people.pets])
          if (cluster.name case final name? when !cluster.hidden)
            NameHit(
              kind: cluster.kind == GDetectionKind.PET
                  ? NameKind.pet
                  : NameKind.person,
              name: name,
              count: cluster.assetCount,
              picture: (size) => clusterFace(cluster, size: size),
              open: () => unawaited(pushPhotosPage(PersonPage(id: cluster.id))),
            ),
      // Lisbon the city sits in Lisbon the region: the city is the one
      // meant, and one "Lisbon" is listed.
      for (final place in placeList)
        if (!placeList.any(
          (each) => each.parentId == place.tagId && each.name == place.name,
        ))
          NameHit(
            kind: NameKind.place,
            name: place.name,
            count: place.assetCount,
            picture: (size) => SizedBox.square(
              dimension: size,
              child: ThumbSquare(
                thumbUrl: place.cover?.thumbUrl,
                thumbhash: place.cover?.thumbhash,
                empty: const Icon(PhosphorIconsRegular.mapPin, size: 22),
              ),
            ),
            open: () => unawaited(
              pushPhotosPage(PlacePage(id: place.tagId, places: placeList)),
            ),
          ),
      if (albums != null)
        for (final album in albums.photoAlbums)
          NameHit(
            kind: NameKind.album,
            name: album.title,
            count: album.itemCount,
            picture: (size) => SizedBox.square(
              dimension: size,
              child: ThumbSquare(
                thumbUrl: album.cover?.thumbUrl,
                thumbhash: album.cover?.thumbhash,
                empty: const Icon(PhosphorIconsRegular.images, size: 22),
              ),
            ),
            open: () => unawaited(pushPhotosPage(AlbumPage(id: album.id))),
          ),
    ];
  }

  /// Names that start with [query] first, then those with a word that does,
  /// then the rest that contain it; the most photographed first within each.
  Future<List<NameHit>> match(String query) async {
    final needle = query.trim().toLowerCase();
    if (needle.length < 2) return const [];
    final all = await (_all ??= _read());
    int rank(String name) {
      final hay = name.toLowerCase();
      if (hay.startsWith(needle)) return 0;
      if (hay.split(RegExp(r'\s+')).any((word) => word.startsWith(needle))) {
        return 1;
      }
      return hay.contains(needle) ? 2 : -1;
    }

    final ranked = [
      for (final hit in all)
        if (rank(hit.name) case final at when at >= 0) (at, hit),
    ]..sort((a, b) => a.$1 != b.$1 ? a.$1 - b.$1 : b.$2.count - a.$2.count);
    return [for (final (_, hit) in ranked) hit];
  }
}

/// The names that matched, as a row of faces and covers above the photos.
class NameMatches extends StatelessWidget {
  const NameMatches({super.key, required this.hits});

  final List<NameHit> hits;

  static const _size = 72.0;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return SizedBox(
      height: _size + 44,
      child: ListView.separated(
        scrollDirection: Axis.horizontal,
        padding: EdgeInsets.symmetric(horizontal: gutter),
        itemCount: hits.length,
        separatorBuilder: (_, _) => const SizedBox(width: 12),
        itemBuilder: (context, index) {
          final hit = hits[index];
          return Semantics(
            button: true,
            label: '${hit.kind.label}: ${hit.name}',
            excludeSemantics: true,
            child: InkWell(
              borderRadius: BorderRadius.circular(NfRadii.m),
              onTap: hit.open,
              child: SizedBox(
                width: _size + 12,
                child: Column(
                  children: [
                    hit.picture(_size),
                    const SizedBox(height: 6),
                    Text(
                      hit.name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      textAlign: TextAlign.center,
                      style: nfText(12.5, weight: 600),
                    ),
                    Text(
                      hit.kind.label,
                      maxLines: 1,
                      textAlign: TextAlign.center,
                      style: NfType.caption,
                    ),
                  ],
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}
