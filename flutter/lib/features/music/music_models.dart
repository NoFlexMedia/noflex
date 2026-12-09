// SPDX-License-Identifier: AGPL-3.0-only
//
// Tracks, albums and the play queue as the music views draw them, mapped
// once from whichever generated type they arrived in.

import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/fragments/__generated__/music_album_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/music_track_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/play_queue_fields.data.gql.dart';
import '../../models/work.dart';
import 'engine/audio_chain.dart';

bool isMusicKind(String kind) =>
    kind == GWorkKind.TRACK.name ||
    kind == GWorkKind.ALBUM.name ||
    kind == GWorkKind.ARTIST.name;

/// Someone credited on a track, as a link.
typedef CreditedArtist = ({String id, String name, String role});

class MusicTrack {
  const MusicTrack({
    required this.work,
    this.artistCredit = '',
    this.artists = const [],
    this.hasLyrics = false,
    this.discTotal,
    this.tagTrackGainDb,
    this.tagTrackPeak,
    this.tagAlbumGainDb,
    this.tagAlbumPeak,
  });

  factory MusicTrack.of(GMusicTrackFields fields, {ServerRef? server}) {
    final music = fields.musicTrack;
    final gain = music?.replayGain;
    return MusicTrack(
      work: WorkSummary.fromCard(fields, server: server),
      artistCredit: music?.artistCredit ?? '',
      artists: [
        for (final credit in [...?music?.artists])
          (
            id: credit.artist.id,
            name: credit.artist.title,
            role: credit.role.name,
          ),
      ],
      hasLyrics: music?.hasLyrics ?? false,
      discTotal: music?.discTotal,
      tagTrackGainDb: gain?.trackGainDb,
      tagTrackPeak: gain?.trackPeak,
      tagAlbumGainDb: gain?.albumGainDb,
      tagAlbumPeak: gain?.albumPeak,
    );
  }

  final WorkSummary work;

  /// The performers as credited, like "Daft Punk feat. Pharrell Williams".
  final String artistCredit;
  final List<CreditedArtist> artists;
  final bool hasLyrics;
  final int? discTotal;
  final double? tagTrackGainDb;
  final double? tagTrackPeak;
  final double? tagAlbumGainDb;
  final double? tagAlbumPeak;

  String get id => work.id;
  String get title => work.title;
  String? get albumId => work.parentId;
  int? get number => work.indexNumber;
  int? get disc => work.parentIndex;
  int get durationMs => work.runtimeMs ?? 0;

  /// The artist a link names: the first credited performer.
  CreditedArtist? get leadArtist => artists.firstOrNull;
}

/// The words an album's type reads as, or null for a plain album.
String? albumTypeLabel(GAlbumType? type) => switch (type) {
  GAlbumType.EP => 'EP',
  GAlbumType.SINGLE => 'Single',
  GAlbumType.LIVE => 'Live',
  GAlbumType.COMPILATION => 'Compilation',
  GAlbumType.SOUNDTRACK => 'Soundtrack',
  GAlbumType.REMIX => 'Remixes',
  _ => null,
};

class MusicAlbum {
  const MusicAlbum({
    required this.work,
    this.artistCredit = '',
    this.type,
    this.compilation = false,
    this.originalYear,
  });

  factory MusicAlbum.of(GMusicAlbumFields fields, {ServerRef? server}) {
    final album = fields.musicAlbum;
    return MusicAlbum(
      work: WorkSummary.fromCard(fields, server: server),
      artistCredit: album?.artistCredit ?? '',
      type: album?.albumType,
      compilation: album?.compilation ?? false,
      originalYear: album?.originalYear,
    );
  }

  final WorkSummary work;
  final String artistCredit;
  final GAlbumType? type;
  final bool compilation;
  final int? originalYear;

  int? get year => originalYear ?? work.year;
}

/// One item of a play queue.
class QueueEntry {
  const QueueEntry({
    required this.itemId,
    required this.index,
    required this.origin,
    this.track,
  });

  final int itemId;

  /// Its place in play order.
  final int index;
  final GQueueOrigin origin;

  /// Null once the listener can't see it; it's skipped.
  final MusicTrack? track;
}

/// The server's queue, as last heard: its head and a window of its items.
class PlayQueueState {
  const PlayQueueState({
    required this.id,
    required this.title,
    required this.source,
    required this.shuffle,
    required this.repeat,
    required this.version,
    required this.length,
    this.currentItemId,
    this.currentIndex,
    this.positionMs = 0,
    this.items = const [],
  });

  factory PlayQueueState.head(
    GPlayQueueFields fields, {
    List<QueueEntry>? items,
  }) => PlayQueueState(
    id: fields.id,
    title: fields.title,
    source: _source(fields.source.value),
    shuffle: fields.shuffle,
    repeat: fields.repeat,
    version: fields.version,
    length: fields.length,
    currentItemId: fields.currentItemId,
    currentIndex: fields.currentIndex,
    positionMs: fields.positionMs,
    items: items ?? const [],
  );

  final String id;

  /// What it plays from, as a player says "Playing from".
  final String title;

