// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:noflex/services/local_route.dart';
import 'package:noflex/services/tokens.dart';
import 'package:signals_flutter/signals_flutter.dart';

const _id = '0193f5b2-2f4e-7c3a-9d1e-5b6a7c8d9e0f';

/// Answers `serverInfo { id }` for each host in [ids], and nothing elsewhere.
MockClient _network(Map<String, String> ids, List<String> asked) =>
    MockClient((request) async {
      asked.add('${request.url.origin}${request.url.path}');
      final id = ids[request.url.origin];
      if (id == null) throw http.ClientException('unreachable', request.url);
      return http.Response(
        jsonEncode({
          'data': {
            'serverInfo': {'id': id},
          },
        }),
        200,
      );
    });

void main() {
  late TokenStore tokens;
  late Signal<int> changes;

  setUp(() {
    tokens = TokenStore()..origin.value = 'https://media.example';
    changes = signal(0);
  });

  test('media takes the first local URL that answers as the server', () async {
    final asked = <String>[];
    final route = LocalRoute(
      tokens,
      networkChanges: changes,
      client: _network({
        'http://192.168.1.5:28793': _id,
        'http://10.0.0.7:28793': _id,
        'http://172.17.0.2:28793': 'another-server',
      }, asked),
    );
    expect(
      route.media('/stream/a?token=t'),
      'https://media.example/stream/a?token=t',
    );

    await route.offer(_id, [
      'http://172.17.0.2:28793',
      'http://172.30.0.9:28793',
      'http://192.168.1.5:28793',
      'http://10.0.0.7:28793',
    ]);
    expect(route.base.value, 'http://192.168.1.5:28793');
    expect(
      route.media('/stream/a?token=t'),
      'http://192.168.1.5:28793/stream/a?token=t',
    );
    // An absolute URL is someone else's.
    expect(route.media('https://cdn.example/a'), 'https://cdn.example/a');
    expect(asked, everyElement(endsWith('/graphql')));
    route.dispose();
  });

  test(
    'a network where nothing answers as the server keeps the origin',
    () async {
      final route = LocalRoute(
        tokens,
        networkChanges: changes,
        client: _network({'http://192.168.1.5:28793': 'another-server'}, []),
      );
      await route.offer(_id, ['http://192.168.1.5:28793']);
      expect(route.base.value, isNull);
      route.dispose();
    },
  );

  test('another server forgets what this one offered', () async {
    final route = LocalRoute(
      tokens,
      networkChanges: changes,
      client: _network({'http://192.168.1.5:28793': _id}, []),
    );
    await route.offer(_id, ['http://192.168.1.5:28793']);
    expect(route.base.value, isNotNull);
    tokens.origin.value = 'https://elsewhere.example';
    await Future<void>.delayed(Duration.zero);
    expect(route.base.value, isNull);
    expect(route.media('/stream/a'), 'https://elsewhere.example/stream/a');
    route.dispose();
  });
}
