// SPDX-License-Identifier: AGPL-3.0-only
//
// Music kept on the device, as the offline manifest holds it beside the
// downloads' files: what the listener chose to keep (an album, an artist's
// discography, a playlist, hours of a station), each track's facts for
// playing it as the engine would online (its delivery, loudness, and the
// sweet fades between neighbours), and what was heard while the server was
// away, in order, to tell it later. Pure, so the tests hold it.

import 'dart:math' as math;

import '../../../models/work.dart';
import '../music_models.dart';
import '../waveform.dart';

/// What a kept source is made from.
enum SourceKind { album, artist, playlist, station, works }

/// Something the listener chose to keep, and the tracks it held when last
/// read. A station is kept as it was heard; the rest follow their source.
class MusicSource {
  const MusicSource({
    required this.key,
    required this.kind,
    required this.title,
    required this.trackIds,
    required this.addedAt,
    this.id,
    this.subtitle = '',
    this.cover,
    this.refreshedAt,
    this.smart = false,
  });

  factory MusicSource.fromJson(Map<String, dynamic> json) => MusicSource(
    key: json['key'] as String,
    kind: SourceKind.values.byName(json['kind'] as String),
    id: json['id'] as String?,
    title: json['title'] as String? ?? '',
    subtitle: json['subtitle'] as String? ?? '',
    cover: json['cover'] as String?,
    trackIds: [...(json['tracks'] as List? ?? const []).cast<String>()],
    addedAt: DateTime.parse(json['addedAt'] as String),
    refreshedAt: json['refreshedAt'] == null
        ? null
        : DateTime.parse(json['refreshedAt'] as String),
    smart: json['smart'] == true,
  );

  /// `album:<id>`, `artist:<id>`, `playlist:<id>`, or a station's or a
  /// list's own.
  final String key;
  final SourceKind kind;
  final String? id;
  final String title;
  final String subtitle;

  /// The track whose cover stands for it.
  final String? cover;

  /// In the source's order.
  final List<String> trackIds;
  final DateTime addedAt;
  final DateTime? refreshedAt;
  final bool smart;

  /// Whether it follows its source as that changes.
  bool get follows => kind != SourceKind.station && kind != SourceKind.works;

  MusicSource copyWith({
    String? title,
    List<String>? trackIds,
    DateTime? refreshedAt,
    String? cover,
  }) => MusicSource(
    key: key,
    kind: kind,
    id: id,
    title: title ?? this.title,
    subtitle: subtitle,
    cover: cover ?? this.cover,
    trackIds: trackIds ?? this.trackIds,
    addedAt: addedAt,
    refreshedAt: refreshedAt ?? this.refreshedAt,
    smart: smart,
  );

  Map<String, dynamic> toJson() => {
    'key': key,
    'kind': kind.name,
    'id': id,
    'title': title,
    'subtitle': subtitle,
    'cover': cover,
    'tracks': trackIds,
    'addedAt': addedAt.toIso8601String(),
    'refreshedAt': refreshedAt?.toIso8601String(),
    'smart': smart,
  };
}

/// A track's facts, kept so it plays offline as it does online.
class StoredTrack {
  const StoredTrack({
    required this.track,
    required this.mediaFileId,
    required this.quality,
    required this.delivery,
    this.trackGainDb,
    this.albumGainDb,
    this.truePeakDb,
    this.albumTruePeakDb,
    this.albumTitle = '',
    this.albumArtist = '',
    this.albumArtistId,
    this.albumYear,
    this.waveform,
  });

  factory StoredTrack.fromJson(Map<String, dynamic> json) => StoredTrack(
    track: musicTrackFromJson((json['track'] as Map).cast<String, dynamic>()),
    mediaFileId: json['media'] as String,
    quality: json['quality'] as String,
    delivery: (json['delivery'] as Map).cast<String, dynamic>(),
    trackGainDb: (json['trackGain'] as num?)?.toDouble(),
    albumGainDb: (json['albumGain'] as num?)?.toDouble(),
    truePeakDb: (json['peak'] as num?)?.toDouble(),
    albumTruePeakDb: (json['albumPeak'] as num?)?.toDouble(),
    albumTitle: json['album'] as String? ?? '',
    albumArtist: json['albumArtist'] as String? ?? '',
    albumArtistId: json['albumArtistId'] as String?,
    albumYear: json['albumYear'] as int?,
    waveform: Waveform.tryParse(json['waveform']),
  );

