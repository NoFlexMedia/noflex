// SPDX-License-Identifier: AGPL-3.0-only
//
// Tracks, albums and the play queue as the music views draw them, mapped
// once from whichever generated type they arrived in.

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/fragments/__generated__/music_album_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/music_track_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/play_queue_fields.data.gql.dart';
import '../../models/work.dart';
import '../../services/watch_state.dart';
import '../../utils/images.dart';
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
    this.editionKeys = const [],
  });

  factory MusicAlbum.of(GMusicAlbumFields fields, {ServerRef? server}) {
    final album = fields.musicAlbum;
    return MusicAlbum(
      work: WorkSummary.fromCard(fields, server: server),
      artistCredit: album?.artistCredit ?? '',
      type: album?.albumType,
      compilation: album?.compilation ?? false,
      originalYear: album?.originalYear,
      editionKeys: [...?album?.editionKeys],
    );
  }

  final WorkSummary work;
  final String artistCredit;
  final GAlbumType? type;
  final bool compilation;
  final int? originalYear;

  /// Albums sharing any of these are editions of one release.
  final List<String> editionKeys;

  int? get year => originalYear ?? work.year;
}

/// A playlist's cover as `MusicArt` draws it: the server's mosaic of its
/// albums' covers. Null without one, for the playlist placeholder.
WorkSummary? playlistCover(String id, String title, String? coverUrl) =>
    coverUrl == null
    ? null
    : WorkSummary(
        id: 'playlist:$id',
        kind: 'PLAYLIST',
        libraryId: '',
        title: title,
        images: [ArtImage('POSTER', coverUrl)],
      );

/// [albums] with each release's editions (an original, its deluxe, its
/// remaster) gathered under one, as `editionGroups` in
/// `lib/ts/music/browse.ts` does: albums sharing an edition key are one
/// release, the earliest stands for it (the shorter title on a tie), and
/// `versions` holds them all, it first. Groups keep the order of the album
/// standing for them.
List<({MusicAlbum album, List<MusicAlbum> versions})> editionGroups(
  List<MusicAlbum> albums,
) {
  final parent = [for (var i = 0; i < albums.length; i++) i];
  int root(int i) => parent[i] == i ? i : parent[i] = root(parent[i]);
  final byKey = <String, int>{};
  for (var i = 0; i < albums.length; i++) {
    for (final key in albums[i].editionKeys) {
      final seen = byKey.putIfAbsent(key, () => i);
      if (seen != i) parent[root(i)] = root(seen);
    }
  }
  final groups = <int, List<MusicAlbum>>{};
  for (var i = 0; i < albums.length; i++) {
    (groups[root(i)] ??= []).add(albums[i]);
  }
  int first(MusicAlbum a, MusicAlbum b) {
    final years = (a.work.year ?? 1 << 30).compareTo(b.work.year ?? 1 << 30);
    return years != 0
        ? years
        : a.work.title.length.compareTo(b.work.title.length);
  }

  final out = [
    for (final versions in groups.values)
      (album: (versions..sort(first)).first, versions: versions),
  ];
  return out..sort(
    (a, b) => albums.indexOf(a.album).compareTo(albums.indexOf(b.album)),
  );
}

/// One item of a play queue.
class QueueEntry {
  const QueueEntry({
    required this.itemId,
    required this.index,
    required this.origin,
    this.track,
    this.hidden = false,
  });

  final int itemId;

  /// Its place in play order.
  final int index;
  final GQueueOrigin origin;

  /// Null once the listener can't see it; it's skipped.
  final MusicTrack? track;

  /// The listener hid its track ("Don't play this"), as the server said.
  final bool hidden;
}

/// What the listener changed about [track] on this device, if anything.
WatchData? _told(MusicTrack track) => getIt.isRegistered<WatchStateService>()
    ? getIt<WatchStateService>().overrideFor(track.id)
    : null;

/// Whether the listener hid [track], as this device last heard: what they
/// changed here, else what it was fetched with.
bool trackHidden(MusicTrack track) =>
    (_told(track) ?? track.work.userData)?.hidden ?? false;

/// Whether moving on by itself, or with Next or Previous, plays [entry]: not
/// once the listener can't see it or has hidden it. A hidden one still plays
/// when it's picked, or is what they started on.
bool playsThrough(QueueEntry entry) {
  final track = entry.track;
  if (track == null) return false;
  if (_told(track) case final told?) return !told.hidden;
  return !entry.hidden && !trackHidden(track);
}

