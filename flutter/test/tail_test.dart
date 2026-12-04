// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/graphql/query.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/tokens.dart';

void main() {
  testWidgets('puts pushed entries ahead of the page, once each', (
    tester,
  ) async {
    final graphql = GraphqlService(TokenStore())..socketOpen.value = true;
    final pushes = StreamController<List<String>>();
    final asked = <String?>[];
    final tail = Tail<String>(
      graphql,
      subscribe: (after) {
        asked.add(after);
        return pushes.stream;
      },
      id: (entry) => entry,
      fallBack: () => fail('nothing to fall back from'),
      every: const Duration(seconds: 5),
    )..follow(() => '2');
    expect(asked, ['2']);

    pushes.add(['4', '3']);
    await tester.pump();
    pushes.add(['4']);
    await tester.pump();
    expect(tail.merged(['3', '2', '1']), ['4', '3', '2', '1']);

    await tester.pump(const Duration(minutes: 1));
    tail.stop();
    unawaited(pushes.close());
  });

  testWidgets('polls while nothing can be pushed, and catches up after', (
    tester,
  ) async {
    final graphql = GraphqlService(TokenStore());
    var pushes = StreamController<List<String>>();
    final asked = <String?>[];
    var fallBacks = 0;
    final tail = Tail<String>(
      graphql,
      subscribe: (after) {
        asked.add(after);
        return pushes.stream;
      },
      id: (entry) => entry,
      fallBack: () => fallBacks++,
      every: const Duration(seconds: 5),
    )..follow(() => '1');

    // The socket isn't up yet: the page is read on a timer.
    await tester.pump(const Duration(seconds: 5));
    expect(fallBacks, 1);

    // Up, the page is read once more, as the server may have restarted.
    graphql.socketOpen.value = true;
    await tester.pump();
    expect(fallBacks, 2);
    await tester.pump(const Duration(seconds: 30));
    expect(fallBacks, 2);

    pushes.add(['3', '2']);
    await tester.pump();

    // A subscription that ends polls until it's taken up again, from the
    // newest entry pushed.
    final ended = pushes;
    pushes = StreamController<List<String>>();
    unawaited(ended.close());
    await tester.pump(const Duration(seconds: 5));
    expect(fallBacks, 3);
    expect(asked, ['1', '3']);
    await tester.pump(const Duration(seconds: 30));
    expect(fallBacks, 3);

    tail.stop();
    unawaited(pushes.close());
  });
}
