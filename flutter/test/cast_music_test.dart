// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's queue as a Cast device takes it: the LOAD with queueData, each
// item's metadata and customData, and what's inserted as the server adds.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/cast/cast_music.dart';
import 'package:noflex/features/music/music_models.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/models/work.dart';

QueueEntry _entry(int itemId, {bool visible = true, bool hidden = false}) =>
    QueueEntry(
      itemId: itemId,
      index: itemId,
      origin: GQueueOrigin.SOURCE,
      hidden: hidden,
      track: visible
          ? MusicTrack(
              work: WorkSummary(
                id: 't$itemId',
                kind: 'TRACK',
                libraryId: 'l',
                title: 'Song $itemId',
                indexNumber: itemId,
                parentIndex: 1,
              ),
              artistCredit: 'Aurora Lane',
            )
          : null,
    );

CastTrack _cast(int itemId, {double? gainDb}) => CastTrack(
  entry: _entry(itemId),
  url: 'http://server/audio/$itemId.flac',
  contentType: 'audio/flac',
  durationMs: 200000,
  album: 'Vol. 1',
  cover: 'http://server/cover.jpg',
  progress: const {'url': 'http://server/graphql', 'token': 'grant'},
  gainDb: gainDb,
);

void main() {
  test('a queue loads as CAF queueData, each item a music track', () {
    final load = castQueueLoad(
      [_cast(1, gainDb: -4.2), _cast(2)],
      queueId: 'q',
      title: 'Vol. 1',
      startIndex: 1,
      positionMs: 30000,
      repeat: GRepeatMode.ALL,
    );
    expect(load['type'], 'LOAD');
    expect(load['currentTime'], 30);
    final queue = load['queueData']! as Map;
    expect(queue['startIndex'], 1);
    expect(queue['repeatMode'], 'REPEAT_ALL');
    final items = queue['items']! as List;
    final media = (items.first as Map)['media'] as Map;
    final metadata = media['metadata'] as Map;
    expect(metadata['metadataType'], 3);
    expect(metadata['artist'], 'Aurora Lane');
    expect(metadata['albumName'], 'Vol. 1');
    expect((metadata['images'] as List).first, {
      'url': 'http://server/cover.jpg',
    });
    final custom = media['customData'] as Map;
    expect(custom['music'], isTrue);
    expect(custom['itemId'], 1);
    expect(custom['gainDb'], -4.2);
    expect(custom['durationMs'], 200000);
    expect(custom['progress'], {
      'url': 'http://server/graphql',
      'token': 'grant',
    });
    // The second item carries no leveling key at all.
    final second = ((items[1] as Map)['media'] as Map)['customData'] as Map;
    expect(second.containsKey('gainDb'), isFalse);
    // The LOAD's own media is the item it starts on.
    expect(((load['media']! as Map)['customData'] as Map)['itemId'], 2);
  });

  test('a track carries its boost, equalizer and the sweet fade into it', () {
    final track =
        CastTrack(
          entry: _entry(2),
          url: 'http://server/audio/2.flac',
          contentType: 'audio/flac',
          durationMs: 200000,
          gainDb: 3.5,
          peakDb: -1.2,
          eq: const {
            'enabled': true,
            'preampDb': -2.0,
            'gains': [3, 0, 0, 0, 0, 0, 0, 0, 0, 1],
          },
        ).withTransition(
          castTransition(
            after: 1,
            outgoingEndMs: 198000,
            fadeOutStartMs: 190000,
            incomingStartMs: 400,
            fadeInMs: 0,
            overlapMs: 6000,
          ),
        );
    final custom = (castQueueItem(track)['media']! as Map)['customData'] as Map;
    expect(custom['gainDb'], 3.5);
    expect(custom['peakDb'], -1.2);
    expect((custom['eq'] as Map)['enabled'], isTrue);
    // The receiver checks the plan starts at the item before this one.
    expect(custom['transition'], {
      'after': 1,
      'mode': 'SWEET',
      'outgoingEndMs': 198000,
      'fadeOutStartMs': 190000,
      'incomingStartMs': 400,
      'fadeInMs': 0,
      'overlapMs': 6000,
    });
    // Without a plan the key is left out, and the join is plain.
    final plain =
        (castQueueItem(_cast(3))['media']! as Map)['customData'] as Map;
    expect(plain.containsKey('transition'), isFalse);
  });

  test('what the server added after the device’s last item is inserted', () {
    final window = [for (var i = 1; i <= 6; i++) _entry(i, visible: i != 5)];
    expect(
      [
        for (final e in entriesToInsert([1, 2, 3], window)) e.itemId,
      ],
      [4, 6],
    );
    expect(entriesToInsert([1, 2, 3, 4, 5, 6], window), isEmpty);
    // The device's last item left the window: nothing is guessed.
    expect(entriesToInsert([9], window), isEmpty);
  });

  test('hidden tracks stay off the device unless one is playing', () {
    final items = [
      for (var i = 1; i <= 6; i++)
        _entry(i, visible: i != 5, hidden: i == 2 || i == 4),
    ];
    List<int> ids(List<QueueEntry> list) => [for (final e in list) e.itemId];
    expect(ids(castWindow(items, items[0])), [1, 3, 6]);
    // The listener is on a hidden track: it plays, the rest pass over hidden.
    expect(ids(castWindow(items, items[1])), [2, 3, 6]);
    expect(ids(entriesToInsert([1, 3], items)), [6]);
  });

  test('the item playing is read from the status’ customData', () {
    expect(
      castCurrentItem({
        'media': {
          'customData': {'itemId': 7},
        },
      }),
      7,
    );
    expect(castCurrentItem({'playerState': 'IDLE'}), isNull);
  });
}
