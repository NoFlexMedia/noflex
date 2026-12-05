// SPDX-License-Identifier: AGPL-3.0-only
//
// Places, as the web's `/photos/places`: where the viewer's photos were
// taken, by country and city, each with its newest photo, and the map over
// them when the server's map is on. A place's page has its photos.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/photo_map_view.data.gql.dart';
import '../../../graphql/queries/__generated__/photo_map_view.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_place_assets.req.gql.dart';
import '../../../graphql/queries/__generated__/photo_places.data.gql.dart';
import '../../../graphql/queries/__generated__/photo_places.req.gql.dart';
import '../../../layout/window.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_press.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../albums_page.dart' show ThumbSquare;
import '../photo_models.dart';
import 'photo_grid.dart';
import 'places_map.dart';

typedef Place = GPhotoPlacesData_photoPlaces;

/// Countries, each with its cities (by way of their regions), as the
/// server lists them, most photographed first.
List<({Place country, List<({Place city, Place? region})> cities})> countriesOf(
  List<Place> places,
) {
  final byId = {for (final place in places) place.tagId: place};
  Place? countryOf(Place place) {
    var at = place;
    while (at.parentId != null && byId.containsKey(at.parentId)) {
      at = byId[at.parentId]!;
    }
    return at;
  }

  return [
    for (final country in places.where((place) => place.level == 0))
      (
        country: country,
        cities: [
          for (final city in places)
            if (city.level == 2 && countryOf(city)?.tagId == country.tagId)
              (
                city: city,
                region: byId[city.parentId]?.level == 1
                    ? byId[city.parentId]
                    : null,
              ),
        ],
      ),
  ];
}

class PlacesPage extends StatefulWidget {
  const PlacesPage({super.key, this.pushed = false});
  final bool pushed;

  @override
  State<PlacesPage> createState() => _PlacesPageState();
}

class _PlacesPageState extends State<PlacesPage> {
  final _places = signal<List<Place>?>(null);
  final _map = signal<GPhotoMapViewData?>(null);
  final _error = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    final graphql = getIt<GraphqlService>();
    try {
      final data = await graphql.run(
        GPhotoPlacesReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      batch(() {
        _places.value = data.photoPlaces.toList();
        _error.value = null;
      });
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
    try {
      _map.value = await graphql.run(
        GPhotoMapViewReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
    } on Exception {
      // Without the map, the list is all there is.
    }
  }

  void _open(Place place) => unawaited(
    getIt<NavService>().push<void>(
      PlacePage(id: place.tagId, places: _places.value!),
    ),
  );

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final places = _places.value;
        if (places == null) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'Places couldn’t load',
              message: error,
              retry: () => unawaited(_load()),
            );
          }
          return Padding(
            padding: EdgeInsets.all(gutter),
            child: const NfSkeleton(height: 260),
          );
        }
        if (places.isEmpty) {
          return const NfState(
            icon: PhosphorIconsRegular.mapPin,
            title: 'No places yet',
            message:
                'Photos that say where they were taken show up here by city, '
                'region and country. Phones keep the place only when the '
                'camera app is allowed to use location.',
          );
        }
        final map = _map.value;
        final compact = context.windowClass.isCompact;
        return RefreshIndicator(
          onRefresh: _load,
          child: ListView(
            padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 48),
            children: [
              if (map?.photoMap case final style?
                  when map!.photoMapPoints.isNotEmpty) ...[
                SizedBox(
                  height: compact ? 360 : 480,
                  child: PlacesMap(
                    styleUrl: style.styleUrl,
                    attribution: style.attribution,
                    points: [
                      for (final point in map.photoMapPoints)
                        (
                          workId: point.workId,
                          latitude: point.latitude,
                          longitude: point.longitude,
                        ),
                    ],
                  ),
                ),
                const SizedBox(height: 26),
              ],
              for (final (:country, :cities) in countriesOf(places)) ...[
                InkWell(
                  onTap: () => _open(country),
                  child: Padding(
                    padding: const EdgeInsets.symmetric(vertical: 4),
                    child: Text.rich(
                      TextSpan(
                        children: [
                          TextSpan(text: '${country.name}  '),
                          TextSpan(
                            text: '${country.assetCount}',
                            style: NfType.caption,
                          ),
                        ],
                      ),
                      style: NfType.sectionTitle,
                    ),
                  ),
                ),
                const SizedBox(height: 10),
                LayoutBuilder(
                  builder: (context, constraints) {
                    final columns = compact
                        ? 2
                        : (constraints.maxWidth / 194).floor().clamp(2, 8);
                    final gap = compact ? 10.0 : 14.0;
                    final width =
                        (constraints.maxWidth - gap * (columns - 1)) / columns;
                    return Wrap(
                      spacing: gap,
                      runSpacing: 16,
                      children: [
                        for (final (:city, :region) in cities)
                          SizedBox(
                            width: width,
                            child: _PlaceCard(
                              place: city,
                              detail:
                                  '${region == null ? '' : '${region.name} · '}'
                                  '${city.assetCount} '
                                  '${city.assetCount == 1 ? 'photo' : 'photos'}',
                              onTap: () => _open(city),
                            ),
                          ),
                      ],
                    );
                  },
                ),
                const SizedBox(height: 30),
              ],
              Text(
                'Place names from GeoNames, CC BY 4.0.',
                style: NfType.caption,
              ),
            ],
          ),
        );
      },
    );
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: const NfPageBar(title: 'Places'),
      body: body,
    );
  }
}

