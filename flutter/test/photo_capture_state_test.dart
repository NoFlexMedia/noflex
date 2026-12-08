// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/capture_state.dart';
import 'package:noflex/features/photos/panorama_view.dart';
import 'package:noflex/features/photos/social/album_social.dart';

void main() {
  group('a motion photo', () {
    test('plays while held, once, and while toggled on, looping', () {
      final state = CaptureState()..reset(hasMotion: true);
      expect(state.playing.value, isFalse);
      state.hold();
      expect(state.playing.value, isTrue);
      expect(state.looping.value, isFalse);
      // Played through once while held, it stops at its end.
      state.ended();
      expect(state.playing.value, isFalse);
      state.toggleMotion();
      expect(state.playing.value, isTrue);
      expect(state.looping.value, isTrue);
      state.ended();
      expect(state.playing.value, isTrue);
      state.toggleMotion();
      expect(state.playing.value, isFalse);
    });

    test('without a clip, holding plays nothing', () {
      final state = CaptureState()..reset();
      state.hold();
      expect(state.playing.value, isFalse);
    });

    test('another photo starts still', () {
      final state = CaptureState()..reset(hasMotion: true);
      state.toggleMotion();
      state.reset(hasMotion: true);
      expect(state.motionOn.value, isFalse);
      expect(state.playing.value, isFalse);
    });
  });

  group('a burst', () {
    final burst = [
      for (final id in ['cover', 'b', 'c'])
        (workId: id, thumbUrl: '/t/$id', thumbhash: null, previewUrl: '/p/$id'),
    ];

    test('lists its frames, cover first, and Top Shot frames after', () {
      final strip = stripFramesOf(
        coverId: 'cover',
        burst: burst,
        frames: [
          (id: 'f1', url: '/f/1', mime: 'image/jpeg'),
          // An AVIF frame decodes through libmpv (utils/stills/).
          (id: 'f2', url: '/f/2', mime: 'image/avif'),
          // Nothing here reads a RAW frame, so it's left out.
          (id: 'f3', url: '/f/3', mime: 'image/x-adobe-dng'),
        ],
      );
      expect(strip.map((frame) => frame.key), ['cover', 'b', 'c', 'f1', 'f2']);
      expect(strip.first.cover, isTrue);
      expect(strip[1].label, 'Frame 2 of 3');
      expect(strip.last.pictureUrl, '/f/2');
      // Frames are their own files; the burst's pictures are the server's.
      expect(strip.last.isFile, isTrue);
      expect(strip[1].isFile, isFalse);
    });

    test('a lone photo with Top Shot frames leads with itself', () {
      final strip = stripFramesOf(
        coverId: 'only',
        burst: const [],
        frames: [(id: 'f1', url: '/f/1', mime: 'image/jpeg')],
      );
      expect(strip.map((frame) => frame.key), ['only', 'f1']);
      expect(strip.first.cover, isTrue);
      expect(
        stripFramesOf(coverId: 'only', burst: const [], frames: const []),
        isEmpty,
      );
    });

    test('picking a frame shows it, stops the clip, and the cover returns', () {
      final strip = stripFramesOf(
        coverId: 'cover',
        burst: burst,
        frames: const [],
      );
      final state = CaptureState()..reset(hasMotion: true);
      state.toggleMotion();
      state.pick(strip[2]);
      expect(state.picked.value, 'c');
      expect(state.playing.value, isFalse);
      state.hold();
      expect(state.playing.value, isFalse);
      state.pick(strip.first);
      expect(state.picked.value, isNull);
      state.toggleMotion();
      expect(state.playing.value, isTrue);
    });
  });

  test('likes read with you first', () {
    const people = [
      (id: 'a', name: 'Ana'),
      (id: 'me', name: 'Me'),
      (id: 'b', name: 'Ben'),
      (id: 'c', name: 'Cy'),
    ];
    expect(
      likedBy(
        const Likes(count: 1, liked: false, people: [(id: 'a', name: 'Ana')]),
        'me',
      ),
      'Ana',
    );
    expect(
      likedBy(Likes(count: 2, liked: true, people: people.sublist(0, 2)), 'me'),
      'you and Ana',
    );
    expect(
      likedBy(const Likes(count: 4, liked: true, people: people), 'me'),
      'you, Ana and 2 others',
    );
  });

  test('a sphere keeps its view on the picture', () {
    final span = SphereLook.spanOf(4);
    // A 4:1 picture wraps all the way round but covers 90° up and down.
    expect(span.$1, closeTo(2 * 3.141592653589793, 1e-9));
    final look = const SphereLook(pitch: 2, yaw: 9).settled(span);
    expect(look.yaw, 9);
    expect(look.pitch, lessThan(0.5));
    final narrow = const SphereLook(yaw: 3).settled(SphereLook.spanOf(1));
    expect(narrow.yaw, lessThan(3));
    expect(const SphereLook().zoomed(0).fov, SphereLook.minFov);
  });
}