  final MusicTrack track;
  final String mediaFileId;

  /// The tier it was kept at, by `GAudioQuality` name.
  final String quality;

  /// The audio session's `audio`, as JSON: container, codec, the samples to
  /// trim for gapless joins, and what it was made from.
  final Map<String, dynamic> delivery;
  final double? trackGainDb;
  final double? albumGainDb;
  final double? truePeakDb;
  final double? albumTruePeakDb;
  final String albumTitle;
  final String albumArtist;
  final String? albumArtistId;
  final int? albumYear;

  /// The seek bar's waveform, so a kept track draws it offline too.
  final Waveform? waveform;

  String get id => track.id;

  StoredTrack withWaveform(Waveform waveform) => StoredTrack(
    track: track,
    mediaFileId: mediaFileId,
    quality: quality,
    delivery: delivery,
    trackGainDb: trackGainDb,
    albumGainDb: albumGainDb,
    truePeakDb: truePeakDb,
    albumTruePeakDb: albumTruePeakDb,
    albumTitle: albumTitle,
    albumArtist: albumArtist,
    albumArtistId: albumArtistId,
    albumYear: albumYear,
    waveform: waveform,
  );

  Map<String, dynamic> toJson() => {
    'track': musicTrackToJson(track),
    'media': mediaFileId,
    'quality': quality,
    'delivery': delivery,
    'trackGain': trackGainDb,
    'albumGain': albumGainDb,
    'peak': truePeakDb,
    'albumPeak': albumTruePeakDb,
    'album': albumTitle,
    'albumArtist': albumArtist,
    'albumArtistId': albumArtistId,
    'albumYear': albumYear,
    'waveform': ?waveform?.toJson(),
  };
}

Map<String, dynamic> musicTrackToJson(MusicTrack track) => {
  'work': track.work.toJson(),
  'credit': track.artistCredit,
  'artists': [
    for (final artist in track.artists)
      {'id': artist.id, 'name': artist.name, 'role': artist.role},
  ],
  'lyrics': track.hasLyrics,
  'discTotal': track.discTotal,
  'tagTrackGain': track.tagTrackGainDb,
  'tagTrackPeak': track.tagTrackPeak,
  'tagAlbumGain': track.tagAlbumGainDb,
  'tagAlbumPeak': track.tagAlbumPeak,
};

MusicTrack musicTrackFromJson(Map<String, dynamic> json) => MusicTrack(
  work: WorkSummary.fromJson((json['work'] as Map).cast<String, dynamic>()),
  artistCredit: json['credit'] as String? ?? '',
  artists: [
    for (final artist in json['artists'] as List? ?? const [])
      if (artist is Map)
        (
          id: artist['id'] as String,
          name: artist['name'] as String,
          role: artist['role'] as String? ?? '',
        ),
  ],
  hasLyrics: json['lyrics'] == true,
  discTotal: json['discTotal'] as int?,
  tagTrackGainDb: (json['tagTrackGain'] as num?)?.toDouble(),
  tagTrackPeak: (json['tagTrackPeak'] as num?)?.toDouble(),
  tagAlbumGainDb: (json['tagAlbumGain'] as num?)?.toDouble(),
  tagAlbumPeak: (json['tagAlbumPeak'] as num?)?.toDouble(),
);

/// What happened while the server was away, to tell it in order.
enum JournalKind { progress, favorite, rating }

class JournalEntry {
  const JournalEntry({
    required this.kind,
    required this.workId,
    required this.at,
    this.serverId,
    this.state,
    this.positionMs = 0,
    this.favorite,
    this.rating,
  });

