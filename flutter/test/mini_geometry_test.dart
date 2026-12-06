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
    const card = Size(320, 180);

    test('sits against its corner with no inset', () {
      expect(
        miniOrigin(const MiniPlace(MiniCorner.topLeft), card, area),
        const Offset(16, 16),
      );
      expect(
        miniOrigin(const MiniPlace(MiniCorner.bottomRight), card, area),
        const Offset(1084 - 320, 884 - 180),
      );
    });

    test('measures its inset from its corner\'s edges', () {
      expect(
        miniOrigin(
          const MiniPlace(MiniCorner.bottomRight, Offset(100, 50)),
          card,
          area,
        ),
        const Offset(1084 - 320 - 100, 884 - 180 - 50),
      );
    });

    test('stays inside a window that shrank under it', () {
      const small = Rect.fromLTRB(16, 16, 500, 400);
      expect(
        miniOrigin(
          const MiniPlace(MiniCorner.topLeft, Offset(600, 600)),
          card,
          small,
        ),
        const Offset(500 - 320, 400 - 180),
      );
    });
  });

  group('placeMini', () {
    const card = Size(320, 180);

    test('stays where it was let go', () {
      final place = placeMini(const Offset(400, 300), card, area);
      expect(place.corner, MiniCorner.topLeft);
      expect(miniOrigin(place, card, area), const Offset(240, 210));
    });

    test('is held by the nearest corner', () {
      final place = placeMini(const Offset(800, 600), card, area);
      expect(place.corner, MiniCorner.bottomRight);
      expect(place.inset, const Offset(1084 - 960, 884 - 690));
    });

    test('sits against an edge it was let go near', () {
      final place = placeMini(const Offset(180, 600), card, area);
      expect(place.inset.dx, 0);
      expect(miniOrigin(place, card, area).dx, 16);
    });

    test('is kept inside the area', () {
      final place = placeMini(const Offset(1080, 880), card, area);
      expect(place, const MiniPlace(MiniCorner.bottomRight));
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
