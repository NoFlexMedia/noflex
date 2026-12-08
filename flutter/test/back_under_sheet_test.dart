// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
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

  Future<void> pumpShell(
    WidgetTester tester, {
    Widget tabRoot = const Text('Settings'),
  }) async {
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
        home: ShellContent(tabRoot: tabRoot),
      ),
    );
  }

  testWidgets('swiping back first reaches a PopScope on the tab root', (
    tester,
  ) async {
    final nav = getIt<NavService>()..tab.value = ShellTab.account;
    var backAttempts = 0;
    await pumpShell(
      tester,
      tabRoot: PopScope<void>(
        canPop: false,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) backAttempts++;
        },
        child: const Text('Settings'),
      ),
    );
    await tester.pumpAndSettle();

    await _swipeBack(tester);
    expect(backAttempts, 1);
    expect(nav.tab.value, ShellTab.account);

    nav.tab.value = ShellTab.home;
    await tester.pumpAndSettle();
    await _swipeBack(tester);
    expect(backAttempts, 2);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('swiping back goes to Home before handing Back to Android', (
    tester,
  ) async {
    tester.binding.handleAppLifecycleStateChanged(AppLifecycleState.resumed);
    bool? frameworkHandlesBack;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'SystemNavigator.setFrameworkHandlesBack') {
          frameworkHandlesBack = call.arguments as bool;
        }
        return null;
      },
    );
    final nav = getIt<NavService>()..tab.value = ShellTab.account;
    await pumpShell(tester);
    await tester.pumpAndSettle();
    expect(frameworkHandlesBack, isTrue);

    await _swipeBack(tester);
    expect(nav.tab.value, ShellTab.home);
    expect(frameworkHandlesBack, isFalse);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('swiping back closes a sheet over a page, not the page', (
    tester,
  ) async {
    final nav = getIt<NavService>()..tab.value = ShellTab.account;
    await pumpShell(tester);
    nav.push<void>(const Text('page')).ignore();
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
    expect(nav.tab.value, ShellTab.account);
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