  factory JournalEntry.fromJson(Map<String, dynamic> json) => JournalEntry(
    kind: JournalKind.values.byName(json['kind'] as String),
    workId: json['work'] as String,
    serverId: json['server'] as String?,
    at: DateTime.parse(json['at'] as String),
    state: json['state'] as String?,
    positionMs: json['position'] as int? ?? 0,
    favorite: json['favorite'] as bool?,
    rating: (json['rating'] as num?)?.toDouble(),
  );

  final JournalKind kind;
  final String workId;
  final String? serverId;
  final DateTime at;

  /// A progress report's `PlaybackState` by name: `PLAYING`, `PAUSED` or
  /// `STOPPED`.
  final String? state;
  final int positionMs;
  final bool? favorite;

  /// Out of 10; null clears it.
  final double? rating;

  bool get stopped => kind == JournalKind.progress && state == 'STOPPED';

  Map<String, dynamic> toJson() => {
    'kind': kind.name,
    'work': workId,
    'server': serverId,
    'at': at.toIso8601String(),
    'state': state,
    'position': positionMs,
    'favorite': favorite,
    'rating': rating,
  };
}

/// [journal] with [entry] after it. The server counts a listen from its
/// first report to its STOPPED, so within one listen only the first report,
/// the latest before the end and the STOPPED are worth keeping: a report
/// following another of the same listen replaces it unless that one opened
/// the listen. A favorite or
/// rating replaces an earlier one of the same work that nothing followed.
List<JournalEntry> appendToJournal(
  List<JournalEntry> journal,
  JournalEntry entry,
) {
  if (journal.isEmpty) return [entry];
  final last = journal.last;
  if (entry.kind == JournalKind.progress) {
    final sameListen =
        last.kind == JournalKind.progress &&
        last.workId == entry.workId &&
        last.serverId == entry.serverId &&
        !last.stopped;
    if (sameListen) {
      final opened =
          journal.length < 2 || !_sameListen(journal[journal.length - 2], last);
      if (!opened && !entry.stopped) {
        return [...journal.sublist(0, journal.length - 1), entry];
      }
    }
    return [...journal, entry];
  }
  if (last.kind == entry.kind &&
      last.workId == entry.workId &&
      last.serverId == entry.serverId) {
    return [...journal.sublist(0, journal.length - 1), entry];
  }
  return [...journal, entry];
}

bool _sameListen(JournalEntry before, JournalEntry after) =>
    before.kind == JournalKind.progress &&
    before.workId == after.workId &&
    before.serverId == after.serverId &&
    !before.stopped;

/// Tells the server what waited for it, oldest first: [next] gives the
/// entry at the head (null to stop), [send] says whether it's dealt with
/// (sent, or refused for good) or must wait, and [done] takes it off. A
/// listen counts again only when it began after the last one finished, by
/// the server's clock, so a STOPPED is followed by a [gap].
Future<void> replayJournal(
  JournalEntry? Function() next, {
  required Future<bool> Function(JournalEntry entry) send,
  required void Function(JournalEntry entry) done,
  Duration gap = const Duration(milliseconds: 20),
}) async {
  while (true) {
    final entry = next();
    if (entry == null) return;
    if (!await send(entry)) return;
    done(entry);
    if (entry.stopped) await Future<void>.delayed(gap);
  }
}

/// A sweet fade the server planned between two files, kept for offline.
class StoredTransition {
  const StoredTransition({
    required this.sweet,
    this.outgoingEndMs = 0,
    this.fadeOutStartMs = 0,
    this.incomingStartMs = 0,
    this.fadeInMs = 0,
    this.overlapMs = 0,
  });

  factory StoredTransition.fromJson(Map<String, dynamic> json) =>
      StoredTransition(
        sweet: json['sweet'] == true,
        outgoingEndMs: json['outEnd'] as int? ?? 0,
        fadeOutStartMs: json['fadeOut'] as int? ?? 0,
        incomingStartMs: json['inStart'] as int? ?? 0,
        fadeInMs: json['fadeIn'] as int? ?? 0,
        overlapMs: json['overlap'] as int? ?? 0,
      );

  final bool sweet;
  final int outgoingEndMs;
  final int fadeOutStartMs;
  final int incomingStartMs;
  final int fadeInMs;
  final int overlapMs;

