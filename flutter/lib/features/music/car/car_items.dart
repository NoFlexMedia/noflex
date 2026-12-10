// SPDX-License-Identifier: AGPL-3.0-only
//
// Android Auto's view of Music, as plain data: the ids its lists and
// playable items carry, the extras that lay them out, and which search result
// a spoken "play …" means. Pure, so the tests hold it; `car_library.dart`
// fills it from the server or the downloads.

import 'dart:convert';

import 'package:audio_service/audio_service.dart';

/// The most items one list hands the car: longer lists are a hazard to
/// scroll while driving, and Android Auto cuts them anyway.
const carListLimit = 100;

/// How many of each kind a tab's group shows.
const carGroupLimit = 8;

/// The content provider that hands the car its pictures
/// (`CarArtProvider.kt`): Android Auto reads artwork only from
/// `content://` URIs.
const carArtAuthority = 'dev.noflex.app.artwork';

/// Side of the pictures the car is given, px.
const carArtSize = 360;

/// [url] (absolute, `http(s)`) as a picture the car can read.
Uri carArtUri(String url) => Uri(
  scheme: 'content',
  host: carArtAuthority,
  pathSegments: [base64Url.encode(utf8.encode(url)).replaceAll('=', '')],
);

/// The `http(s)` URL a [carArtUri] stands for; null for anything else.
String? carArtUrl(Uri uri) {
  if (uri.scheme != 'content' ||
      uri.host != carArtAuthority ||
      uri.pathSegments.length != 1) {
    return null;
  }
  try {
    final encoded = uri.pathSegments.single;
    final url = utf8.decode(
      base64Url.decode(encoded.padRight((encoded.length + 3) ~/ 4 * 4, '=')),
    );
    return url.startsWith('http://') || url.startsWith('https://') ? url : null;
  } on FormatException {
    return null;
  }
}

/// Android Auto's layout hints (androidx.media's `MediaConstants`).
abstract final class CarStyle {
  static const browsable = 'android.media.browse.CONTENT_STYLE_BROWSABLE_HINT';
  static const playable = 'android.media.browse.CONTENT_STYLE_PLAYABLE_HINT';
  static const group = 'android.media.browse.CONTENT_STYLE_GROUP_TITLE_HINT';
  static const download = 'android.media.extra.DOWNLOAD_STATUS';
  static const list = 1;
  static const grid = 2;
  static const downloaded = 2;
}

/// What an item id names. Ids are `kind:arg:arg`, args URI-encoded.
enum CarKind {
  // Tabs and lists.
  home,
  stations,
  playlists,
  library,
  albums,
  artists,
  added,
  downloads,
  artist,
  album,
  offlineAlbums,
  offlineArtists,
  offlinePlaylists,
  offlineArtist,
  offlineAlbum,
  // Playable.
  queue,
  mix,
  radio,
  playlist,
  track,
  shuffleArtist,
  offlineTrack,
  offlineSource,
}

/// A parsed item id.
class CarId {
  const CarId(this.kind, [this.args = const []]);

  final CarKind kind;
  final List<String> args;

  String get first => args.isEmpty ? '' : args.first;
  String get second => args.length < 2 ? '' : args[1];

  /// The id an item carries.
  String get id =>
      [kind.name, for (final arg in args) Uri.encodeComponent(arg)].join(':');

  static CarId? parse(String id) {
    final parts = id.split(':');
    final kind = CarKind.values.where((k) => k.name == parts.first).firstOrNull;
    if (kind == null) return null;
    try {
      return CarId(kind, [
        for (final part in parts.skip(1)) Uri.decodeComponent(part),
      ]);
    } on ArgumentError {
      return null;
    }
  }

  @override
  bool operator ==(Object other) => other is CarId && other.id == id;

  @override
  int get hashCode => id.hashCode;

  @override
  String toString() => id;
}

/// A list the car opens.
MediaItem carFolder(
  CarId id,
  String title, {
  String? subtitle,
  Uri? art,
  String? group,
  int? childStyle,
}) => MediaItem(
  id: id.id,
  title: title,
  // A description reads the display fields only once there's a title among them.
  displayTitle: subtitle == null ? null : title,
  displaySubtitle: subtitle,
  artUri: art,
  playable: false,
  extras: {
    CarStyle.group: ?group,
    if (childStyle != null) ...{
      CarStyle.browsable: childStyle,
      CarStyle.playable: childStyle,
    },
  }.nonEmpty,
);

