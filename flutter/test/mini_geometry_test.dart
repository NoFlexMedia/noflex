// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:ui';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/player/mini_geometry.dart';

void main() {
  const area = Rect.fromLTRB(16, 16, 1084, 884);

  group('nearestCorner', () {
    test('settles in the quarter the card was let go in', () {
      expect(nearestCorner(const Offset(100, 100), area), MiniCorner.topLeft);
      expect(nearestCorner(const Offset(1000, 120), area), MiniCorner.topRight);
      expect(nearestCorner(const Offset(90, 800), area), MiniCorner.bottomLeft);
      expect(
        nearestCorner(const Offset(700, 500), area),
        MiniCorner.bottomRight,
      );
    });
  });

  group('miniOrigin', () {
    test('keeps the card inside the area, against its corner', () {
      const card = Size(320, 180);
      expect(miniOrigin(MiniCorner.topLeft, card, area), const Offset(16, 16));
      expect(
        miniOrigin(MiniCorner.bottomRight, card, area),
        const Offset(1084 - 320, 884 - 180),
      );
    });
  });

  group('clampMiniWidth', () {
    test('holds between the smallest card and the largest', () {
      const room = Size(1800, 1000);
      expect(clampMiniWidth(100, window: 2000, room: room), miniMinWidth);
      expect(clampMiniWidth(5000, window: 2000, room: room), miniMaxWidth);
    });

    test('takes no more than 60% of a narrower window', () {
      expect(
        clampMiniWidth(700, window: 1000, room: const Size(900, 800)),
        600,
      );
    });

    test('fits a short window by its height', () {
      expect(
        clampMiniWidth(700, window: 1400, room: const Size(1300, 270)),
        270 * miniAspect,
      );
    });

    test('shrinks below the smallest card when there is no room for it', () {
      expect(
        clampMiniWidth(300, window: 1000, room: const Size(200, 400)),
        200,
      );
    });
  });

  group('on a phone', () {
    const room = Size(380, 700);

    test('goes smaller than a desktop card and as wide as the room', () {
      expect(
        clampMiniWidth(100, window: 412, room: room, compact: true),
        miniCompactMinWidth,
      );
      expect(clampMiniWidth(600, window: 412, room: room, compact: true), 380);
    });

    test('starts a little over half the window', () {
      expect(miniStartWidth(window: 400, compact: true), closeTo(220, 1e-9));
      expect(miniStartWidth(window: 1400, compact: false), miniDefaultWidth);
    });
  });

  group('flungAway', () {
    test('past a side or the bottom', () {
      expect(flungAway(const Offset(10, 400), area), isTrue);
      expect(flungAway(const Offset(1090, 400), area), isTrue);
      expect(flungAway(const Offset(500, 890), area), isTrue);
    });

    test('not inside the area, nor off the top', () {
      expect(flungAway(const Offset(500, 400), area), isFalse);
      expect(flungAway(const Offset(500, 0), area), isFalse);
    });
  });
}