class _PlaceCard extends StatelessWidget {
  const _PlaceCard({
    required this.place,
    required this.detail,
    required this.onTap,
  });

  final Place place;
  final String detail;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: '${place.name}, $detail',
    excludeSemantics: true,
    child: NfPressable(
      builder: (context, onPress) => InkWell(
        onTap: onTap,
        onHighlightChanged: onPress,
        borderRadius: BorderRadius.circular(NfRadii.l),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            AspectRatio(
              aspectRatio: 4 / 3,
              child: ThumbSquare(
                thumbUrl: place.cover?.thumbUrl,
                thumbhash: place.cover?.thumbhash,
                radius: NfRadii.l,
              ),
            ),
            const SizedBox(height: 8),
            Text(
              place.name,
              style: NfType.label,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
            ),
            Text(detail, style: NfType.caption, maxLines: 1),
          ],
        ),
      ),
    ),
  );
}

/// One place's photos, newest first.
class PlacePage extends StatefulWidget {
  const PlacePage({super.key, required this.id, required this.places});
  final String id;
  final List<Place> places;

  @override
  State<PlacePage> createState() => _PlacePageState();
}

class _PlacePageState extends State<PlacePage> {
  final _photos = signal<List<PhotoItem>?>(null);
  final _error = signal<String?>(null);
  late final ReadonlySignal<List<PhotoItem>> _shown = computed(
    () => _photos.value ?? const [],
  );

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GPhotoPlaceAssetsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = widget.id,
        ),
      );
      _photos.value = [
        for (final tile in data.photoPlaceAssets) RemotePhoto.fromTile(tile),
      ];
    } on Exception catch (cause) {
      _error.value = cause.toString();
    }
  }

  /// "Île-de-France · France", the place's own name aside.
  List<String> get _trail {
    final byId = {for (final place in widget.places) place.tagId: place};
    final names = <String>[];
    var at = byId[byId[widget.id]?.parentId];
    while (at != null) {
      names.add(at.name);
      at = byId[at.parentId];
    }
    return names;
  }

  @override
  Widget build(BuildContext context) {
    final place = widget.places
        .where((place) => place.tagId == widget.id)
        .firstOrNull;
    return Scaffold(
      appBar: NfPageBar(title: place?.name ?? 'Place'),
      body: SignalBuilder(
        builder: (context) {
          final gutter = context.gutter;
          final photos = _photos.value;
          if (photos == null) {
            if (_error.value case final error?) {
              return NfState.error(
                title: 'This place couldn’t load',
                message: error,
                retry: () => unawaited(_load()),
              );
            }
            return const Center(child: CircularProgressIndicator());
          }
          if (photos.isEmpty) {
            return const NfState(
              icon: PhosphorIconsRegular.mapPin,
              title: 'No photos here',
              message: 'None of your photos were taken here any more.',
            );
          }
          final trail = _trail;
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: EdgeInsets.fromLTRB(gutter, 4, gutter, 12),
                child: Text(
                  '${trail.isEmpty ? '' : '${trail.join(' · ')} · '}'
                  '${photos.length} ${photos.length == 1 ? 'photo' : 'photos'}',
                  style: NfType.small,
                ),
              ),
              Expanded(
                child: PhotoGrid(
                  photos: [
                    for (final item in photos)
                      if (item is RemotePhoto) item,
                  ],
                  padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 48),
                  onOpen: (photo) => openListViewer(_shown, photo),
                ),
              ),
            ],
          );
        },
      ),
    );
  }
}
