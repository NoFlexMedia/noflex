// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter/material.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/shell/app_shell.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:signals_flutter/signals_flutter.dart';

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
        home: const ShellContent(tabRoot: Text('Settings')),
      ),
    );
  }

  testWidgets('swiping back closes a sheet over a page, not the page', (
    tester,
  ) async {
    await pumpShell(tester);
    getIt<NavService>().push<void>(const Text('page')).ignore();
    await tester.pumpAndSettle();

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

  testWidgets('swiping back closes a section before leaving Administration', (
    tester,
  ) async {
    final nav = getIt<NavService>()..tab.value = ShellTab.account;
    await pumpShell(tester);

    final sectionOpen = signal(true);
    nav
        .push<void>(
          SignalBuilder(
            builder: (_) => sectionOpen.value
                ? PopScope<void>(
                    canPop: false,
                    onPopInvokedWithResult: (didPop, _) {
                      if (!didPop) sectionOpen.value = false;
                    },
                    child: const Text('Section'),
                  )
                : const Text('Administration menu'),
          ),
          place: NavPlace.administration,
        )
        .ignore();
    await tester.pumpAndSettle();
    expect(find.text('Section'), findsOneWidget);

    await _swipeBack(tester);
    expect(find.text('Administration menu'), findsOneWidget);
    expect(nav.place.value, NavPlace.administration);

    await _swipeBack(tester);
    expect(find.text('Settings'), findsOneWidget);
    expect(nav.place.value, isNull);
    expect(nav.tab.value, ShellTab.account);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));
}
