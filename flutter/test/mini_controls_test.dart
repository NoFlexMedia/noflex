// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/player/mini_geometry.dart';
import 'package:noflex/features/player/mini_player.dart';
import 'package:noflex/features/player/playback_service.dart';
import 'package:noflex/features/player/player_controller.dart';
import 'package:noflex/services/pip_service.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

class _Player implements PlayerController {
  @override
  Null get video => null;
  @override
  final surfaceHandle = signal<int?>(null);
  @override
  final videoSize = signal<Size?>(null);
  @override
  final waiting = signal(false);
  @override
  final error = signal('');
  @override
  final playing = signal(false);
  @override
  final isGuest = computed(() => false);
  @override
  void toggle() => playing.value = !playing.value;
  @override
  Future<void> close() async {}
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

class _Playback implements PlaybackService {
  @override
  final player = signal<PlayerController?>(_Player());
  @override
  final current = signal<ActivePlayback?>(null);
  @override
  final minimized = signal(true);
  @override
  final miniPlace = signal(const MiniPlace(MiniCorner.bottomRight));
  @override
  final miniWidth = signal(miniDefaultWidth);
  @override
  final miniCompactWidth = signal<double?>(null);
  @override
  void expand() => minimized.value = false;
  @override
  dynamic noSuchMethod(Invocation invocation) => super.noSuchMethod(invocation);
}

void main() {
  testWidgets(
    'outside taps and scrolling dismiss mini controls without consuming input',
    (tester) async {
      getIt.registerSingleton<PlaybackService>(_Playback());
      getIt.registerSingleton(PipService());
      addTearDown(getIt.reset);
      final scroll = ScrollController();
      addTearDown(scroll.dispose);
      var taps = 0;
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: ScrollNotificationObserver(
              child: Stack(
                children: [
                  ListView(
                    controller: scroll,
                    children: [
                      Align(
                        alignment: Alignment.topLeft,
                        child: TextButton(
                          onPressed: () => taps++,
                          child: const Text('Outside'),
                        ),
                      ),
                      const SizedBox(height: 1800),
                    ],
                  ),
                  const Positioned.fill(child: MiniPlayer()),
                ],
              ),
            ),
          ),
        ),
      );
      final expand = find.byIcon(PhosphorIconsRegular.cornersOut);
      double opacity() => tester
          .element(expand)
          .findAncestorWidgetOfExactType<AnimatedOpacity>()!
          .opacity;
      Future<void> reveal() async {
        await tester.tapAt(tester.getCenter(expand));
        await tester.pump(const Duration(milliseconds: 350));
        await tester.pumpAndSettle();
        expect(opacity(), 1);
      }

      await reveal();
      final tap = await tester.startGesture(
        tester.getCenter(find.text('Outside')),
      );
      await tester.pump();
      expect(opacity(), 0);
      await tap.up();
      await tester.pump();
      expect(taps, 1);

      await reveal();
      await tester.sendEventToBinding(
        const PointerScrollEvent(
          position: Offset(80, 110),
          scrollDelta: Offset(0, 120),
          kind: PointerDeviceKind.mouse,
        ),
      );
      await tester.pumpAndSettle();
      expect(scroll.offset, greaterThan(0));
      expect(opacity(), 0);

      await reveal();
      await tester.tapAt(tester.getCenter(expand));
      await tester.pumpAndSettle();
      expect(expand, findsNothing);
      await tester.pumpWidget(const SizedBox.shrink());
    },
  );
}
