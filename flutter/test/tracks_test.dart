// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/models/media_probe.dart';
import 'package:noflex/utils/tracks.dart';

// The same cases as sveltetv/src/lib/tracks.test.ts.
void main() {
  // A French release with the original English beside it: the dub is flagged default.
  const dubbed = [
    AudioProbe(
      index: 0,
      codec: 'eac3',
      channels: 6,
      language: 'fre',
      isDefault: true,
    ),
    AudioProbe(index: 1, codec: 'eac3', channels: 6, language: 'eng'),
  ];

  group('preferredAudio', () {
    test('falls back to the device’s language, whatever its region', () {
      expect(
        preferredAudio(dubbed, const PlaybackPrefs(), device: ['en-US', 'en']),
        1,
      );
    });

    test('puts the viewer’s own languages ahead of the device’s', () {
      expect(
        preferredAudio(
          dubbed,
          const PlaybackPrefs(audioLanguages: ['fr']),
          device: ['en-GB'],
        ),
        0,
      );
    });

    test('plays the file’s default when nobody speaks what it has', () {
      expect(
        preferredAudio(
          dubbed,
          const PlaybackPrefs(audioLanguages: ['ja']),
          device: ['de-DE'],
        ),
        0,
      );
    });
  });

  test('a subtitle names its language and keeps its own title', () {
    expect(subtitleLabel('fre', 'VFF', 0), 'French · VFF');
    expect(subtitleLabel('eng', 'English', 1), 'English');
    expect(subtitleLabel(null, 'Signs', 2), 'Signs');
    expect(subtitleLabel(null, null, 3), 'Track 4');
  });
}
