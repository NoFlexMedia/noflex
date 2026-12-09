// SPDX-License-Identifier: AGPL-3.0-only
//
// Music on a Cast device, as `cast/AGENTS.md`'s Music contract has it: a
// window of the server's queue loaded as a CAF queue, each item a
// `MusicTrackMediaMetadata` with its own `customData` (`music: true`, the
// track's progress grant, its length, what's delivered, and the leveling
// gain chosen here). Pure, so the tests hold the messages.

import '../../graphql/__generated__/schema.schema.gql.dart';
import '../music/music_models.dart';

/// How many of the queue's items the device holds ahead at once; more are
/// inserted as it plays on.
const castQueueWindow = 10;

/// The containers and codecs a Cast device plays from a progressive file,
/// best first.
List<GAudioFormatSupport> get castAudioFormats => [
  GAudioFormatSupport(
    (b) => b
      ..container = GAudioContainer.FLAC
      ..codecs.add(GAudioCodec.FLAC),
  ),
  GAudioFormatSupport(
    (b) => b
      ..container = GAudioContainer.MP3
      ..codecs.add(GAudioCodec.MP3),
  ),
  GAudioFormatSupport(
    (b) => b
      ..container = GAudioContainer.M4A
      ..codecs.add(GAudioCodec.AAC),
  ),
  GAudioFormatSupport(
    (b) => b
      ..container = GAudioContainer.OGG
      ..codecs.addAll([GAudioCodec.OPUS, GAudioCodec.VORBIS]),
  ),
  GAudioFormatSupport(
    (b) => b
      ..container = GAudioContainer.WAV
      ..codecs.add(GAudioCodec.PCM),
  ),
];

String castContentType(GAudioContainer container) => switch (container) {
  GAudioContainer.FLAC => 'audio/flac',
  GAudioContainer.MP3 => 'audio/mpeg',
  GAudioContainer.M4A => 'audio/mp4',
  GAudioContainer.ADTS => 'audio/aac',
  GAudioContainer.OGG => 'audio/ogg',
  GAudioContainer.WAV => 'audio/wav',
  _ => 'audio/webm',
};

/// One track as the device plays it.
class CastTrack {
  const CastTrack({
    required this.entry,
    required this.url,
    required this.contentType,
    required this.durationMs,
    this.album = '',
    this.cover,
    this.progress,
    this.gainDb,
    this.stream = const {},
  });

  /// Its place in the server's queue.
  final QueueEntry entry;
  final String url;
  final String contentType;
  final int durationMs;
  final String album;

  /// An absolute URL.
  final String? cover;

  /// `{url, token}`: the server's GraphQL and this track's grant.
  final Map<String, String>? progress;

  /// The leveling chosen here; the receiver plays a boost at 0.
  final double? gainDb;

  /// What's delivered, for the receiver's stream info.
  final Map<String, Object?> stream;

  MusicTrack get track => entry.track!;
}

/// A queue item for [track]: `MusicTrackMediaMetadata` (metadataType 3)
/// and the receiver's `customData`. Its queue item id is the device's, so
/// ours travels in `customData.itemId`.
Map<String, Object?> castQueueItem(CastTrack track, {int protocol = 1}) {
  final music = track.track;
  return {
    'autoplay': true,
    // The receiver preloads the next item this long before one ends.
    'preloadTime': 20,
    'media': {
      'contentId': track.url,
      'contentUrl': track.url,
      'contentType': track.contentType,
      'streamType': 'BUFFERED',
      'duration': track.durationMs / 1000,
      'metadata': {
        'metadataType': 3,
        'title': music.title,
        'artist': music.artistCredit,
        if (track.album.isNotEmpty) 'albumName': track.album,
        if (music.number != null) 'trackNumber': music.number,
        if (music.disc != null) 'discNumber': music.disc,
        if (track.cover != null)
          'images': [
            {'url': track.cover},
          ],
      },
      'customData': {
        'protocol': protocol,
        'music': true,
        'workId': music.id,
        'itemId': track.entry.itemId,
        'durationMs': track.durationMs,
        'progress': ?track.progress,
        'gainDb': ?track.gainDb,
        'stream': track.stream,
      },
    },
  };
}

/// The LOAD that starts [tracks] on the device from [startIndex], at
/// [positionMs] into it, as one CAF queue.
Map<String, Object?> castQueueLoad(
  List<CastTrack> tracks, {
  required String queueId,
  required String title,
  int startIndex = 0,
  int positionMs = 0,
  GRepeatMode repeat = GRepeatMode.OFF,
  Map<String, Object?> sender = const {},
}) {
  final items = [for (final track in tracks) castQueueItem(track)];
  final first = items[startIndex]['media'] as Map<String, Object?>;
  return {
    'type': 'LOAD',
    'autoplay': true,
    'currentTime': positionMs / 1000,
    'media': {
      ...first,
      'customData': {
        ...(first['customData'] as Map<String, Object?>),
        'sender': sender,
      },
    },
    'queueData': {
      'id': queueId,
      'name': title,
      'queueType': 'PLAYLIST',
      'repeatMode': switch (repeat) {
        GRepeatMode.ALL => 'REPEAT_ALL',
        GRepeatMode.ONE => 'REPEAT_SINGLE',
        _ => 'REPEAT_OFF',
      },
      'items': items,
      'startIndex': startIndex,
    },
  };
}

/// The queue's items after the device's last ([loaded] holds what it was
/// given, in order), as the server's window now has them: what to insert.
List<QueueEntry> entriesToInsert(List<int> loaded, List<QueueEntry> window) {
  if (loaded.isEmpty) return const [];
  final last = window.indexWhere((entry) => entry.itemId == loaded.last);
  if (last < 0) return const [];
  final have = loaded.toSet();
  return [
    for (final entry in window.skip(last + 1))
      if (entry.track != null && !have.contains(entry.itemId)) entry,
  ];
}

/// Which of the server's items the device is on, from a media status.
int? castCurrentItem(Map<String, dynamic> status) {
  final custom = status['media']?['customData'];
  return custom is Map ? custom['itemId'] as int? : null;
}
