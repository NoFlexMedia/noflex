// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos read some other way than a timeline scope (a person's, a place's,
// a dot on the map) shown as the timeline shows them: justified, by month
// and day, with picking, the selection bar and the viewer over just them.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/photo_assets_by_id.req.gql.dart';
import '../../services/graphql.dart';

import '../../layout/window.dart';
import '../../widgets/nf_state.dart';

import 'photo_models.dart';
import 'scope_view.dart';
import 'scoped_timeline.dart';

/// [photos] grouped into months, newest first, as `photoTimeline` would.
List<RemoteMonth> monthsOf(List<RemotePhoto> photos) {
  final byMonth = <String, List<RemotePhoto>>{};
  for (final photo in photos) {
    byMonth
        .putIfAbsent(photo.takenMonth ?? monthKeyOf(photo.takenAt), () => [])
        .add(photo);
  }
  final keys = byMonth.keys.toList()..sort((a, b) => b.compareTo(a));
  return [
    for (final key in keys)
      RemoteMonth(
        month: key,
        count: byMonth[key]!.length,
        assets: byMonth[key]!..sort((a, b) => b.takenAt.compareTo(a.takenAt)),
      ),
  ];
}

/// The set as a timeline reads it, so a refresh after an undo finds it.
class _SetApi implements TimelineApi {
  var photos = const <RemotePhoto>[];

  @override
  Future<List<(String, int)>> months(PhotoScope scope) async => [
    for (final month in monthsOf(photos)) (month.month, month.count),
  ];

  @override
  Future<List<RemotePhoto>> month(PhotoScope scope, String month) async => [
    for (final each in monthsOf(photos))
      if (each.month == month) ...?each.assets,
  ];
}

/// A set of the viewer's photos as a timeline, with what can be done to
/// them. Every month is laid out at once, so the viewer steps through all of
/// them.
class PhotoSet {
  PhotoSet({VoidCallback? onChanged, ExtraActions? extraActions})
    : this._(_SetApi(), onChanged, extraActions);

  PhotoSet._(this._api, VoidCallback? onChanged, ExtraActions? extraActions)
    : timeline = ScopedTimeline(PhotoScope.timeline, api: _api) {
    controller = ScopeController(
      source: timeline,
      kind: ScopeKind.found,
      onChanged: onChanged,
      extraActions: extraActions,
    );
  }

  final _SetApi _api;
  final ScopedTimeline timeline;
  late final ScopeController controller;

  /// Show [photos], dropping from the selection any that left.
  void show(List<RemotePhoto> photos) {
    _api.photos = photos;
    final ids = {for (final photo in photos) photo.workId};
    timeline.months.value = monthsOf(photos);
    timeline.loaded.value = true;
    controller.selection.forget([
      for (final id in controller.selection.ids.value)
        if (!ids.contains(id)) id,
    ]);
  }

  void dispose() {
    controller.dispose();
    timeline.dispose();
  }
}

/// [ids]' photos, read [_most] to a request (the most `photoAssets` takes),
/// in no particular order; ones that are gone are left out.
Future<List<RemotePhoto>> readPhotos(List<String> ids) async {
  final graphql = getIt<GraphqlService>();
  final found = <RemotePhoto>[];
  for (var at = 0; at < ids.length; at += _most) {
    final data = await graphql.run(
      GPhotoAssetsByIdReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.workIds.addAll(ids.skip(at).take(_most)),
      ),
    );
    found.addAll(data.photoAssets.map(RemotePhoto.fromTile));
  }
  return found;
}

const _most = 500;

/// Photos arriving, in the shape the timeline will draw them: a month's
/// heading and justified rows, under [top] of the page's own heading.
class PhotoGridSkeleton extends StatelessWidget {
  const PhotoGridSkeleton({super.key, this.top = 0});

  final double top;

  static const _rows = [
    [3, 2, 4],
    [2, 3, 3, 2],
    [4, 3],
    [2, 2, 3],
  ];

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return LayoutBuilder(
      builder: (context, constraints) {
        final narrow = constraints.maxWidth < 640;
        final height = narrow ? 110.0 : 170.0;
        final gap = narrow ? 2.0 : 4.0;
        return ListView(
          physics: const NeverScrollableScrollPhysics(),
          padding: EdgeInsets.fromLTRB(gutter, top + 12, gutter, 0),
          children: [
            const Align(
              alignment: Alignment.centerLeft,
              child: NfSkeleton(width: 160, height: 22),
            ),
            const SizedBox(height: 16),
            for (final row in _rows) ...[
              SizedBox(
                height: height,
                child: Row(
                  children: [
                    for (final (index, flex) in row.indexed) ...[
                      if (index > 0) SizedBox(width: gap),
                      Expanded(flex: flex, child: const NfSkeleton(radius: 0)),
                    ],
                  ],
                ),
              ),
              SizedBox(height: gap),
            ],
          ],
        );
      },
    );
  }
}