  Map<String, dynamic> toJson() => {
    'sweet': sweet,
    'outEnd': outgoingEndMs,
    'fadeOut': fadeOutStartMs,
    'inStart': incomingStartMs,
    'fadeIn': fadeInMs,
    'overlap': overlapMs,
  };
}

String transitionKey(String fromMedia, String toMedia, int maxOverlapMs) =>
    '$fromMedia>$toMedia@$maxOverlapMs';

class MusicManifest {
  const MusicManifest({
    this.sources = const [],
    this.tracks = const {},
    this.journal = const [],
    this.transitions = const {},
  });

  factory MusicManifest.fromJson(Map<String, dynamic> json) => MusicManifest(
    sources: [
      for (final source in json['sources'] as List? ?? const [])
        MusicSource.fromJson((source as Map).cast<String, dynamic>()),
    ],
    tracks: {
      for (final track in json['tracks'] as List? ?? const [])
        if (StoredTrack.fromJson((track as Map).cast<String, dynamic>())
            case final stored)
          stored.id: stored,
    },
    journal: [
      for (final entry in json['journal'] as List? ?? const [])
        JournalEntry.fromJson((entry as Map).cast<String, dynamic>()),
    ],
    transitions: {
      for (final MapEntry(:key, :value)
          in ((json['transitions'] as Map?) ?? const {}).entries)
        '$key': StoredTransition.fromJson(
          (value as Map).cast<String, dynamic>(),
        ),
    },
  );

  static const empty = MusicManifest();

  final List<MusicSource> sources;
  final Map<String, StoredTrack> tracks;
  final List<JournalEntry> journal;
  final Map<String, StoredTransition> transitions;

  bool get isEmpty => sources.isEmpty && tracks.isEmpty && journal.isEmpty;

  MusicSource? source(String key) =>
      sources.where((source) => source.key == key).firstOrNull;

  /// Every track some kept source holds.
  Set<String> get wanted => {for (final source in sources) ...source.trackIds};

  MusicManifest copyWith({
    List<MusicSource>? sources,
    Map<String, StoredTrack>? tracks,
    List<JournalEntry>? journal,
    Map<String, StoredTransition>? transitions,
  }) => MusicManifest(
    sources: sources ?? this.sources,
    tracks: tracks ?? this.tracks,
    journal: journal ?? this.journal,
    transitions: transitions ?? this.transitions,
  );

  /// [source] kept, in place of one with its key.
  MusicManifest withSource(MusicSource source) => copyWith(
    sources: [
      for (final each in sources)
        if (each.key != source.key) each,
      source,
    ],
  );

  Map<String, dynamic> toJson() => {
    'sources': [for (final source in sources) source.toJson()],
    'tracks': [for (final track in tracks.values) track.toJson()],
    'journal': [for (final entry in journal) entry.toJson()],
    'transitions': {
      for (final MapEntry(:key, :value) in transitions.entries)
        key: value.toJson(),
    },
  };
}

/// What a refresh of kept music does: the tracks to fetch, the tracks no
/// kept source holds any more, and the sources as they now read.
typedef RefreshPlan = ({
  List<String> fetch,
  List<String> drop,
  List<MusicSource> sources,
});

/// Compares each kept source with what it holds now ([fresh], by source
/// key; a source missing from it couldn't be read and stays as it was), and
/// with what's on the device ([held]: tracks downloaded or on their way,
/// [failed] among them to be fetched again).
RefreshPlan planRefresh(
  List<MusicSource> sources,
  Map<String, List<String>> fresh, {
  required Set<String> held,
  Set<String> failed = const {},
  DateTime? now,
}) {
  final next = [
    for (final source in sources)
      switch (fresh[source.key]) {
        final tracks? when source.follows => source.copyWith(
          trackIds: tracks,
          refreshedAt: now,
        ),
        _ => source,
      },
  ];
  final wanted = <String>[];
  final seen = <String>{};
  for (final source in next) {
    for (final id in source.trackIds) {
      if (seen.add(id)) wanted.add(id);
    }
  }
  return (
    fetch: [
      for (final id in wanted)
        if (!held.contains(id) || failed.contains(id)) id,
    ],
    drop: [
      for (final id in held)
        if (!seen.contains(id)) id,
    ],
    sources: next,
  );
}

