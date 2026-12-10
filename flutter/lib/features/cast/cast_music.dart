// SPDX-License-Identifier: AGPL-3.0-only
//
// Music on a Cast device, as `cast/AGENTS.md`'s Music contract has it: a
// window of the server's queue loaded as a CAF queue, each item a
// `MusicTrackMediaMetadata` with its own `customData` (`music: true`, the
// track's progress grant, its length, what's delivered, the leveling gain
// and equalizer chosen here, and the server's sweet-fade plan into it).
// Pure, so the tests hold the messages.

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
    this.mediaFileId,
    this.album = '',
    this.cover,
    this.progress,
    this.gainDb,
    this.peakDb,
    this.eq,
    this.transition,
    this.stream = const {},
  });

  /// Its place in the server's queue.
  final QueueEntry entry;
  final String url;
  final String contentType;
  final int durationMs;

  /// The file it plays, which sweet fades are planned between.
  final String? mediaFileId;
  final String album;

  /// An absolute URL.
  final String? cover;

  /// `{url, token}`: the server's GraphQL and this track's grant.
  final Map<String, String>? progress;

  /// The leveling chosen here, raising as well as lowering.
  final double? gainDb;

  /// The track's true peak after [gainDb], dBTP, for the receiver's
  /// limiter.
  final double? peakDb;

  /// The listener's equalizer (`EqSettings.toJson`).
  final Map<String, Object?>? eq;

  /// The server's sweet-fade plan from the item before into this one:
  /// [castTransition]'s map.
  final Map<String, Object?>? transition;

  /// What's delivered, for the receiver's stream info.
  final Map<String, Object?> stream;

  MusicTrack get track => entry.track!;

  CastTrack withTransition(Map<String, Object?>? plan) => CastTrack(
    entry: entry,
    url: url,
    contentType: contentType,
    durationMs: durationMs,
    mediaFileId: mediaFileId,
    album: album,
    cover: cover,
    progress: progress,
    gainDb: gainDb,
    peakDb: peakDb,
    eq: eq,
    transition: plan,
    stream: stream,
  );
}

/// A sweet fade as the receiver takes it: the server's plan from the item
/// [after] into the next, times in each track's own milliseconds. The
/// receiver plays it without overlapping the tracks.
Map<String, Object?> castTransition({
  required int after,
  required int outgoingEndMs,
  required int fadeOutStartMs,
  required int incomingStartMs,
  required int fadeInMs,
  required int overlapMs,
}) => {
  'after': after,
  'mode': 'SWEET',
  'outgoingEndMs': outgoingEndMs,
  'fadeOutStartMs': fadeOutStartMs,
  'incomingStartMs': incomingStartMs,
  'fadeInMs': fadeInMs,
  'overlapMs': overlapMs,
};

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
        'peakDb': ?track.peakDb,
        'eq': ?track.eq,
        'transition': ?track.transition,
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

/// What the device is given of [items] from [start]: it, whether hidden or
/// not, as the listener is playing it, then the tracks after it that moving
/// on plays ([playsThrough]), [castQueueWindow] in all. A hidden track is
/// left off, as Next passes over it here.
List<QueueEntry> castWindow(List<QueueEntry> items, QueueEntry start) {
  final from = items.indexOf(start);
  return [
    if (start.track != null) start,
    for (final entry in items.skip(from + 1))
      if (playsThrough(entry)) entry,
  ].take(castQueueWindow).toList();
}

/// The queue's items after the device's last ([loaded] holds what it was
/// given, in order), as the server's window now has them: what to insert.
/// Hidden tracks stay off the device, as in [castWindow].
List<QueueEntry> entriesToInsert(List<int> loaded, List<QueueEntry> window) {
  if (loaded.isEmpty) return const [];
  final last = window.indexWhere((entry) => entry.itemId == loaded.last);
  if (last < 0) return const [];
  final have = loaded.toSet();
  return [
    for (final entry in window.skip(last + 1))
      if (playsThrough(entry) && !have.contains(entry.itemId)) entry,
  ];
}

/// Which of the server's items the device is on, from a media status.
int? castCurrentItem(Map<String, dynamic> status) {
  final custom = status['media']?['customData'];
  return custom is Map ? custom['itemId'] as int? : null;
}
