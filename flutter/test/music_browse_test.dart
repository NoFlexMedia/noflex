// SPDX-License-Identifier: AGPL-3.0-only
//
// Browse's lists and stations, as `lib/ts/music/browse.ts` makes them for
// the web and the TV.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/ui/music_browse.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

void main() {
  final facets = [
    (
      facet: GWorkFacet.GENRE,
      values: [
        (value: 'jazz', label: 'Jazz', count: 3),
        (value: 'ambient', label: 'Ambient', count: 9),
        (value: 'blues', label: 'Blues', count: 3),
      ],
    ),
    (
      facet: GWorkFacet.YEARS,
      values: [
        (value: '1970-1979', label: '1970–1979', count: 2),
        (value: '2010-2019', label: '2010–2019', count: 5),
        (value: 'unknown', label: '?', count: 1),
      ],
    ),
  ];

  test('values list most common first, then by name', () {
    expect(
      [for (final value in browseValues(facets, BrowseKey.genre)) value.value],
      ['ambient', 'blues', 'jazz'],
    );
  });

  test('decades read as such, newest first', () {
    final decades = browseValues(facets, BrowseKey.decade);
    expect([for (final value in decades) value.label], ['2010s', '1970s']);
    expect(decades.first.value, '2010-2019');
  });

  test('a facet with nothing in it lists nothing', () {
    expect(browseValues(facets, BrowseKey.mood), isEmpty);
  });

  test('a decade’s station starts at its first year', () {
    final radio = browseRadio(BrowseKey.decade, '1990-1999').radio!;
    expect(radio.kind, GRadioKind.DECADE);
    expect(radio.value, '1990');
    expect(browseRadio(BrowseKey.mood, 'calm').radio!.value, 'calm');
  });

  test('a value’s albums are the works carrying it', () {
    final rule = browseRules(BrowseKey.style, 'shoegaze').rules!.single;
    expect(rule.facet, GWorkFacet.STYLE);
    expect(rule.Gvalues, ['shoegaze']);
  });
}