/// The tracks a station kept for [targetMs] of listening needs: the queue's
/// tracks from the start until their lengths reach it.
List<MusicTrack> stationTracks(List<MusicTrack> tracks, int targetMs) {
  final out = <MusicTrack>[];
  var total = 0;
  for (final track in tracks) {
    if (total >= targetMs) break;
    out.add(track);
    // A track of unknown length counts as a typical song's.
    total += track.durationMs > 0 ? track.durationMs : 210000;
  }
  return out;
}

// ---- browsing what's kept --------------------------------------------------------

class OfflineAlbum {
  const OfflineAlbum({
    required this.id,
    required this.title,
    required this.artist,
    required this.tracks,
    this.artistId,
    this.year,
  });

  final String id;
  final String title;
  final String artist;
  final String? artistId;
  final int? year;

  /// By disc and number.
  final List<StoredTrack> tracks;

  StoredTrack get cover => tracks.first;
}

class OfflineArtist {
  const OfflineArtist({
    required this.id,
    required this.name,
    required this.albums,
  });

  final String? id;
  final String name;
  final List<OfflineAlbum> albums;
}

/// What's on the device, laid out as Music's tabs lay out the library.
class OfflineLibrary {
  OfflineLibrary._(this.tracks, this.albums, this.artists, this.playlists);

  /// [manifest]'s tracks that are [playable] (whole on the device).
  factory OfflineLibrary.of(MusicManifest manifest, Set<String> playable) {
    final tracks = [
      for (final track in manifest.tracks.values)
        if (playable.contains(track.id)) track,
    ]..sort((a, b) => _byTitle(a.track.title, b.track.title));
    final byAlbum = <String, List<StoredTrack>>{};
    for (final track in tracks) {
      final album = track.track.albumId ?? 'single:${track.id}';
      (byAlbum[album] ??= []).add(track);
    }
    final albums = [
      for (final MapEntry(key: id, value: list) in byAlbum.entries)
        OfflineAlbum(
          id: id,
          title: list.first.albumTitle.isNotEmpty
              ? list.first.albumTitle
              : list.first.track.title,
          artist: list.first.albumArtist.isNotEmpty
              ? list.first.albumArtist
              : list.first.track.artistCredit,
          artistId: list.first.albumArtistId ?? list.first.track.leadArtist?.id,
          year: list.first.albumYear ?? list.first.track.work.year,
          tracks: [...list]..sort(_inAlbum),
        ),
    ]..sort((a, b) => _byTitle(a.title, b.title));
    final byArtist = <String, List<OfflineAlbum>>{};
    final names = <String, String>{};
    for (final album in albums) {
      final key = album.artistId ?? album.artist.toLowerCase();
      (byArtist[key] ??= []).add(album);
      names[key] = album.artist;
    }
    final artists = [
      for (final MapEntry(key: key, value: list) in byArtist.entries)
        OfflineArtist(
          id: list.first.artistId,
          name: names[key]!,
          albums: [...list]
            ..sort((a, b) => (b.year ?? 0).compareTo(a.year ?? 0)),
        ),
    ]..sort((a, b) => _byTitle(a.name, b.name));
    final playlists = [
      for (final source in manifest.sources)
        if (source.kind == SourceKind.playlist ||
            source.kind == SourceKind.station ||
            source.kind == SourceKind.works)
          source,
    ]..sort((a, b) => _byTitle(a.title, b.title));
    return OfflineLibrary._(tracks, albums, artists, playlists);
  }

  final List<StoredTrack> tracks;
  final List<OfflineAlbum> albums;
  final List<OfflineArtist> artists;
  final List<MusicSource> playlists;

  /// [source]'s tracks on the device, in its order.
  List<StoredTrack> tracksOf(MusicSource source) {
    final byId = {for (final track in tracks) track.id: track};
    return [for (final id in source.trackIds) ?byId[id]];
  }

