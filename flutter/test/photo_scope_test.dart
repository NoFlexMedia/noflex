// SPDX-License-Identifier: AGPL-3.0-only
//
// A timeline of one scope: it asks for its own scope, and follows changes
// to its photos as the web's does.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/photo_models.dart';
import 'package:noflex/features/photos/scoped_timeline.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

class FakeTimelineApi implements TimelineApi {
  FakeTimelineApi(this.photos);

  /// Every photo by month, whatever the scope.
  final Map<String, List<RemotePhoto>> photos;
  final asked = <PhotoScope>[];

  @override
  Future<List<(String, int)>> months(PhotoScope scope) async {
    asked.add(scope);
    return [
      for (final MapEntry(:key, :value) in photos.entries) (key, value.length),
    ];
  }

  @override
  Future<List<RemotePhoto>> month(PhotoScope scope, String month) async {
    asked.add(scope);
    return photos[month] ?? const [];
  }
}

RemotePhoto photo(
  String id,
  String month, {
  bool favorite = false,
  bool archived = false,
}) => RemotePhoto(
  workId: id,
  takenAt: DateTime.utc(2026, int.parse(month.substring(5)), 3),
  takenMonth: month,
  isVideo: false,
  favorite: favorite,
  archived: archived,
  thumbUrl: '/t/$id',
);

void main() {
  test('each scope says what it is to the server', () {
    expect(PhotoScope.timeline.input, isNull);
    expect(PhotoScope.favorites.input?.view, GPhotoView.FAVORITES);
    expect(PhotoScope.trash.input?.view, GPhotoView.TRASH);
    expect(const PhotoScope.album('al').input?.album, 'al');
    expect(const PhotoScope.partner('p').input?.partner, 'p');
    expect(const PhotoScope.album('al'), const PhotoScope.album('al'));
    expect(const PhotoScope.album('al') == PhotoScope.favorites, isFalse);
  });

  test('a scope reads its months and photos as itself', () async {
    final api = FakeTimelineApi({
      '2026-07': [photo('a', '2026-07', favorite: true)],
      '2026-06': [photo('b', '2026-06', favorite: true)],
    });
    final timeline = ScopedTimeline(PhotoScope.favorites, api: api);
    await timeline.refresh();
    await timeline.loadMonth('2026-07');
    expect(timeline.loaded.value, isTrue);
    expect(timeline.total.value, 2);
    expect(api.asked, everyElement(PhotoScope.favorites));
    expect(timeline.order.value, ['a']);
    timeline.dispose();
  });

  test('a change keeps what still belongs, and the counts follow', () async {
    final api = FakeTimelineApi({
      '2026-07': [
        photo('a', '2026-07', favorite: true),
        photo('b', '2026-07', favorite: true),
      ],
      '2026-06': [photo('c', '2026-06', favorite: true)],
    });
    final timeline = ScopedTimeline(PhotoScope.favorites, api: api);
    await timeline.refresh();
    await timeline.loadMonth('2026-07');
    await timeline.loadMonth('2026-06');

    // "a" is unfavorited, so it leaves; "b" is archived, and stays a favorite.
    timeline.apply([
      photo('a', '2026-07'),
      photo('b', '2026-07', favorite: true, archived: true),
    ], (photo) => photo.favorite);
    final july = timeline.months.value.first;
    expect(july.count, 1);
    expect(july.assets!.single.archived, isTrue);

    // Dropping the last of a month drops the month.
    timeline.drop(['c']);
    expect([for (final m in timeline.months.value) m.month], ['2026-07']);
    expect(timeline.total.value, 1);
    timeline.dispose();
  });
}
