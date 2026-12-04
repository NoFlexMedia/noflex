// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/admin/scan_follower.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/scan_status_fields.data.gql.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/tokens.dart';

GScanStatusFieldsData _scan(GScanState state, String startedAt) =>
    GScanStatusFieldsData(
      (b) => b
        ..state = state
        ..startedAt = startedAt
        ..finishedAt = state == GScanState.RUNNING ? null : '$startedAt+',
    );

void main() {
  late GraphqlService graphql;

  setUp(() {
    final tokens = TokenStore()..origin.value = 'http://127.0.0.1:9';
    // Following asks the server, which is away; only what's recorded counts.
    graphql = GraphqlService(
      tokens,
      httpClient: MockClient((_) async => http.Response('', 503)),
    );
    getIt.registerSingleton(graphql);
  });
  tearDown(() {
    graphql.reset();
    return getIt.reset();
  });

  test('a scan ends once, and not on the last run’s result', () {
    final finished = <GScanState>[];
    final scans = ScanFollower((_, scan) => finished.add(scan.state));
    addTearDown(scans.dispose);

    scans.record(
      'films',
      _scan(GScanState.RUNNING, '2026-12-03T10:00:00Z'),
      started: true,
    );
    expect(scans.running.value, isTrue);

    // Read just before this scan started.
    scans.record('films', _scan(GScanState.COMPLETED, '2026-12-03T09:00:00Z'));
    expect(finished, isEmpty);
    expect(scans.running.value, isTrue);

    final done = _scan(GScanState.CANCELLED, '2026-12-03T10:00:00Z');
    scans
      ..record('films', done)
      // The same again, as the next push of every library carries it.
      ..record('films', done.rebuild((b) => b));
    expect(finished, [GScanState.CANCELLED]);
    expect(scans.running.value, isFalse);
  });

  test('starting one that’s already done says so', () {
    final finished = <String>[];
    final scans = ScanFollower((id, _) => finished.add(id));
    addTearDown(scans.dispose);

    scans.record(
      'shows',
      _scan(GScanState.COMPLETED, '2026-12-03T10:00:00Z'),
      started: true,
    );
    expect(finished, ['shows']);
  });
}
