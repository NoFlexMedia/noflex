// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:typed_data';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/intelligence/duplicates_page.dart';
import 'package:noflex/features/photos/intelligence/mvt.dart';
import 'package:noflex/features/photos/intelligence/photo_grid.dart';
import 'package:noflex/features/photos/intelligence/places_map.dart';
import 'package:noflex/features/photos/intelligence/places_page.dart';

/// Protobuf by hand: a varint, and a length-delimited field.
List<int> varint(int value) {
  final out = <int>[];
  while (value >= 0x80) {
    out.add((value & 0x7f) | 0x80);
    value >>= 7;
  }
  return [...out, value];
}

List<int> field(int number, List<int> bytes) => [
  ...varint(number << 3 | 2),
  ...varint(bytes.length),
  ...bytes,
];

List<int> packed(int number, List<int> values) =>
    field(number, [for (final value in values) ...varint(value)]);

int zigzag(int n) => (n << 1) ^ (n >> 63);

void main() {
  test('a vector tile reads as its layers, features and geometry', () {
    // A square of water from (10, 10) to (20, 20), and a city's name.
    final square = [
      9, zigzag(10), zigzag(10), // MoveTo
      (3 << 3) | 2, zigzag(10), 0, 0, zigzag(10), zigzag(-10), 0, // LineTo ×3
      15, // ClosePath
    ];
    final water = field(3, [
      ...field(1, 'water'.codeUnits),
      ...field(2, [...varint(3 << 3), ...varint(3), ...packed(4, square)]),
      ...varint(5 << 3),
      ...varint(4096),
    ]);
    final place = field(3, [
      ...field(1, 'place'.codeUnits),
      ...field(2, [
        ...packed(2, [0, 0, 1, 1]),
        ...varint(3 << 3),
        ...varint(1),
        ...packed(4, [9, zigzag(100), zigzag(200)]),
      ]),
      ...field(3, 'name'.codeUnits),
      ...field(3, 'class'.codeUnits),
      ...field(4, field(1, [0x4d, 0xc3, 0xbc, 0x6e, 0x63, 0x68, 0x65, 0x6e])),
      ...field(4, field(1, 'city'.codeUnits)),
    ]);
    final layers = decodeMvt(Uint8List.fromList([...water, ...place]));
    expect(layers.keys, ['water', 'place']);
    final pond = layers['water']!.features.single;
    expect(pond.type, MvtGeometry.polygon);
    expect(pond.parts.single, const [
      Offset(10, 10),
      Offset(20, 10),
      Offset(20, 20),
      Offset(10, 20),
    ]);
    final city = layers['place']!.features.single;
    expect(city.type, MvtGeometry.point);
    expect(city.properties, {'name': 'München', 'class': 'city'});
    expect(city.parts.single.single, const Offset(100, 200));
  });

  test('a cut-off tile keeps what was read', () {
    expect(decodeMvt(Uint8List.fromList([0x1a, 0x40, 0x0a])), isEmpty);
  });

  test('the map places the world by Web Mercator', () {
    expect(mercator(0, 0), const Offset(0.5, 0.5));
    final london = mercator(51.5074, -0.1278);
    expect(london.dx, closeTo(0.49964, 1e-5));
    expect(london.dy, closeTo(0.33253, 1e-5));
  });

  test('crowded dots gather, counted, at their middle', () {
    final clusters = clusterPoints(const [
      Offset(0, 0),
      Offset(10, 0),
      Offset(200, 200),
      Offset(20, 0),
    ], 44);
    expect(clusters.length, 2);
    expect(clusters.first.members, [0, 1, 3]);
    expect(clusters.first.at, const Offset(10, 0));
    expect(clusters.last.members, [2]);
  });

  test('a face is cut with room around it, a pet with less', () {
    const box = (x: 0.4, y: 0.2, width: 0.1, height: 0.2);
    final face = faceSquare(box, 1.5, pet: false);
    expect(face.side, closeTo(0.32, 1e-9));
    expect(face.left, closeTo(0.675 - 0.16, 1e-9));
    expect(face.top, closeTo(0.3 - 0.16, 1e-9));
    expect(faceSquare(box, 1.5, pet: true).side, closeTo(0.22, 1e-9));
  });

  test('a group of duplicates keeps its largest unless told otherwise', () {
    expect(
      largestOf(const [
        (workId: 'small', width: 640, height: 480),
        (workId: 'big', width: 4000, height: 3000),
        (workId: 'mid', width: 1920, height: 1080),
      ]),
      'big',
    );
  });

  test('places gather into countries with their cities and regions', () {
    Place place(String id, String name, int level, [String? parent]) => Place(
      (b) => b
        ..tagId = id
        ..name = name
        ..level = level
        ..parentId = parent
        ..assetCount = 1,
    );
    final grouped = countriesOf([
      place('fr', 'France', 0),
      place('idf', 'Île-de-France', 1, 'fr'),
      place('paris', 'Paris', 2, 'idf'),
      place('jp', 'Japan', 0),
      place('kyoto', 'Kyoto', 2, 'jp'),
    ]);
    expect(grouped.map((c) => c.country.name), ['France', 'Japan']);
    expect(grouped.first.cities.single.city.name, 'Paris');
    expect(grouped.first.cities.single.region?.name, 'Île-de-France');
    expect(grouped.last.cities.single.region, isNull);
  });
}
