// SPDX-License-Identifier: AGPL-3.0-only
//
// A page pushed onto the shell's content sits above the bars docked under it,
// and the keyboard rises over those bars first: the page's own Scaffold must
// end right at the keyboard, not the bars' height above it.

import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/shell/app_shell.dart';
import 'package:noflex/services/nav_service.dart';

const _window = Size(412, 915);
const _bars = 150.0;
const _keyboard = 340.0;

void main() {
  late NavService nav;
  setUp(() => getIt.registerSingleton(nav = NavService()));
  tearDown(getIt.reset);

  Future<void> pumpShell(WidgetTester tester) async {
    tester.view
      ..devicePixelRatio = 1
      ..physicalSize = _window;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      MaterialApp(
        navigatorKey: rootNavigatorKey,
        // The shell's frame on a phone: the bars docked under the content,
        // left where they are as the keyboard covers them.
        home: const Scaffold(
          resizeToAvoidBottomInset: false,
          bottomNavigationBar: SizedBox(height: _bars),
          body: ShellContent(tabRoot: Text('Home')),
        ),
      ),
    );
  }

  testWidgets('a pushed page with a field ends right above the keyboard', (
    tester,
  ) async {
    await pumpShell(tester);
    unawaited(
      nav.push<void>(
        Scaffold(
          appBar: AppBar(title: const Text('Editor')),
          body: const Column(
            children: [
              TextField(),
              Spacer(),
              Text('Last row', key: ValueKey('foot')),
            ],
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    final foot = find.byKey(const ValueKey('foot'));
    expect(tester.getBottomLeft(foot).dy, _window.height - _bars);

    await tester.showKeyboard(find.byType(TextField));
    tester.view.viewInsets = const FakeViewPadding(bottom: _keyboard);
    await tester.pumpAndSettle();
    expect(tester.getBottomLeft(foot).dy, _window.height - _keyboard);

    // A keyboard shorter than the bars leaves the page as it was.
    tester.view.viewInsets = const FakeViewPadding(bottom: _bars - 40);
    await tester.pumpAndSettle();
    expect(tester.getBottomLeft(foot).dy, _window.height - _bars);
  });
}