/// Something the car plays.
MediaItem carPlayable(
  CarId id,
  String title, {
  String? subtitle,
  String? artist,
  String? album,
  Uri? art,
  Duration? duration,
  String? group,
  bool downloaded = false,
}) => MediaItem(
  id: id.id,
  title: title,
  displayTitle: subtitle == null ? null : title,
  displaySubtitle: subtitle,
  artist: artist,
  album: album,
  artUri: art,
  duration: duration,
  playable: true,
  extras: {
    CarStyle.group: ?group,
    if (downloaded) CarStyle.download: CarStyle.downloaded,
  }.nonEmpty,
);

extension on Map<String, dynamic> {
  Map<String, dynamic>? get nonEmpty => isEmpty ? null : this;
}

/// The top of the tree: at most four tabs, as Android Auto shows no more.
/// With the server away, only what's downloaded.
List<MediaItem> carRoot({required bool online}) => online
    ? [
        carFolder(const CarId(CarKind.home), 'Home'),
        carFolder(const CarId(CarKind.stations), 'Stations'),
        carFolder(
          const CarId(CarKind.playlists),
          'Playlists',
          childStyle: CarStyle.grid,
        ),
        carFolder(const CarId(CarKind.library), 'Library'),
      ]
    : [
        carFolder(
          const CarId(CarKind.offlineAlbums),
          'Albums',
          childStyle: CarStyle.grid,
        ),
        carFolder(const CarId(CarKind.offlineArtists), 'Artists'),
        carFolder(
          const CarId(CarKind.offlinePlaylists),
          'Playlists',
          childStyle: CarStyle.grid,
        ),
      ];

/// What a spoken "play …" found, for [carSearchPick].
class CarFound {
  const CarFound({
    this.artists = const [],
    this.albums = const [],
    this.tracks = const [],
    this.playlists = const [],
  });

  final List<({CarId id, String name})> artists;
  final List<({CarId id, String name, String artist})> albums;
  final List<({CarId id, String name, String artist})> tracks;
  final List<({CarId id, String name})> playlists;

  bool get isEmpty =>
      artists.isEmpty && albums.isEmpty && tracks.isEmpty && playlists.isEmpty;
}

/// The assistant's focus extras (`MediaStore.EXTRA_MEDIA_FOCUS`).
const _focusKey = 'android.intent.extra.focus';
const _artistFocus = 'vnd.android.cursor.item/artist';
const _albumFocus = 'vnd.android.cursor.item/album';
const _trackFocus = 'vnd.android.cursor.item/audio';
const _playlistFocus = 'vnd.android.cursor.item/playlist';

/// The words to search for: what the assistant says it's after, else the
/// whole phrase.
String carSearchWords(String query, Map<String, dynamic>? extras) {
  final focus = extras?[_focusKey];
  String? named(String key) {
    final value = extras?['android.intent.extra.$key'];
    return value is String && value.trim().isNotEmpty ? value.trim() : null;
  }

  return switch (focus) {
        _artistFocus => named('artist'),
        _albumFocus => named('album'),
        _trackFocus => named('title'),
        _playlistFocus => named('playlist'),
        _ => null,
      } ??
      query.trim();
}

/// Which of [found] a spoken "play [query]" means: what the assistant
/// focused on first; else a name said exactly (an artist before an album
/// before a track before a playlist); else the first track, album, artist
/// or playlist found. Null when nothing was.
CarId? carSearchPick(
  CarFound found,
  String query,
  Map<String, dynamic>? extras,
) {
  final focus = extras?[_focusKey];
  final focused = switch (focus) {
    _artistFocus => found.artists.firstOrNull?.id,
    _albumFocus => found.albums.firstOrNull?.id,
    _trackFocus => found.tracks.firstOrNull?.id,
    _playlistFocus => found.playlists.firstOrNull?.id,
    _ => null,
  };
  if (focused != null) return focused;
  final words = _plain(carSearchWords(query, extras));
  bool said(String name) => _plain(name) == words;
  return found.artists.where((a) => said(a.name)).firstOrNull?.id ??
      found.albums
          .where((a) => said(a.name) || said('${a.name} ${a.artist}'))
          .firstOrNull
          ?.id ??
      found.tracks
          .where((t) => said(t.name) || said('${t.name} ${t.artist}'))
          .firstOrNull
          ?.id ??
      found.playlists.where((p) => said(p.name)).firstOrNull?.id ??
      found.tracks.firstOrNull?.id ??
      found.albums.firstOrNull?.id ??
      found.artists.firstOrNull?.id ??
      found.playlists.firstOrNull?.id;
}

String _plain(String text) => text
    .toLowerCase()
    .replaceAll(RegExp(r'\bby\b'), ' ')
    .replaceAll(RegExp(r'[^\p{L}\p{N}]+', unicode: true), ' ')
    .trim();