  /// What matches [text] by title, artist or album, ignoring case.
  OfflineLibrary search(String text) {
    final words = text.trim().toLowerCase();
    if (words.isEmpty) return this;
    bool has(String value) => value.toLowerCase().contains(words);
    return OfflineLibrary._(
      [
        for (final track in tracks)
          if (has(track.track.title) ||
              has(track.track.artistCredit) ||
              has(track.albumTitle))
            track,
      ],
      [
        for (final album in albums)
          if (has(album.title) || has(album.artist)) album,
      ],
      [
        for (final artist in artists)
          if (has(artist.name)) artist,
      ],
      [
        for (final list in playlists)
          if (has(list.title)) list,
      ],
    );
  }
}

/// The longest station made from downloads: a few hours.
const offlineRadioLength = 60;

/// A station made from what's downloaded, for when the server is away and
/// can't make one: [seedId]'s kin first (a track, album or artist on the
/// device: the tracks sharing an artist with it, then the rest of its
/// decade), then everything else, each part shuffled. Without a seed it
/// plays [decade] (its first year) first, or simply shuffles it all. The
/// downloads carry no genres or moods, so a station of one plays them all.
/// The title says it's from downloads, so it never passes for the
/// server's. Hidden tracks are left out, as the server's stations leave
/// them.
({String title, List<MusicTrack> tracks}) offlineRadio(
  OfflineLibrary lib, {
  String? seedId,
  int? decade,
  math.Random? random,
}) {
  final shuffle = random ?? math.Random();
  final seedTrack = lib.tracks.where((t) => t.id == seedId).firstOrNull;
  final seedAlbum = lib.albums.where((a) => a.id == seedId).firstOrNull;
  final seedArtist = seedId == null
      ? null
      : lib.artists.where((a) => a.id == seedId).firstOrNull;
  final seeds = <StoredTrack>[
    ?seedTrack,
    ...?seedAlbum?.tracks,
    for (final album in [...?seedArtist?.albums]) ...album.tracks,
  ];
  Set<String> artistsOf(StoredTrack track) => {
    for (final artist in track.track.artists) artist.id,
    ?track.albumArtistId,
  };
  int? decadeOf(StoredTrack track) {
    final year = track.albumYear ?? track.track.work.year;
    return year == null ? null : year ~/ 10 * 10;
  }

  final artists = {...seeds.expand(artistsOf), ?seedArtist?.id};
  final decades = {
    ...seeds.map(decadeOf).nonNulls,
    if (decade != null) decade ~/ 10 * 10,
  };
  final kin = <StoredTrack>[];
  final era = <StoredTrack>[];
  final rest = <StoredTrack>[];
  for (final track in lib.tracks) {
    // A station never picks what the listener hid; the seed they chose plays.
    if (track == seedTrack || trackHidden(track.track)) continue;
    if (artistsOf(track).any(artists.contains)) {
      kin.add(track);
    } else if (decades.contains(decadeOf(track))) {
      era.add(track);
    } else {
      rest.add(track);
    }
  }
  final order = [
    ?seedTrack,
    ...(kin..shuffle(shuffle)),
    ...(era..shuffle(shuffle)),
    ...(rest..shuffle(shuffle)),
  ];
  final name =
      seedTrack?.track.title ??
      seedAlbum?.title ??
      seedArtist?.name ??
      (seedId == null && decade != null ? '${decade ~/ 10 * 10}s' : null);
  return (
    title: name == null ? 'Downloads radio' : '$name radio · Downloads',
    tracks: [for (final track in order.take(offlineRadioLength)) track.track],
  );
}

int _byTitle(String a, String b) => _sortable(a).compareTo(_sortable(b));

String _sortable(String title) =>
    title.toLowerCase().replaceFirst(RegExp(r'^(the|a|an)\s+'), '');

int _inAlbum(StoredTrack a, StoredTrack b) {
  final disc = (a.track.disc ?? 1).compareTo(b.track.disc ?? 1);
  if (disc != 0) return disc;
  return (a.track.number ?? 0).compareTo(b.track.number ?? 0);
}
