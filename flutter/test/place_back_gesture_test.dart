// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/shell/app_shell.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/theme.dart';

void main() {
  late NavService nav;
  setUp(() => getIt.registerSingleton(nav = NavService()));
  tearDown(getIt.reset);

  for (final still in [false, true]) {
    testWidgets('iOS can swipe back from a replacement place (still: $still)', (
      tester,
    ) async {
      if (still) {
        tester.platformDispatcher.accessibilityFeaturesTestValue =
            const FakeAccessibilityFeatures(disableAnimations: true);
        addTearDown(
          tester.platformDispatcher.clearAccessibilityFeaturesTestValue,
        );
      }
      nav.tab.value = ShellTab.browse;
      await tester.pumpWidget(
        MaterialApp(
          navigatorKey: rootNavigatorKey,
          theme: buildNoFlexTheme().copyWith(platform: TargetPlatform.iOS),
          home: const ShellContent(tabRoot: Text('Browse')),
        ),
      );

      nav.open(NavPlace.collections, const Text('Collections'));
      await tester.pumpAndSettle();
      expect(find.text('Collections'), findsOneWidget);
      nav.open(NavPlace.watchRooms, const Text('Watch together'));
      await tester.pumpAndSettle();
      expect(nav.place.value, NavPlace.watchRooms);
      expect(find.text('Collections'), findsNothing);
      final route = ModalRoute.of(tester.element(find.text('Watch together')))!;
      final expectedDuration = still
          ? equals(Duration.zero)
          : isNot(Duration.zero);
      expect(route.transitionDuration, expectedDuration);
      expect(route.reverseTransitionDuration, expectedDuration);

      final size = tester.getSize(find.byType(ShellContent));
      Future<TestGesture> dragFromEdge(int steps) async {
        final drag = await tester.startGesture(Offset(1, size.height / 2));
        for (var i = 0; i < steps; i++) {
          await drag.moveBy(Offset(size.width / 8, 0));
          await tester.pump(const Duration(milliseconds: 16));
        }
        expect(contentNavigatorKey.currentState!.userGestureInProgress, isTrue);
        return drag;
      }

      final cancelled = await dragFromEdge(2);
      await cancelled.cancel();
      await tester.pumpAndSettle();
      expect(find.text('Watch together'), findsOneWidget);
      expect(nav.place.value, NavPlace.watchRooms);

      final committed = await dragFromEdge(6);
      await committed.up();
      await tester.pumpAndSettle();
      expect(find.text('Watch together'), findsNothing);
      expect(find.text('Collections'), findsNothing);
      expect(find.text('Browse'), findsOneWidget);
      expect(nav.place.value, isNull);
      expect(nav.tab.value, ShellTab.browse);
    });
  }
}
