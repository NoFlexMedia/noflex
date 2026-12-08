// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/player/segments.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

const _minute = 60000;

// The same cases as sveltetv/src/lib/segments.test.ts, which the TypeScript
// original answers.
void main() {
  const film = [
    Span(GSegmentKind.INTRO, 0, _minute),
    Span(GSegmentKind.CREDITS, 100 * _minute, 102 * _minute),
    // A mid-credits scene, then the rest of the credits, then a scene.
    Span(GSegmentKind.CREDITS, 104 * _minute, 110 * _minute),
  ];

  test('offers to skip the segment playing, until its last moments', () {
    final offer = offerAt(film, 30000, 115 * _minute, hasNext: true);
    expect(offer?.next, isFalse);
    expect(offer?.label, 'Skip intro');
    expect(offerAt(film, _minute - 1000, 115 * _minute, hasNext: true), isNull);
    expect(offerAt(film, 2 * _minute, 115 * _minute, hasNext: true), isNull);
  });

  test('skips credits to the scene after them, even with an episode next', () {
    final first = offerAt(film, 101 * _minute, 115 * _minute, hasNext: true);
    expect((first?.next, first?.span), (false, film[1]));
    final rest = offerAt(film, 105 * _minute, 115 * _minute, hasNext: true);
    expect((rest?.next, rest?.span), (false, film[2]));
  });

  test('credits running to the end lead to the next episode or nothing', () {
    const episode = [
      Span(GSegmentKind.CREDITS, 40 * _minute, 42 * _minute - 2000),
    ];
    final next = offerAt(episode, 41 * _minute, 42 * _minute, hasNext: true);
    expect(next?.next, isTrue);
    final late = offerAt(
      episode,
      42 * _minute - 2500,
      42 * _minute,
      hasNext: true,
    );
    expect(late?.next, isTrue);
    expect(
      offerAt(episode, 41 * _minute, 42 * _minute, hasNext: false),
      isNull,
    );
  });

  group('skipAction', () {
    final intro = offerAt(film, 30000, 115 * _minute, hasNext: true);
    const autoIntro = SegmentSkip(intro: GSkipMode.AUTO);

    test('follows the viewer’s mode for the segment’s kind', () {
      expect(skipAction(intro, defaultSkip), SkipAction.ask);
      expect(skipAction(intro, autoIntro), SkipAction.auto);
      expect(
        skipAction(intro, const SegmentSkip(intro: GSkipMode.NEVER)),
        isNull,
      );
      expect(
        skipAction(intro, const SegmentSkip(credits: GSkipMode.NEVER)),
        SkipAction.ask,
      );
    });

    test('skips by itself once a playthrough, then offers the button', () {
      expect(
        skipAction(intro, autoIntro, skipped: (_) => true),
        SkipAction.ask,
      );
    });

    test('leaves Up Next to the credits that run to the end', () {
      const episode = [Span(GSegmentKind.CREDITS, 40 * _minute, 42 * _minute)];
      expect(
        skipAction(
          offerAt(episode, 41 * _minute, 42 * _minute, hasNext: true),
          const SegmentSkip(credits: GSkipMode.NEVER),
        ),
        SkipAction.ask,
      );
    });
  });
}
