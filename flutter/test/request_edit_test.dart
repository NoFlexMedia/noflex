// SPDX-License-Identifier: AGPL-3.0-only
//
// What an administrator's change to a request sends: only what changed, as
// a field left out stays as it is on the server.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/admin/request_edit.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

void main() {
  const before = RequestDraft(
    quality: GRequestQuality.STANDARD,
    allSeasons: false,
    seasons: [1, 2],
    monitorFuture: true,
    target: 'plugin/main',
    options: {
      'profile': ['4'],
      'tags': ['1', '2'],
      'type': ['anime'],
    },
  );

  RequestDraft edit({
    GRequestQuality quality = GRequestQuality.STANDARD,
    bool allSeasons = false,
    List<int> seasons = const [2, 1],
    String target = 'plugin/main',
    String? profile = '4',
    List<String> tags = const ['2', '1'],
    String? type = 'anime',
  }) => RequestDraft(
    quality: quality,
    allSeasons: allSeasons,
    seasons: seasons,
    monitorFuture: true,
    target: target,
    options: {
      'profile': ?(profile == null ? null : [profile]),
      'tags': tags,
      'type': ?(type == null ? null : [type]),
    },
  );

  Map<String, List<String>> sent(GRequestOptionsInput? options) => {
    for (final option
        in options?.Gvalues ?? const <GAcquisitionOptionValueInput>[])
      option.key: option.Gvalues.toList(),
  };

  test('nothing changed sends nothing, whatever order tags were picked in', () {
    expect(edit().changesSince(before, series: true), isNull);
  });

  test('a new quality alone leaves the target out', () {
    final changes = edit(quality: GRequestQuality.UHD)
        .changesSince(before, series: true)!;
    expect(changes.quality, GRequestQuality.UHD);
    expect(changes.target, isNull);
    expect(changes.options, isNull);
    expect(changes.seasons, isNull);
  });

  test('all seasons is an empty list', () {
    final changes = edit(allSeasons: true).changesSince(before, series: true)!;
    expect(changes.seasons?.toList(), isEmpty);
  });

  test('seasons of a film are never sent', () {
    expect(edit(allSeasons: true).changesSince(before, series: false), isNull);
  });

  test('the routes deciding is a target of nulls', () {
    final changes = edit(
      target: '',
      profile: null,
      tags: const [],
    ).changesSince(before, series: true)!;
    expect(changes.target?.pluginId, isNull);
    expect(changes.target?.connectionId, isNull);
    expect(changes.target, isNotNull);
  });

  test('one option changed sends them all, keeping the rest', () {
    final changes = edit(profile: '7').changesSince(before, series: true)!;
    expect(sent(changes.options), {
      'profile': ['7'],
      'tags': ['2', '1'],
      'type': ['anime'],
    });
    expect(changes.target, isNull);
  });

  test('another connection names its plugin and connection', () {
    final changes = edit(target: 'other/uhd')
        .changesSince(before, series: true)!;
    expect(changes.target?.pluginId, 'other');
    expect(changes.target?.connectionId, 'uhd');
  });

  test('an option back to its default is left out of the options sent', () {
    final changes = edit(type: null).changesSince(before, series: true)!;
    expect(changes.options, isNotNull);
    expect(sent(changes.options), {
      'profile': ['4'],
      'tags': ['2', '1'],
    });
  });
}
