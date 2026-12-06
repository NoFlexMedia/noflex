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
import '../photo_cards.dart';
import '../photo_models.dart';
import '../photo_set.dart';
import '../scope_view.dart';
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

/// Wide enough for the map and the photos side by side.
const _sideBySide = 900.0;

class _PlacesPageState extends State<PlacesPage> {
  final _places = signal<List<Place>?>(null);
  final _map = signal<GPhotoMapViewData?>(null);
  final _error = signal<String?>(null);

  /// The dot picked on the map: its photos, and whether they're read yet.
  final _picked = signal<List<String>?>(null);
  final _reading = signal(false);
  late final _dot = PhotoSet(onChanged: () => unawaited(_reloadMap()));
  var _pickedAt = 0;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _dot.dispose();
    super.dispose();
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
    await _reloadMap();
  }

  Future<void> _reloadMap() async {
    try {
      final map = await getIt<GraphqlService>().run(
        GPhotoMapViewReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      if (mounted) _map.value = map;
    } on Exception {
      // Without the map, the list is all there is.
    }
  }

  /// Show the photos under a dot, read a few at a time.
  Future<void> _pick(List<String> ids) async {
    final at = ++_pickedAt;
    batch(() {
      _picked.value = ids;
      _reading.value = true;
    });
    final photos = await readPhotos(ids);
    if (!mounted || at != _pickedAt) return;
    batch(() {
      _dot.show(photos);
      _reading.value = false;
    });
  }

  void _clear() {
    _pickedAt++;
    batch(() {
      _picked.value = null;
      _reading.value = false;
      _dot.controller.selection.clear();
    });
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
            padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 0),
            child: const NfSkeleton(height: 360),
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
        final data = _map.value;
        final style = data?.photoMap;
        final picked = _picked.value;
        if (style == null || data!.photoMapPoints.isEmpty) {
          return _PlaceList(places: places, onOpen: _open, onRefresh: _load);
        }
        final map = PlacesMap(
          styleUrl: style.styleUrl,
          attribution: style.attribution,
          points: [
            for (final point in data.photoMapPoints)
              (
                workId: point.workId,
                latitude: point.latitude,
                longitude: point.longitude,
              ),
          ],
          selected: picked?.toSet(),
          onSelect: (ids) => unawaited(_pick(ids)),
        );
        // With nothing picked, the places beside the map; a dot picked,
        // just its photos.
        final pane = picked == null
            ? _PlaceList(places: places, onOpen: _open, onRefresh: _load)
            : _DotPhotos(
                set: _dot,
                count: picked.length,
                reading: _reading.value,
                onClear: _clear,
              );
        return LayoutBuilder(
          builder: (context, constraints) {
            if (constraints.maxWidth >= _sideBySide) {
              return Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Expanded(
                    flex: 11,
                    child: Padding(
                      padding: EdgeInsets.fromLTRB(gutter, 12, 0, gutter),
                      child: map,
                    ),
                  ),
                  Expanded(flex: 9, child: pane),
                ],
              );
            }
            final height = (constraints.maxHeight * 0.42).clamp(220.0, 420.0);
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Padding(
                  padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 4),
                  child: SizedBox(height: height, child: map),
                ),
                Expanded(child: pane),
              ],
            );
          },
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

/// Countries, each with its cities as cards.
class _PlaceList extends StatelessWidget {
  const _PlaceList({
    required this.places,
    required this.onOpen,
    required this.onRefresh,
  });

  final List<Place> places;
  final void Function(Place place) onOpen;
  final Future<void> Function() onRefresh;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return RefreshIndicator(
      onRefresh: onRefresh,
      child: ListView(
        padding: EdgeInsets.fromLTRB(gutter, 16, gutter, 48),
        children: [
          for (final (:country, :cities) in countriesOf(places)) ...[
            NfSectionHead(
              country.name,
              onTap: () => onOpen(country),
              trailing: Text(
                '${country.assetCount} '
                '${country.assetCount == 1 ? 'photo' : 'photos'}',
                style: NfType.caption,
              ),
            ),
            const SizedBox(height: 12),
            LayoutBuilder(
              builder: (context, constraints) {
                final columns = (constraints.maxWidth / 190).floor().clamp(
                  2,
                  8,
                );
                const gap = 14.0;
                final width =
                    (constraints.maxWidth - gap * (columns - 1)) / columns;
                return Wrap(
                  spacing: gap,
                  runSpacing: 20,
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
                          onTap: () => onOpen(city),
                        ),
                      ),
                  ],
                );
              },
            ),
            const SizedBox(height: 30),
          ],
          Text('Place names from GeoNames, CC BY 4.0.', style: NfType.caption),
        ],
      ),
    );
  }
}

