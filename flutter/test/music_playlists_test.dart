// SPDX-License-Identifier: AGPL-3.0-only
//
// A playlist edit made again on what someone else has changed meanwhile:
// a move names where it goes by the entry it follows, so it lands in the
// same place on the newer list.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/ui/music_playlists.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

PlaylistEntry _entry(String id) =>
    (id: id, kind: GPlayTargetKind.WORK, track: null);

List<String> _ids(List<PlaylistEntry> entries) => [
  for (final entry in entries) entry.id,
];

void main() {
  final abcd = [
    for (final id in ['a', 'b', 'c', 'd']) _entry(id),
  ];

  test('a move puts the entry after the one it follows, or at the top', () {
    expect(_ids(movedAfter(abcd, 'd', 'a')), ['a', 'd', 'b', 'c']);
    expect(_ids(movedAfter(abcd, 'c', null)), ['c', 'a', 'b', 'd']);
  });

  test('made again on a newer list, it lands by the same neighbour', () {
    // Someone else put 'x' at the top and took 'b' out meanwhile.
    final newer = [
      for (final id in ['x', 'a', 'c', 'd']) _entry(id),
    ];
    expect(_ids(movedAfter(newer, 'd', 'a')), ['x', 'a', 'd', 'c']);
  });

  test('a move of an entry someone removed changes nothing', () {
    final newer = [
      for (final id in ['a', 'c']) _entry(id),
    ];
    expect(_ids(movedAfter(newer, 'b', 'c')), ['a', 'c']);
  });

  test('a neighbour gone from the newer list puts it at the end', () {
    final newer = [
      for (final id in ['b', 'c', 'd']) _entry(id),
    ];
    expect(_ids(movedAfter(newer, 'b', 'a')), ['c', 'd', 'b']);
  });

  test('a shared playlist says whose it is', () {
    expect(whose('Ana'), 'Ana’s');
  });
}
