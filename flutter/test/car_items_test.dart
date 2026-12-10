// SPDX-License-Identifier: AGPL-3.0-only
//
// Android Auto's view of Music: the tabs, the ids its items carry, the
// pictures' URIs, and what a spoken "play …" picks.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/car/car_items.dart';

void main() {
  test('the car gets at most four tabs, online or not', () {
    for (final online in [true, false]) {
      final tabs = carRoot(online: online);
      expect(tabs.length, lessThanOrEqualTo(4));
      expect(tabs.every((tab) => tab.playable == false), isTrue);
    }
    expect(
      [for (final tab in carRoot(online: false)) CarId.parse(tab.id)!.kind],
      everyElement(
        isIn([
          CarKind.offlineAlbums,
          CarKind.offlineArtists,
          CarKind.offlinePlaylists,
        ]),
      ),
    );
  });

  test('an id carries any argument back unchanged', () {
    const id = CarId(CarKind.radio, ['MOOD', 'Late night: 3/4 time']);
    expect(CarId.parse(id.id), id);
    expect(CarId.parse(id.id)!.second, 'Late night: 3/4 time');
    expect(CarId.parse('track::w1')!.args, ['', 'w1']);
    expect(CarId.parse('nonsense:1'), isNull);
  });

  test('a picture reaches the car through the provider and back', () {
    const url = 'http://192.168.1.20:28793/images/a.jpg?token=t&w=360';
    final uri = carArtUri(url);
    expect(uri.scheme, 'content');
    expect(uri.host, carArtAuthority);
    expect(carArtUrl(uri), url);
    expect(carArtUrl(carArtUri('file:///data/secret')), isNull);
  });

  group('a spoken “play …”', () {
    const found = CarFound(
      artists: [
        (id: CarId(CarKind.shuffleArtist, ['ar']), name: 'Aurora Lane'),
      ],
      albums: [
        (
          id: CarId(CarKind.album, ['al']),
          name: 'Northern Hours',
          artist: 'Aurora Lane',
        ),
      ],
      tracks: [
        (
          id: CarId(CarKind.track, ['al', 't1']),
          name: 'Harbor',
          artist: 'Aurora Lane',
        ),
      ],
      playlists: [
        (id: CarId(CarKind.playlist, ['p']), name: 'Drive'),
      ],
    );

    test('plays what the assistant focused on', () {
      final pick = carSearchPick(found, 'northern hours', {
        'android.intent.extra.focus': 'vnd.android.cursor.item/album',
        'android.intent.extra.album': 'Northern Hours',
      });
      expect(pick, const CarId(CarKind.album, ['al']));
      expect(
        carSearchWords('northern hours by aurora lane', {
          'android.intent.extra.focus': 'vnd.android.cursor.item/artist',
          'android.intent.extra.artist': 'Aurora Lane',
        }),
        'Aurora Lane',
      );
    });

    test('takes a name said exactly, an artist first', () {
      expect(
        carSearchPick(found, 'aurora lane', null),
        const CarId(CarKind.shuffleArtist, ['ar']),
      );
      expect(
        carSearchPick(found, 'Northern Hours by Aurora Lane', null),
        const CarId(CarKind.album, ['al']),
      );
      expect(
        carSearchPick(found, 'drive', null),
        const CarId(CarKind.playlist, ['p']),
      );
    });

    test('else plays the first track found, and nothing when none is', () {
      expect(
        carSearchPick(found, 'harb', null),
        const CarId(CarKind.track, ['al', 't1']),
      );
      expect(carSearchPick(const CarFound(), 'anything', null), isNull);
    });
  });
}
