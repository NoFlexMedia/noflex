// SPDX-License-Identifier: AGPL-3.0-only
//
// What the music views say about a track: its format badge and Now
// playing's output line, the lyric line sung, and where a dragged queue row
// lands.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/music_format.dart';
import 'package:noflex/features/music/music_models.dart';
import 'package:noflex/features/music/ui/lyrics_view.dart';
import 'package:noflex/features/music/ui/queue_view.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

QueueEntry _entry(int id) =>
    QueueEntry(itemId: id, index: id, origin: GQueueOrigin.SOURCE);

void main() {
  group('format badge', () {
    test('hi-res lossless names its depth and rate', () {
      expect(
        formatBadge(codec: 'flac', sampleRate: 96000, bitDepth: 24),
        'FLAC 24/96',
      );
      expect(
        formatBadge(codec: 'alac', sampleRate: 88200, bitDepth: 24),
        'ALAC 24/88.2',
      );
    });

    test('CD quality needs no numbers', () {
      expect(
        formatBadge(codec: 'flac', sampleRate: 44100, bitDepth: 16),
        'FLAC',
      );
    });

    test('lossy audio names its bitrate', () {
      expect(formatBadge(codec: 'mp3', bitrateBps: 320000), 'MP3 320');
      expect(formatBadge(codec: 'OPUS', bitrateBps: 160000), 'Opus 160');
    });

    test('read from the server’s probe', () {
      expect(
        badgeFromProbe({
          'audio': [
            {'codec': 'flac', 'sample_rate': 96000, 'bit_depth': 24},
          ],
        }),
        'FLAC 24/96',
      );
      expect(badgeFromProbe({'audio': []}), isNull);
      expect(badgeFromProbe('nonsense'), isNull);
    });
  });

  group('output line', () {
    test('an encode says what it was made from', () {
      expect(
        outputLine(
          codec: 'OPUS',
          transcoded: true,
          sourceCodec: 'flac',
          sampleRate: 48000,
          bitrateBps: 160000,
        ),
        'Opus 160 · from FLAC',
      );
    });

    test('bit-perfect, a sweet fade and leveling each have their word', () {
      expect(
        outputLine(
          codec: 'FLAC',
          transcoded: false,
          sampleRate: 96000,
          bitDepth: 24,
          bitPerfect: true,
        ),
        'FLAC 24/96 · bit-perfect',
      );
      expect(
        outputLine(
          codec: 'FLAC',
          transcoded: false,
          sampleRate: 44100,
          bitDepth: 16,
          fading: true,
          gainDb: -4.24,
        ),
        'FLAC · Sweet fade · −4.2 dB',
      );
    });

    test('a gain too small to hear says nothing', () {
      expect(
        outputLine(codec: 'FLAC', transcoded: false, gainDb: 0.01),
        'FLAC',
      );
      expect(gainLabel(1.55), '+1.6 dB');
    });
  });

  test('the lyric sung is the last one started', () {
    final starts = [500, 5000, null, 10000];
    expect(lyricLineAt(starts, 0), -1);
    expect(lyricLineAt(starts, 4999), 0);
    expect(lyricLineAt(starts, 7000), 1);
    expect(lyricLineAt(starts, 60000), 3);
  });

  test('a dragged queue row lands after the row before it', () {
    final rows = [_entry(1), _entry(2), _entry(3), _entry(4)];
    // 4 to the top of the section: after whatever leads it.
    expect(afterItemFor(rows, 3, 0, lead: 99), 99);
    // 1 to the end, counted without itself.
    expect(afterItemFor(rows, 0, 3), 4);
    // 2 down one, between 3 and 4.
    expect(afterItemFor(rows, 1, 2), 3);
  });
}
