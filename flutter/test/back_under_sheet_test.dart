// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/services/nav_service.dart';

/// Android's predictive back gesture, as the engine sends it.
Future<void> _swipeBack(WidgetTester tester) async {
  Future<void> send(String method, [Object? args]) =>
      tester.binding.defaultBinaryMessenger.handlePlatformMessage(
        'flutter/backgesture',
        const StandardMethodCodec().encodeMethodCall(MethodCall(method, args)),
        (_) {},
      );
  await send('startBackGesture', {
    'touchOffset': [0.0, 300.0],
    'progress': 0.0,
    'swipeEdge': 0,
  });
  await tester.pump();
  await send('commitBackGesture');
  await tester.pumpAndSettle();
}

void main() {
  setUp(() => getIt.registerSingleton(NavService()));
  tearDown(getIt.reset);

  Future<void> pumpShell(WidgetTester tester) async {
    await tester.pumpWidget(
      MaterialApp(
        navigatorKey: rootNavigatorKey,
        theme: ThemeData(
          pageTransitionsTheme: const PageTransitionsTheme(
            builders: {
              TargetPlatform.android: PredictiveBackPageTransitionsBuilder(),
            },
          ),
        ),
        home: NavigatorPopHandler(
          onPopWithResult: (_) => contentNavigatorKey.currentState!.pop(),
          child: Navigator(
            key: contentNavigatorKey,
            onGenerateRoute: (_) =>
                MaterialPageRoute<void>(builder: (_) => const Text('tab')),
          ),
        ),
      ),
    );
    getIt<NavService>().push<void>(const Text('page'));
    await tester.pumpAndSettle();
  }

  testWidgets('swiping back closes a sheet over a page, not the page', (
    tester,
  ) async {
    await pumpShell(tester);
    showModalBottomSheet<void>(
      context: rootNavigatorKey.currentContext!,
      useRootNavigator: true,
      builder: (_) => const Text('sheet'),
    );
    await tester.pumpAndSettle();

    await _swipeBack(tester);
    expect(find.text('sheet'), findsNothing);
    expect(find.text('page'), findsOneWidget);

    await _swipeBack(tester);
    expect(find.text('page'), findsNothing);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));
}