  /// `album`, `artist`, `playlist` or `works`, and its id where there's one.
  final ({String kind, String? id}) source;
  final bool shuffle;
  final GRepeatMode repeat;
  final int version;
  final int length;
  final int? currentItemId;
  final int? currentIndex;
  final int positionMs;

  /// A window of the queue in play order, from a few before the current one.
  final List<QueueEntry> items;

  PlayQueueState withItems(List<QueueEntry> items) => PlayQueueState(
    id: id,
    title: title,
    source: source,
    shuffle: shuffle,
    repeat: repeat,
    version: version,
    length: length,
    currentItemId: currentItemId,
    currentIndex: currentIndex,
    positionMs: positionMs,
    items: items,
  );

  PlayQueueState withCurrent(int itemId, {int positionMs = 0}) {
    final entry = byItem(itemId);
    return PlayQueueState(
      id: id,
      title: title,
      source: source,
      shuffle: shuffle,
      repeat: repeat,
      version: version,
      length: length,
      currentItemId: itemId,
      currentIndex: entry?.index ?? currentIndex,
      positionMs: positionMs,
      items: items,
    );
  }

  QueueEntry? byItem(int? itemId) {
    if (itemId == null) return null;
    for (final entry in items) {
      if (entry.itemId == itemId) return entry;
    }
    return null;
  }

  QueueEntry? get current => byItem(currentItemId);

  /// An album played in its own order, which album gain is for.
  bool get albumInOrder => source.kind == 'album' && !shuffle;
}

({String kind, String? id}) _source(Object? json) {
  if (json is Map && json.isNotEmpty) {
    final entry = json.entries.first;
    final value = entry.value;
    return (kind: '${entry.key}', id: value is String ? value : null);
  }
  return (kind: 'works', id: null);
}

/// What plays after [from] in [queue]'s window, as its repeat says: the same
/// item on repeat one (unless the listener is [skipping]), the first again past the end on repeat all (when the
/// window holds it), else the next one the listener can see. Null for
/// nothing, or for an item beyond the window.
QueueEntry? entryAfter(
  PlayQueueState queue,
  QueueEntry from, {
  bool skipping = false,
}) {
  // Next skips a repeating track rather than starting it again.
  if (!skipping && queue.repeat == GRepeatMode.ONE && from.track != null) {
    return from;
  }
  final items = queue.items;
  final at = items.indexWhere((entry) => entry.itemId == from.itemId);
  if (at < 0) return null;
  for (var i = at + 1; i < items.length; i++) {
    if (items[i].track != null) return items[i];
  }
  final reachesEnd = items.isNotEmpty && items.last.index >= queue.length - 1;
  if (queue.repeat == GRepeatMode.ALL && reachesEnd) {
    return items
        .where((entry) => entry.index == 0 && entry.track != null)
        .firstOrNull;
  }
  return null;
}

/// What a Previous goes back to; null at the start.
QueueEntry? entryBefore(PlayQueueState queue, QueueEntry from) {
  final items = queue.items;
  final at = items.indexWhere((entry) => entry.itemId == from.itemId);
  for (var i = at - 1; i >= 0; i--) {
    if (items[i].track != null) return items[i];
  }
  return null;
}

/// The queue as the queue view lays it out.
typedef QueueSections = ({
  List<QueueEntry> played,
  QueueEntry? current,
  List<QueueEntry> playingNext,
  List<QueueEntry> fromSource,
});

/// Splits the window around the current item: what played, then the
/// listener's own additions straight after it ("Playing next"), then the
/// rest ("From …").
QueueSections queueSections(PlayQueueState queue) {
  final current = queue.current;
  final at = current == null
      ? -1
      : queue.items.indexWhere((entry) => entry.itemId == current.itemId);
  final played = at < 0 ? <QueueEntry>[] : queue.items.sublist(0, at);
  final upcoming = queue.items.sublist(at + 1);
  var split = 0;
  while (split < upcoming.length &&
      upcoming[split].origin == GQueueOrigin.ADDED) {
    split++;
  }
  return (
    played: played,
    current: current,
    playingNext: upcoming.sublist(0, split),
    fromSource: upcoming.sublist(split),
  );
}

/// Where a Previous lands: the start of this track once it's a few seconds
/// in, else the track before.
bool restartsTrack(int positionMs) => positionMs > 3000;

/// The loudness leveling works from, for [track] played from [mediaLoudness].
TrackLoudness loudnessOf(
  MusicTrack track, {
  double? trackGainDb,
  double? albumGainDb,
  double? truePeakDb,
  double? albumTruePeakDb,
}) => TrackLoudness.of(
  measuredTrackGainDb: trackGainDb,
  measuredAlbumGainDb: albumGainDb,
  measuredTruePeakDb: truePeakDb,
  measuredAlbumPeakDb: albumTruePeakDb,
  tagTrackGainDb: track.tagTrackGainDb,
  tagTrackPeak: track.tagTrackPeak,
  tagAlbumGainDb: track.tagAlbumGainDb,
  tagAlbumPeak: track.tagAlbumPeak,
);
