// SPDX-License-Identifier: AGPL-3.0-only
//
// The mix builder: picks toggle in and out in the order made, the station
// it plays is the server's MIX of exactly those, and it's named as the
// server names it.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/ui/mix_builder.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/models/work.dart';

WorkSummary _work(String id, String kind) =>
    WorkSummary(id: id, kind: kind, libraryId: 'l', title: 'Name $id');

void main() {
  setUp(() {
    mixSeeds.value = const [];
    mixNarrow.value = null;
  });

  test('a pick toggles in and out, keeping the order picked', () {
    toggleSeed(_work('a', 'ARTIST'));
    toggleSeed(_work('b', 'ALBUM'));
    toggleSeed(_work('c', 'TRACK'));
    toggleSeed(_work('b', 'ALBUM'));
    expect([for (final seed in mixSeeds.value) seed.id], ['a', 'c']);
  });

  test('it plays the server’s mix of exactly its seeds', () {
    final source = mixSource([_work('a', 'ARTIST'), _work('c', 'TRACK')]);
    expect(source.radio?.kind, GRadioKind.MIX);
    expect(source.radio?.seeds?.toList(), ['a', 'c']);
    expect(source.radio?.value, isNull, reason: 'kept to nothing');
    expect(source.radio?.seed, isNull);
  });

  test('kept to a mood or decade, it says so as the server reads it', () {
    final seeds = [_work('a', 'ARTIST')];
    final mood = mixSource(
      seeds,
      narrow: (facet: 'mood', value: 'chill', label: 'Chill'),
    );
    expect(mood.radio?.value, 'mood:chill');
    final decade = mixSource(
      seeds,
      narrow: (facet: 'decade', value: '1990', label: '1990s'),
    );
    expect(decade.radio?.value, 'decade:1990');
  });

  test('it’s named by its first three, and more past them', () {
    expect(mixTitle(const []), 'Mix');
    expect(mixTitle([_work('a', 'ARTIST')]), 'Name a');
    expect(
      mixTitle([
        for (final id in ['a', 'b', 'c']) _work(id, 'ALBUM'),
      ]),
      'Name a, Name b, Name c',
    );
    expect(
      mixTitle([
        for (final id in ['a', 'b', 'c', 'd']) _work(id, 'ALBUM'),
      ]),
      'Name a, Name b, Name c and more',
    );
  });
}
