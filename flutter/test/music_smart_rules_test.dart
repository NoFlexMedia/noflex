// SPDX-License-Identifier: AGPL-3.0-only
//
// A smart playlist's rules, read back from what the server stored and sent
// as the editor holds them.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/ui/smart_playlist_editor.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

void main() {
  test('stored rules read back in the editor’s terms', () {
    final read = readStoredRules({
      'rules': {
        'mode': 'Any',
        'rules': [
          {
            'facet': 'Genre',
            'values': ['synth-pop', 'ambient'],
            'mode': 'Any',
          },
          {
            'facet': 'MinUserRating',
            'values': ['8'],
            'mode': 'Any',
          },
          {
            'facet': 'Resolution',
            'values': ['4k'],
            'mode': 'Any',
          },
          {
            'facet': 'Artist',
            'values': ['Kepler Drive'],
            'mode': 'None',
          },
        ],
        'groups': [],
      },
      'sort': 'DateAddedDesc',
      'limit': 50,
    });
    expect(read.match, GMatchMode.ANY);
    expect(read.sort, GSortOrder.DATE_ADDED_DESC);
    expect(read.limit, 50);
    // A facet music's editor doesn't offer is left out.
    expect(
      [for (final r in read.rules) r.facet],
      [GWorkFacet.GENRE, GWorkFacet.MIN_USER_RATING, GWorkFacet.ARTIST],
    );
    expect(read.rules.last.match, GMatchMode.NONE);
  });

  test('nothing stored starts with all of one rule to fill in', () {
    final read = readStoredRules(null);
    expect(read.rules, isEmpty);
    expect(read.match, GMatchMode.ALL);
  });

  test('only complete rules are sent; a favorite needs no value', () {
    final input = rulesInput(const [
      EditableRule(facet: GWorkFacet.GENRE),
      EditableRule(facet: GWorkFacet.FAVORITE),
      EditableRule(facet: GWorkFacet.YEARS, values: ['1990-1999']),
    ], GMatchMode.ALL);
    expect(
      [for (final r in input.rules!) r.facet],
      [GWorkFacet.FAVORITE, GWorkFacet.YEARS],
    );
    expect(input.rules!.last.Gvalues.toList(), ['1990-1999']);
  });
}
