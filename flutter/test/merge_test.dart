// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/utils/merge.dart';

WorkSummary work(
  String id, {
  String? tmdb,
  List<ExternalId>? ids,
  String kind = 'MOVIE',
  int? position,
  ServerRef? server,
}) => WorkSummary(
  id: id,
  kind: kind,
  libraryId: 'l',
  title: id,
  externalIds: ids ?? (tmdb == null ? const [] : [ExternalId('a', tmdb)]),
  userData: position == null ? null : WatchData(positionMs: position),
  server: server,
);

const elsewhere = ServerRef(
  id: 's',
  name: 'Other',
  origin: 'http://other',
  apiKey: 'k',
);

void main() {
  test(
    'one title on two servers becomes one entry, kept from the home server',
    () {
      final merged = mergeRanked([
        [work('home', tmdb: '1')],
        [work('remote', tmdb: '1', server: elsewhere)],
      ]);
      expect(merged.map((w) => w.id), ['home']);
    },
  );

  test('titles without provider IDs never merge', () {
    final merged = mergeRanked([
      [work('a')],
      [work('b', server: elsewhere)],
    ]);
    expect(merged, hasLength(2));
  });

  test('a title on both servers outranks one on either alone', () {
    final merged = mergeRanked([
      [work('solo', tmdb: '1'), work('shared', tmdb: '2')],
      [work('shared2', tmdb: '2', server: elsewhere)],
    ]);
    expect(merged.first.id, 'shared');
  });

  test('continue watching keeps whichever server is further along', () {
    final merged = mergeContinueWatching([
      [work('home', tmdb: '1', position: 100)],
      [work('remote', tmdb: '1', position: 900, server: elsewhere)],
    ]);
    expect(merged.single.id, 'remote');
  });

  test('any id the two share makes them one, whatever its namespace', () {
    final merged = mergeRanked([
      [
        work('home', ids: const [ExternalId('a', '1'), ExternalId('b', '9')]),
      ],
      [
        work(
          'remote',
          ids: const [ExternalId('c', '5'), ExternalId('b', '9')],
          server: elsewhere,
        ),
      ],
    ]);
    expect(merged.map((w) => w.id), ['home']);
  });

  test('a film and a series sharing an id stay apart', () {
    final merged = mergeRanked([
      [work('film', tmdb: '1')],
      [work('show', tmdb: '1', kind: 'SERIES', server: elsewhere)],
    ]);
    expect(merged, hasLength(2));
  });

  test('deduping keeps the first of titles sharing any id', () {
    final kept = dedupeByIds([
      work('provider', ids: const [ExternalId('a', '1')]),
      work('library', ids: const [ExternalId('b', '2'), ExternalId('a', '1')]),
      work('other', ids: const [ExternalId('a', '1')], kind: 'SERIES'),
    ], (w) => idKeys(w.kind, w.externalIds));
    expect(kept.map((w) => w.id), ['provider', 'other']);
  });
}
