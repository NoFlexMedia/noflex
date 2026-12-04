// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/graphql/query.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/tokens.dart';

void main() {
  testWidgets('polls only while the socket is down', (tester) async {
    final graphql = GraphqlService(TokenStore());
    var asked = 0;
    var reachable = true;
    final live = LiveQuery<int>(
      graphql,
      feeds: const [],
      fetch: () async {
        asked++;
        if (!reachable) throw const ServerUnreachable();
        return asked;
      },
      every: (_) => const Duration(seconds: 5),
    );

    await tester.pump();
    expect((asked, live.data.value), (1, 1));
    await tester.pump(const Duration(seconds: 5));
    expect(asked, 2);

    graphql.socketOpen.value = true;
    await tester.pump(const Duration(seconds: 30));
    expect(asked, 2);

    // Losing it asks at once, which is what says the server's gone too.
    reachable = false;
    graphql.socketOpen.value = false;
    await tester.pump();
    expect(asked, 3);
    expect(live.error.value, isA<ServerUnreachable>());
    expect(live.data.value, 2);

    reachable = true;
    await tester.pump(const Duration(seconds: 5));
    expect(live.error.value, isNull);
    live.dispose();
  });
}