/// The photos under the dot picked on the map, as the timeline shows them,
/// under a chip that puts the places back.
class _DotPhotos extends StatelessWidget {
  const _DotPhotos({
    required this.set,
    required this.count,
    required this.reading,
    required this.onClear,
  });

  final PhotoSet set;
  final int count;
  final bool reading;
  final VoidCallback onClear;

  static const _extent = 60.0;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final head = Padding(
      padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 8),
      child: Align(
        alignment: Alignment.centerLeft,
        child: _FilterChip(
          label: '$count ${count == 1 ? 'photo' : 'photos'} here',
          onClear: onClear,
        ),
      ),
    );
    if (reading) {
      return Stack(
        children: [
          const Positioned.fill(child: PhotoGridSkeleton(top: _extent - 12)),
          head,
        ],
      );
    }
    return ScopeView(
      controller: set.controller,
      header: head,
      headerExtent: _extent,
    );
  }
}

/// What the photos are filtered to, and a way to stop.
class _FilterChip extends StatelessWidget {
  const _FilterChip({required this.label, required this.onClear});

  final String label;
  final VoidCallback onClear;

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    label: '$label. Show all places',
    excludeSemantics: true,
    child: NfPressable(
      builder: (context, onPress) => Material(
        color: NfColors.text,
        shape: const StadiumBorder(),
        clipBehavior: Clip.antiAlias,
        child: InkWell(
          onTap: onClear,
          onHighlightChanged: onPress,
          child: Padding(
            padding: const EdgeInsets.fromLTRB(12, 8, 10, 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                const Icon(
                  PhosphorIconsFill.mapPin,
                  size: 14,
                  color: Color(0xFF0B0C0F),
                ),
                const SizedBox(width: 6),
                Text(
                  label,
                  style: nfText(
                    13,
                    weight: 600,
                    color: const Color(0xFF0B0C0F),
                  ),
                ),
                const SizedBox(width: 8),
                const Icon(
                  PhosphorIconsBold.x,
                  size: 13,
                  color: Color(0xFF0B0C0F),
                ),
              ],
            ),
          ),
        ),
      ),
    ),
  );
}

class _PlaceCard extends StatefulWidget {
  const _PlaceCard({
    required this.place,
    required this.detail,
    required this.onTap,
  });

  final Place place;
  final String detail;
  final VoidCallback onTap;

  @override
  State<_PlaceCard> createState() => _PlaceCardState();
}

class _PlaceCardState extends State<_PlaceCard> {
  final _reveal = CardReveal();

  @override
  Widget build(BuildContext context) {
    final _PlaceCard(:place, :detail, :onTap) = widget;
    return Semantics(
      button: true,
      label: '${place.name}, $detail',
      excludeSemantics: true,
      child: NfPressable(
        builder: (context, onPress) => InkWell(
          onTap: onTap,
          onHighlightChanged: onPress,
          onHover: (hovering) => _reveal.hovered.value = hovering,
          hoverColor: Colors.transparent,
          borderRadius: BorderRadius.circular(NfRadii.m),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              CardLift(
                reveal: _reveal,
                child: AspectRatio(
                  aspectRatio: 4 / 3,
                  child: ThumbSquare(
                    thumbUrl: place.cover?.thumbUrl,
                    thumbhash: place.cover?.thumbhash,
                  ),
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
  late final _set = PhotoSet(onChanged: () => unawaited(_load()));
  final _loaded = signal(false);
  final _error = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  @override
  void dispose() {
    _set.dispose();
    super.dispose();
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
      if (!mounted) return;
      batch(() {
        _set.show([
          for (final tile in data.photoPlaceAssets) RemotePhoto.fromTile(tile),
        ]);
        _loaded.value = true;
        _error.value = null;
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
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

  static const _extent = 44.0;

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
          if (!_loaded.value) {
            if (_error.value case final error?) {
              return NfState.error(
                title: 'This place couldn’t load',
                message: error,
                retry: () => unawaited(_load()),
              );
            }
            return const PhotoGridSkeleton(top: _extent);
          }
          final total = _set.timeline.total.value;
          if (total == 0) {
            return const NfState(
              icon: PhosphorIconsRegular.mapPin,
              title: 'No photos here',
              message: 'None of your photos were taken here any more.',
            );
          }
          final trail = _trail;
          return ScopeView(
            controller: _set.controller,
            headerExtent: _extent,
            header: Padding(
              padding: EdgeInsets.fromLTRB(gutter, 4, gutter, 12),
              child: Text(
                '${trail.isEmpty ? '' : '${trail.join(' · ')} · '}'
                '$total ${total == 1 ? 'photo' : 'photos'}',
                style: NfType.small,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
              ),
            ),
          );
        },
      ),
    );
  }
}
