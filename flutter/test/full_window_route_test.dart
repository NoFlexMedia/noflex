// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/services/nav_service.dart';

/// The black over the page beneath, and how much of the player shows.
(double, double) _lights(WidgetTester tester) {
  final layers = tester
      .widgetList<Opacity>(
        find.descendant(
          of: find.byType(Stack).last,
          matching: find.byType(Opacity),
        ),
      )
      .toList();
  return (layers[0].opacity, layers[1].opacity);
}

void main() {
  Future<FullWindowRoute<void>> play(WidgetTester tester) async {
    await tester.pumpWidget(
      MaterialApp(home: const Scaffold(body: Text('page'))),
    );
    final route = FullWindowRoute<void>(
      const ColoredBox(color: Colors.black, child: Text('player')),
      theater: true,
    );
    tester.state<NavigatorState>(find.byType(Navigator)).push(route);
    await tester.pump();
    return route;
  }

  testWidgets('the lights go down before the player comes up', (tester) async {
    await play(tester);

    await tester.pump(const Duration(milliseconds: 300));
    final (dimming, early) = _lights(tester);
    expect(dimming, inExclusiveRange(0, 1));
    expect(early, 0);
    expect(find.text('page'), findsOneWidget);

    await tester.pump(const Duration(milliseconds: 300));
    final (dark, showing) = _lights(tester);
    expect(dark, greaterThan(dimming));
    expect(showing, inExclusiveRange(0, 1));

    await tester.pumpAndSettle();
    expect(_lights(tester).$2, 1);
  });

  testWidgets('the player goes to black before the page comes back', (
    tester,
  ) async {
    final route = await play(tester);
    await tester.pumpAndSettle();

    var dark = false;
    route.lightsUp().whenComplete(() => dark = true);
    await tester.pump();
    await tester.pump(const Duration(milliseconds: 120));
    final (_, fading) = _lights(tester);
    expect(fading, inExclusiveRange(0, 1));
    expect(dark, isFalse);

    await tester.pump(const Duration(milliseconds: 200));
    expect(dark, isTrue);
    final (black, gone) = _lights(tester);
    expect(gone, 0);
    expect(black, inExclusiveRange(0, 1));

    await tester.pumpAndSettle();
    expect(find.text('player'), findsNothing);
  });

  testWidgets('with animations off, playing and leaving are cuts', (
    tester,
  ) async {
    tester.platformDispatcher.accessibilityFeaturesTestValue =
        const FakeAccessibilityFeatures(disableAnimations: true);
    addTearDown(tester.platformDispatcher.clearAccessibilityFeaturesTestValue);

    final route = await play(tester);
    expect(_lights(tester).$2, 1);

    var dark = false;
    route.lightsUp().whenComplete(() => dark = true);
    await tester.pump();
    expect(dark, isTrue);
    expect(find.text('player'), findsNothing);
  });
}
