// SPDX-License-Identifier: AGPL-3.0-only
//
// A filtered Discover grid's heading names the filter, as the web's
// `discoverHeading` and the TV name it.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/discover/discover_filter.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

const _names = {
  FilterList.genres: {'18': 'Drama', '35': 'Comedy'},
  FilterList.services: {'8': 'Netflix', '9': 'Prime Video'},
  FilterList.networks: {'49': 'HBO'},
  FilterList.studios: {'2': 'Pixar'},
  FilterList.keywords: {'7': 'heist'},
};

String? _nameOf(FilterList list, String id) => _names[list]?[id];

String heading(
  Map<FilterList, List<String>> lists, {
  GWorkKind kind = GWorkKind.SERIES,
  double? minRating,
  String? language,
  String? Function(FilterList, String) nameOf = _nameOf,
}) => DiscoverFilter(
  kind: kind,
  lists: lists,
  minRating: minRating,
  language: language,
).heading(nameOf);

void main() {
  test('one condition alone is its own grid', () {
    expect(
      heading({
        FilterList.genres: ['18'],
      }),
      'Drama series',
    );
    expect(
      heading({
        FilterList.genres: ['18'],
      }, kind: GWorkKind.MOVIE),
      'Drama films',
    );
    expect(
      heading({
        FilterList.services: ['8'],
      }),
      'On Netflix',
    );
    expect(
      heading({
        FilterList.networks: ['49'],
      }),
      'HBO',
    );
    expect(
      heading({
        FilterList.studios: ['2'],
      }, kind: GWorkKind.MOVIE),
      'Pixar',
    );
    expect(
      heading({
        FilterList.keywords: ['7'],
      }),
      '“heist”',
    );
  });

  test('a single source leads what else narrows it', () {
    expect(
      heading({
        FilterList.services: ['8'],
      }, minRating: 7),
      'Netflix · Series',
    );
    expect(
      heading({
        FilterList.services: ['8'],
        FilterList.genres: ['18'],
      }),
      'Netflix · Drama series',
    );
    expect(
      heading({
        FilterList.services: ['8'],
        FilterList.genres: ['18', '35'],
      }),
      'Netflix · Series',
    );
    expect(
      heading({
        FilterList.networks: ['49'],
        FilterList.keywords: ['7'],
      }),
      'HBO · Series',
    );
    expect(
      heading({
        FilterList.studios: ['2'],
        FilterList.genres: ['35'],
      }, kind: GWorkKind.MOVIE),
      'Pixar · Comedy films',
    );
    expect(
      heading(
        {
          FilterList.services: ['8'],
        },
        kind: GWorkKind.MOVIE,
        minRating: 7,
        language: 'en',
      ),
      'Netflix · Films',
    );
  });

  test('without a single source, a single genre names it', () {
    expect(
      heading({
        FilterList.genres: ['18'],
      }, minRating: 7),
      'Drama series',
    );
    expect(
      heading({
        FilterList.services: ['8', '9'],
        FilterList.genres: ['18'],
      }),
      'Drama series',
    );
    expect(
      heading({
        FilterList.services: ['8'],
        FilterList.networks: ['49'],
      }),
      'Series',
    );
    expect(
      heading({
        FilterList.genres: ['18', '35'],
      }, kind: GWorkKind.MOVIE),
      'Films',
    );
    expect(heading({}, minRating: 7), 'Series');
    expect(heading({}, kind: GWorkKind.MOVIE), 'Films');
  });

  test("a film's networks don't count as a source", () {
    expect(
      heading(
        {
          FilterList.networks: ['49'],
          FilterList.services: ['8'],
        },
        kind: GWorkKind.MOVIE,
        minRating: 7,
      ),
      'Netflix · Films',
    );
  });

  test('a name not yet known holds its place', () {
    expect(
      heading(
        {
          FilterList.services: ['8'],
        },
        minRating: 7,
        nameOf: (_, _) => null,
      ),
      '…',
    );
    expect(
      heading(
        {
          FilterList.services: ['8'],
          FilterList.genres: ['18'],
        },
        nameOf: (list, id) =>
            list == FilterList.genres ? null : _nameOf(list, id),
      ),
      '…',
    );
  });
}
