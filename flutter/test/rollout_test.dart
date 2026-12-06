// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/widgets/rollout.dart';

double _opacity(WidgetTester tester, String label) => tester
    .widget<FadeTransition>(
      find.ancestor(
        of: find.text(label),
        matching: find.byType(FadeTransition),
      ),
    )
    .opacity
    .value;

// No app around it, whose routes fade too.
Widget _list(int count, {bool still = false, int? length}) => Directionality(
  textDirection: TextDirection.ltr,
  child: MediaQuery(
    data: MediaQueryData(disableAnimations: still),
    child: Rollout(
      length: length,
      child: Column(
        children: [
          for (var i = 0; i < count; i++)
            RolloutItem(index: i, child: Text('$i')),
        ],
      ),
    ),
  ),
);

void main() {
  testWidgets('items fade up one after another', (tester) async {
    await tester.pumpWidget(_list(4));
    await tester.pump(const Duration(milliseconds: 60));
    expect(_opacity(tester, '0'), greaterThan(0));
    expect(_opacity(tester, '3'), 0);

    await tester.pumpAndSettle();
    for (var i = 0; i < 4; i++) {
      expect(_opacity(tester, '$i'), 1);
    }
  });

  testWidgets('with animations off, items are simply there', (tester) async {
    await tester.pumpWidget(_list(4, still: true));
    for (var i = 0; i < 4; i++) {
      expect(_opacity(tester, '$i'), 1);
    }
    expect(tester.hasRunningAnimations, isFalse);
  });

  testWidgets('an item built after its turn shows at once', (tester) async {
    await tester.pumpWidget(_list(2));
    await tester.pump(const Duration(seconds: 2));

    // As a lazy list builds an item scrolled to: the list's rollout is over.
    await tester.pumpWidget(_list(3));
    expect(_opacity(tester, '2'), 1);
  });

  testWidgets('a page appended to a list rolls out on its own', (tester) async {
    await tester.pumpWidget(_list(2, length: 2));
    await tester.pump(const Duration(seconds: 2));

    await tester.pumpWidget(_list(4, length: 4));
    await tester.pump(const Duration(milliseconds: 16));
    expect(_opacity(tester, '1'), 1);
    expect(_opacity(tester, '2'), lessThan(1));
    // The page's first item goes first, not fourth.
    expect(_opacity(tester, '2'), greaterThan(_opacity(tester, '3')));
    await tester.pumpAndSettle();
  });
}