/// The server's queue, as last heard: its head and a window of its items.
/// A queue made on this device while the server is away is [local]: it
/// holds every item, and changes to it are made here.
class PlayQueueState {
  const PlayQueueState({
    required this.id,
    required this.title,
    required this.source,
    required this.shuffle,
    required this.repeat,
    required this.version,
    required this.length,
    this.autoplay = false,
    this.radio = false,
    this.dj,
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
    autoplay: fields.autoplay,
    radio: fields.radio,
    dj: fields.dj,
    currentItemId: fields.currentItemId,
    currentIndex: fields.currentIndex,
    positionMs: fields.positionMs,
    items: items ?? const [],
  );

  /// A queue of [tracks] kept on this device, for when the server is away.
  factory PlayQueueState.local(
    List<MusicTrack> tracks, {
    required String title,
    int start = 0,
  }) {
    final items = [
      for (final (index, track) in tracks.indexed)
        QueueEntry(
          itemId: index + 1,
          index: index,
          origin: GQueueOrigin.SOURCE,
          track: track,
          hidden: trackHidden(track),
        ),
    ];
    final current = items.isEmpty
        ? null
        : items[start.clamp(0, items.length - 1)];
    return PlayQueueState(
      id: '$localQueuePrefix${DateTime.now().microsecondsSinceEpoch}',
      title: title,
      source: (kind: 'works', id: null),
      shuffle: false,
      repeat: GRepeatMode.OFF,
      version: 0,
      length: items.length,
      currentItemId: current?.itemId,
      currentIndex: current?.index,
      items: items,
    );
  }

  final String id;

  /// What it plays from, as a player says "Playing from".
  final String title;

  /// `album`, `artist`, `playlist`, `works`, `radio`, `adventure` or
  /// `sage`, and its id where there's one.
  final ({String kind, String? id}) source;
  final bool shuffle;
  final GRepeatMode repeat;
  final int version;
  final int length;

  /// Similar tracks follow once it runs out.
  final bool autoplay;

  /// A station: the server keeps adding to it.
  final bool radio;

  /// The guest DJ slipping picks in, if any.
  final GGuestDj? dj;
  final int? currentItemId;
  final int? currentIndex;
  final int positionMs;

  /// A window of the queue in play order, from a few before the current one.
  final List<QueueEntry> items;

  bool get local => id.startsWith(localQueuePrefix);

  PlayQueueState copyWith({
    bool? shuffle,
    GRepeatMode? repeat,
    int? version,
    int? length,
    bool? autoplay,
    GGuestDj? Function()? dj,
    List<QueueEntry>? items,
  }) => PlayQueueState(
    id: id,
    title: title,
    source: source,
    shuffle: shuffle ?? this.shuffle,
    repeat: repeat ?? this.repeat,
    version: version ?? this.version,
    length: length ?? this.length,
    autoplay: autoplay ?? this.autoplay,
    radio: radio,
    dj: dj == null ? this.dj : dj(),
    currentItemId: currentItemId,
    currentIndex: currentIndex,
    positionMs: positionMs,
    items: items ?? this.items,
  );

  PlayQueueState withItems(List<QueueEntry> items) => copyWith(items: items);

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
      autoplay: autoplay,
      radio: radio,
      dj: dj,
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

/// What a queue made on this device is named by.
const localQueuePrefix = 'local:';

/// [items] numbered again in their order, as a local queue keeps them.
List<QueueEntry> renumbered(List<QueueEntry> items) => [
  for (final (index, entry) in items.indexed)
    QueueEntry(
      itemId: entry.itemId,
      index: index,
      origin: entry.origin,
      track: entry.track,
      hidden: entry.hidden,
    ),
];

/// The guest DJs to choose from, in the picker's order.
final guestDjs = [
  GGuestDj.FRIENDLY,
  GGuestDj.DEEP_CUTS,
  GGuestDj.ECLECTIC,
  GGuestDj.TIME_MACHINE,
];

/// Who a guest DJ is, as the picker names them.
String djLabel(GGuestDj dj) => switch (dj) {
  GGuestDj.FRIENDLY => 'Friendly',
  GGuestDj.DEEP_CUTS => 'Deep cuts',
  GGuestDj.ECLECTIC => 'Eclectic',
  GGuestDj.TIME_MACHINE => 'Time machine',
  _ => dj.name,
};

String djDetail(GGuestDj dj) => switch (dj) {
  GGuestDj.FRIENDLY => 'Crowd-pleasers like what’s playing',
  GGuestDj.DEEP_CUTS => 'Album tracks and B-sides of the same artists',
  GGuestDj.ECLECTIC => 'Anything from the library, for a change',
  GGuestDj.TIME_MACHINE => 'Music from the same few years',
  _ => '',
};

({String kind, String? id}) _source(Object? json) {
  if (json is Map && json.isNotEmpty) {
    final entry = json.entries.first;
    final value = entry.value;
    return (kind: '${entry.key}', id: value is String ? value : null);
  }
  return (kind: 'works', id: null);
}

/// What plays after [from] in [queue]'s window, as its repeat says: the same
/// item on repeat one (unless the listener is [skipping]), the first again
/// past the end on repeat all (when the window holds it), else the next one
/// that [playsThrough]. Null for nothing, or for an item beyond the window.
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
    if (playsThrough(items[i])) return items[i];
  }
  final reachesEnd = items.isNotEmpty && items.last.index >= queue.length - 1;
  final startsAt = items.isEmpty ? -1 : items.first.index;
  if (queue.repeat == GRepeatMode.ALL && reachesEnd && startsAt == 0) {
    return items.take(at).where(playsThrough).firstOrNull;
  }
  return null;
}

/// What a Previous goes back to; null at the start.
QueueEntry? entryBefore(PlayQueueState queue, QueueEntry from) {
  final items = queue.items;
  final at = items.indexWhere((entry) => entry.itemId == from.itemId);
  for (var i = at - 1; i >= 0; i--) {
    if (playsThrough(items[i])) return items[i];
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
