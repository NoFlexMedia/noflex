// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's keyboard keys: what each does, and that typing, a focused button
// and a sheet over the page keep theirs.

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/features/music/ui/music_keys.dart';

void main() {
  test('Shift steers tracks and volume anywhere; Now playing adds its own', () {
    expect(
      musicKeyAction(LogicalKeyboardKey.space, shift: false),
      MusicKeyAction.toggle,
    );
    expect(
      musicKeyAction(LogicalKeyboardKey.arrowRight, shift: true),
      MusicKeyAction.next,
    );
    expect(
      musicKeyAction(LogicalKeyboardKey.arrowDown, shift: true),
      MusicKeyAction.volumeDown,
    );
    expect(musicKeyAction(LogicalKeyboardKey.arrowRight, shift: false), isNull);
    expect(musicKeyAction(LogicalKeyboardKey.keyK, shift: false), isNull);
    expect(
      musicKeyAction(
        LogicalKeyboardKey.arrowRight,
        shift: false,
        nowPlaying: true,
      ),
      MusicKeyAction.forward,
    );
    expect(
      musicKeyAction(LogicalKeyboardKey.escape, shift: false, nowPlaying: true),
      MusicKeyAction.close,
    );
  });

  Future<List<MusicKeyAction>> pumpKeys(
    WidgetTester tester,
    Widget child,
  ) async {
    final seen = <MusicKeyAction>[];
    await tester.pumpWidget(
      MaterialApp(
        home: MusicKeys(
          loaded: () => true,
          onAction: (action, _) => seen.add(action),
          child: Scaffold(body: child),
        ),
      ),
    );
    return seen;
  }

  testWidgets('Space plays or pauses from the page', (tester) async {
    final seen = await pumpKeys(tester, const SizedBox());
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    expect(seen, [MusicKeyAction.toggle]);
  });

  testWidgets('typing in a field keeps its keys', (tester) async {
    final seen = await pumpKeys(tester, const TextField(autofocus: true));
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    await tester.sendKeyDownEvent(LogicalKeyboardKey.shift);
    await tester.sendKeyEvent(LogicalKeyboardKey.arrowRight);
    await tester.sendKeyUpEvent(LogicalKeyboardKey.shift);
    expect(seen, isEmpty);
  });

  testWidgets('Space presses a focused button rather than the music', (
    tester,
  ) async {
    var pressed = 0;
    final seen = await pumpKeys(
      tester,
      TextButton(
        autofocus: true,
        onPressed: () => pressed++,
        child: const Text('Go'),
      ),
    );
    await tester.pump();
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    await tester.pump();
    expect(seen, isEmpty);
    expect(pressed, 1);
  });

  testWidgets('a sheet over the page has the keys', (tester) async {
    final seen = await pumpKeys(
      tester,
      Builder(
        builder: (context) => TextButton(
          onPressed: () => showModalBottomSheet<void>(
            context: context,
            builder: (_) => const SizedBox(height: 100),
          ),
          child: const Text('Open'),
        ),
      ),
    );
    await tester.tap(find.text('Open'));
    await tester.pumpAndSettle();
    await tester.sendKeyEvent(LogicalKeyboardKey.space);
    expect(seen, isEmpty);
  });
}
