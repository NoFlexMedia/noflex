// SPDX-License-Identifier: AGPL-3.0-only
//
// Music for Android Auto: the lists the car browses, its search, and what a
// tap or a spoken "play …" starts. Everything plays as a server queue, as a
// tap in the app does (`MusicService.playSource`), so the queue, radios'
// refills and listens behave the same; with the server away the tree is the
// downloads, and they play as a local queue.

import 'dart:async';

import 'package:audio_service/audio_service.dart';
import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/music_album_page.req.gql.dart';
import '../../../graphql/queries/__generated__/music_albums.req.gql.dart';
import '../../../graphql/queries/__generated__/music_artist_page.req.gql.dart';
import '../../../graphql/queries/__generated__/music_artists.req.gql.dart';
import '../../../graphql/queries/__generated__/music_covers.req.gql.dart';
import '../../../graphql/queries/__generated__/music_home.req.gql.dart';
import '../../../graphql/queries/__generated__/music_mixes.req.gql.dart';
import '../../../graphql/queries/__generated__/music_playlists.req.gql.dart';
import '../../../graphql/queries/__generated__/music_radio_facets.req.gql.dart';
import '../../../graphql/queries/__generated__/music_seed_search.data.gql.dart';
import '../../../graphql/queries/__generated__/music_seed_search.req.gql.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/media_session.dart';
import '../../../services/session.dart';
import '../../../services/tokens.dart';
import '../../../utils/images.dart';
import '../music_models.dart';
import '../music_service.dart';
import '../offline/music_manifest.dart';
import '../offline/music_offline.dart';
import 'car_items.dart';

class CarLibrary implements MediaLibrary {
  GraphqlService get _graphql => getIt<GraphqlService>();
  MusicService get _music => getIt<MusicService>();
  MusicOffline get _offline => getIt<MusicOffline>();
  SessionService get _session => getIt<SessionService>();

  /// Mixes as last listed, so a tap plays the one the car showed.
  final _mixes = <String, GPlayQueueSourceInput>{};

  @override
  late final ReadonlySignal<Object?> shape = computed(
    () => (_session.phase.value, _offline.online.value),
  );

  /// Waits out the app's start (the car can start it), then says whether
  /// the server's music is there to browse.
  Future<bool> _online() async {
    if (_session.phase.peek() == AppPhase.boot) {
      final settled = Completer<void>();
      final stop = effect(() {
        if (_session.phase.value != AppPhase.boot && !settled.isCompleted) {
          settled.complete();
        }
      });
      await settled.future.timeout(
        const Duration(seconds: 15),
        onTimeout: () {},
      );
      stop();
    }
    final phase = _session.phase.peek();
    if (phase != AppPhase.app && phase != AppPhase.offline) {
      throw const MediaLibraryUnavailable(
        'Open NoFlex on your phone to sign in.',
      );
    }
    return _offline.online.peek();
  }

  // ---- lists -----------------------------------------------------------------

  @override
  Future<List<MediaItem>> children(String parentId) async {
    final online = await _online();
    if (parentId == AudioService.browsableRootId) {
      return carRoot(online: online);
    }
    if (parentId == AudioService.recentRootId) {
      return online ? _recent() : const [];
    }
    final id = CarId.parse(parentId);
    if (id == null) return const [];
    final items = await switch (id.kind) {
      CarKind.home => _home(),
      CarKind.stations => _stations(),
      CarKind.playlists => _playlists(),
      CarKind.library => Future.value(_libraryTab()),
      CarKind.albums => _albums(GSortOrder.TITLE_ASC),
      CarKind.added => _albums(GSortOrder.DATE_ADDED_DESC),
      CarKind.artists => _artists(),
      CarKind.artist => _artist(id.first),
      CarKind.album => _album(id.first),
      CarKind.offlineAlbums => Future.value(_offlineAlbums()),
      CarKind.offlineArtists => Future.value(_offlineArtists()),
      CarKind.offlinePlaylists => Future.value(_offlinePlaylists()),
      CarKind.offlineArtist => Future.value(_offlineArtist(id.first)),
      CarKind.offlineAlbum => Future.value(_offlineAlbum(id.first)),
      _ => Future.value(const <MediaItem>[]),
    };
    return items.take(carListLimit).toList();
  }

  @override
  Future<MediaItem?> item(String id) async => null;

  Future<T> _run<T, V>(OperationRequest<T, V> request) async {
    try {
      return await _graphql.run(request);
    } on ServerUnreachable {
      throw const MediaLibraryUnavailable(
        'Can’t reach your server. Downloaded music plays when it’s away.',
      );
    }
  }

  /// [work]'s picture for the car, or its album's for a track ([covers]).
  Uri? _art(WorkSummary work, [Map<String, WorkSummary> covers = const {}]) {
    final cover = covers[work.parentId] ?? work;
    final url = pickImage(cover.images, ArtKind.poster);
    if (url == null) return null;
    return carArtUri(
      getIt<TokenStore>().absolute(
        sizedImage(url, carArtSize.toDouble(), height: carArtSize.toDouble()),
      ),
    );
  }

  /// The albums whose covers stand for [tracks], which carry none.
  Future<Map<String, WorkSummary>> _covers(Iterable<WorkSummary> tracks) async {
    final ids = {
      for (final track in tracks)
        if (track.images.isEmpty) ?track.parentId,
    };
    if (ids.isEmpty) return const {};
    try {
      final data = await _graphql.run(
        GMusicCoversReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.ids.addAll(ids),
        ),
      );
      return {
        for (final node in data.worksById) node.id: WorkSummary.fromCard(node),
      };
    } on Exception {
      return const {};
    }
  }

  MediaItem _trackItem(
    MusicTrack track, {
    Map<String, WorkSummary> covers = const {},
    String? group,
  }) => carPlayable(
    CarId(CarKind.track, [track.albumId ?? '', track.id]),
    track.title,
    subtitle: track.artistCredit,
    artist: track.artistCredit,
    art: _art(track.work, covers),
    duration: track.durationMs > 0
        ? Duration(milliseconds: track.durationMs)
        : null,
    group: group,
  );

  MediaItem _albumItem(MusicAlbum album) => carFolder(
    CarId(CarKind.album, [album.work.id]),
    album.work.title,
    subtitle: [
      album.artistCredit,
      if (album.year != null) '${album.year}',
    ].where((part) => part.isNotEmpty).join(' · '),
    art: _art(album.work),
  );

  /// The queue the system offers to pick up: the one played last.
  Future<List<MediaItem>> _recent() async {
    final data = await _run(
      GMusicHomeReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    );
    final queue = data.myPlayQueues.where((q) => q.length > 0).firstOrNull;
    if (queue == null) return const [];
    return [
      carPlayable(CarId(CarKind.queue, [queue.id]), queue.title),
    ];
  }

  /// Picking up where the listener left off, their mixes, and what they
  /// played last.
  Future<List<MediaItem>> _home() async {
    final (home, mixes) = await (
      _run(GMusicHomeReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly)),
      _run(GMusicMixesReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly)),
    ).wait;
    final seen = <String>{};
    final queues = [
      for (final queue in home.myPlayQueues)
        if (queue.length > 0 && seen.add('${queue.source.value}')) queue,
    ].take(4);
    final played = <String, MusicTrack>{};
    for (final node in home.recentlyPlayed.nodes) {
      if (node.kind != GWorkKind.TRACK) continue;
      final track = MusicTrack.of(node);
      played.putIfAbsent(track.id, () => track);
    }
    final recent = played.values.take(carGroupLimit).toList();
    final covers = await _covers([for (final track in recent) track.work]);
    _mixes.clear();
    final mixItems = <MediaItem>[];
    for (final mix in mixes.musicMixes) {
      if (mix.radio == null && mix.tracks.isEmpty) continue;
      if (mixItems.length == carGroupLimit) break;
      _mixes[mix.key] = mix.radio == null
          ? worksSource(mix.tracks.toList())
          : radioSource(
              mix.radio!.kind,
              seed: mix.radio!.seed,
              value: mix.radio!.value,
              seeds: mix.radio!.seeds?.toList(),
            );
      final cover = mix.artwork.firstOrNull;
      mixItems.add(
        carPlayable(
          CarId(CarKind.mix, [mix.key]),
          mix.title,
          subtitle: mix.subtitle,
          art: cover == null ? null : _art(WorkSummary.fromCard(cover)),
          group: 'Mixes for you',
        ),
      );
    }
    return [
      for (final queue in queues)
        carPlayable(
          CarId(CarKind.queue, [queue.id]),
          queue.title,
          subtitle: queue.radio ? 'Station' : '${queue.length} tracks',
          group: 'Pick up where you left off',
        ),
      ...mixItems,
      for (final track in recent)
        _trackItem(track, covers: covers, group: 'Recently played'),
    ];
  }

  /// Library radio, deep cuts, random albums, time travel, and a few
  /// stations of each kind: the moods and genres with the most music, and
  /// the last few decades.
  Future<List<MediaItem>> _stations() async {
    final data = await _run(
      GMusicRadioFacetsReq((b) => b..fetchPolicy = FetchPolicy.CacheFirst),
    );
    List<MediaItem> of(GWorkFacet facet, GRadioKind kind, String group) {
      final found = data.workFacets.where((f) => f.facet == facet).firstOrNull;
      final values = [...?found?.Gvalues]
        ..sort((a, b) => b.workCount.compareTo(a.workCount));
      return [
        for (final value in values.take(4))
          carPlayable(
            CarId(CarKind.radio, [kind.name, value.value]),
            value.label,
            group: group,
          ),
      ];
    }

    final now = DateTime.now().year ~/ 10 * 10;
    return [
      carPlayable(
        CarId(CarKind.radio, [GRadioKind.LIBRARY.name]),
        'Library radio',
        subtitle: 'Everything, mixed',
      ),
      carPlayable(
        CarId(CarKind.radio, [GRadioKind.DEEP_CUTS.name]),
        'Deep cuts',
        subtitle: 'The less-heard tracks of artists you love',
      ),
      carPlayable(
        CarId(CarKind.radio, [GRadioKind.RANDOM_ALBUM.name]),
        'Random albums',
        subtitle: 'Whole albums, back to back',
      ),
      carPlayable(
        CarId(CarKind.radio, [GRadioKind.TIME_TRAVEL.name]),
        'Time travel',
        subtitle: 'Through the decades',
      ),
      ...of(GWorkFacet.MOOD, GRadioKind.MOOD, 'Moods'),
      ...of(GWorkFacet.GENRE, GRadioKind.GENRE, 'Genres'),
      for (var decade = now; decade > now - 60; decade -= 10)
        carPlayable(
          CarId(CarKind.radio, [GRadioKind.DECADE.name, '$decade']),
          '${decade}s',
          group: 'Decades',
        ),
    ];
  }

  Future<List<MediaItem>> _playlists() async {
    final data = await _run(
      GMusicPlaylistsReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    );
    final firsts = {
      for (final list in data.playlists.nodes)
        list.id: switch (list.items.nodes.firstOrNull?.work) {
          final work? => WorkSummary.fromCard(work),
          null => null,
        },
    };
    final covers = await _covers(firsts.values.nonNulls);
    return [
      for (final list in data.playlists.nodes)
        carPlayable(
          CarId(CarKind.playlist, [list.id]),
          list.title,
          subtitle: list.smart ? 'Smart playlist' : null,
          art: switch (firsts[list.id]) {
            final first? => _art(first, covers),
            null => null,
          },
        ),
    ];
  }

  List<MediaItem> _libraryTab() => [
    carFolder(
      const CarId(CarKind.added),
      'Recently added',
      childStyle: CarStyle.grid,
    ),
    carFolder(const CarId(CarKind.albums), 'Albums', childStyle: CarStyle.grid),
    carFolder(const CarId(CarKind.artists), 'Artists'),
  ];

  Future<List<MediaItem>> _albums(GSortOrder sort) async {
    final data = await _run(
      GMusicAlbumsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.sort = sort
          ..vars.first = sort == GSortOrder.DATE_ADDED_DESC ? 24 : carListLimit,
      ),
    );
    return [
      for (final node in data.works.nodes) _albumItem(MusicAlbum.of(node)),
    ];
  }

  Future<List<MediaItem>> _artists() async {
    final data = await _run(
      GMusicArtistsReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    );
    return [
      for (final node in data.works.nodes)
        carFolder(
          CarId(CarKind.artist, [node.id]),
          node.title,
          art: _art(WorkSummary.fromCard(node)),
          childStyle: CarStyle.grid,
        ),
    ];
  }

  /// Shuffle the artist, then their albums, newest first.
  Future<List<MediaItem>> _artist(String id) async {
    final data = await _run(
      GMusicArtistPageReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.id = id,
      ),
    );
    final artist = data.work;
    return [
      carPlayable(
        CarId(CarKind.shuffleArtist, [id]),
        'Shuffle',
        subtitle: artist?.title,
        art: artist == null ? null : _art(WorkSummary.fromCard(artist)),
      ),
      for (final node in data.works.nodes) _albumItem(MusicAlbum.of(node)),
    ];
  }

  Future<List<MediaItem>> _album(String id) async {
    final data = await _run(
      GMusicAlbumPageReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.id = id,
      ),
    );
    final album = data.work;
    final cover = album == null
        ? const <String, WorkSummary>{}
        : {id: WorkSummary.fromCard(album)};
    return [
      for (final node in data.works.nodes)
        _trackItem(MusicTrack.of(node), covers: cover),
    ];
  }

  // ---- downloads ---------------------------------------------------------------

  OfflineLibrary get _kept => _offline.library.peek();

  MediaItem _offlineAlbumItem(OfflineAlbum album) => carFolder(
    CarId(CarKind.offlineAlbum, [album.id]),
    album.title,
    subtitle: album.artist,
  );

  List<MediaItem> _offlineAlbums() => [
    for (final album in _kept.albums) _offlineAlbumItem(album),
  ];

  List<MediaItem> _offlineArtists() => [
    for (final artist in _kept.artists)
      carFolder(
        CarId(CarKind.offlineArtist, [artist.id ?? artist.name]),
        artist.name,
        childStyle: CarStyle.grid,
      ),
  ];

  List<MediaItem> _offlinePlaylists() => [
    for (final source in _kept.playlists)
      carPlayable(
        CarId(CarKind.offlineSource, [source.key]),
        source.title,
        subtitle: source.subtitle.isEmpty ? null : source.subtitle,
        downloaded: true,
      ),
  ];

  List<MediaItem> _offlineArtist(String key) {
    final artist = _kept.artists
        .where((a) => (a.id ?? a.name) == key)
        .firstOrNull;
    if (artist == null) return const [];
    return [for (final album in artist.albums) _offlineAlbumItem(album)];
  }

  List<MediaItem> _offlineAlbum(String id) {
    final album = _kept.albums.where((a) => a.id == id).firstOrNull;
    if (album == null) return const [];
    return [
      for (final track in album.tracks)
        carPlayable(
          CarId(CarKind.offlineTrack, [album.id, track.id]),
          track.track.title,
          subtitle: track.track.artistCredit,
          duration: track.track.durationMs > 0
              ? Duration(milliseconds: track.track.durationMs)
              : null,
          downloaded: true,
        ),
    ];
  }

  // ---- search ------------------------------------------------------------------

  @override
  Future<List<MediaItem>> search(String query) async {
    final words = query.trim();
    if (words.isEmpty) return const [];
    if (!await _online()) {
      final found = _kept.search(words);
      return [
        for (final album in found.albums.take(carGroupLimit))
          _offlineAlbumItem(album),
        for (final track in found.tracks.take(carListLimit))
          carPlayable(
            CarId(CarKind.offlineTrack, [
              track.track.albumId ?? 'single:${track.id}',
              track.id,
            ]),
            track.track.title,
            subtitle: track.track.artistCredit,
            downloaded: true,
          ),
      ];
    }
    final data = await _seedSearch(words);
    final tracks = [for (final node in data.tracks.nodes) MusicTrack.of(node)];
    final covers = await _covers([for (final track in tracks) track.work]);
    return [
      for (final node in data.artists.nodes)
        carFolder(
          CarId(CarKind.artist, [node.id]),
          node.title,
          subtitle: 'Artist',
          art: _art(WorkSummary.fromCard(node)),
          group: 'Artists',
          childStyle: CarStyle.grid,
        ),
      for (final node in data.albums.nodes)
        carFolder(
          CarId(CarKind.album, [node.id]),
          node.title,
          subtitle: node.musicAlbum?.artistCredit,
          art: _art(WorkSummary.fromCard(node)),
          group: 'Albums',
        ),
      for (final track in tracks)
        _trackItem(track, covers: covers, group: 'Tracks'),
    ];
  }

  Future<GMusicSeedSearchData> _seedSearch(String words) => _run(
    GMusicSeedSearchReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.NetworkOnly
        ..vars.rules = (GWorkRuleGroupInputBuilder()
          ..rules = ListBuilder([
            GWorkRuleInput(
              (r) => r
                ..facet = GWorkFacet.TITLE
                ..Gvalues = ListBuilder([words]),
            ),
          ])),
    ),
  );

  @override
  Future<void> playFromSearch(
    String query,
    Map<String, dynamic>? extras,
  ) async {
    final online = await _online();
    final words = carSearchWords(query, extras);
    if (words.isEmpty) {
      // "Play some music": pick up the last queue, else library radio.
      if (!online) return _playKept(_offlineEverything());
      final recent = await _recent();
      return play(
        recent.firstOrNull?.id ??
            CarId(CarKind.radio, [GRadioKind.LIBRARY.name]).id,
      );
    }
    final found = online ? await _foundOnline(words) : _foundKept(words);
    final pick = carSearchPick(found, query, extras);
    if (pick == null) {
      throw MediaLibraryUnavailable('Nothing in your music matches “$words”.');
    }
    return play(pick.id);
  }

  Future<CarFound> _foundOnline(String words) async {
    final (data, lists) = await (
      _seedSearch(words),
      _run(GMusicPlaylistsReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly)),
    ).wait;
    final lower = words.toLowerCase();
    return CarFound(
      artists: [
        for (final node in data.artists.nodes)
          (id: CarId(CarKind.shuffleArtist, [node.id]), name: node.title),
      ],
      albums: [
        for (final node in data.albums.nodes)
          (
            id: CarId(CarKind.album, [node.id]),
            name: node.title,
            artist: node.musicAlbum?.artistCredit ?? '',
          ),
      ],
      tracks: [
        for (final node in data.tracks.nodes)
          (
            id: CarId(CarKind.track, [node.parentId ?? '', node.id]),
            name: node.title,
            artist: node.musicTrack?.artistCredit ?? '',
          ),
      ],
      playlists: [
        for (final list in lists.playlists.nodes)
          if (list.title.toLowerCase().contains(lower))
            (id: CarId(CarKind.playlist, [list.id]), name: list.title),
      ],
    );
  }

  CarFound _foundKept(String words) {
    final found = _kept.search(words);
    final lower = words.toLowerCase();
    return CarFound(
      artists: [
        for (final artist in _kept.artists)
          if (artist.name.toLowerCase().contains(lower))
            (
              id: CarId(CarKind.offlineArtist, [artist.id ?? artist.name]),
              name: artist.name,
            ),
      ],
      albums: [
        for (final album in found.albums)
          (
            id: CarId(CarKind.offlineAlbum, [album.id]),
            name: album.title,
            artist: album.artist,
          ),
      ],
      tracks: [
        for (final track in found.tracks)
          (
            id: CarId(CarKind.offlineTrack, [
              track.track.albumId ?? 'single:${track.id}',
              track.id,
            ]),
            name: track.track.title,
            artist: track.track.artistCredit,
          ),
      ],
      playlists: [
        for (final source in found.playlists)
          (id: CarId(CarKind.offlineSource, [source.key]), name: source.title),
      ],
    );
  }

  // ---- playing -----------------------------------------------------------------

  @override
  Future<void> play(String id) async {
    final parsed = CarId.parse(id);
    if (parsed == null) return;
    final music = _music;
    switch (parsed.kind) {
      case CarKind.queue:
        return music.resumeQueue(parsed.first);
      case CarKind.mix:
        final source = _mixes[parsed.first] ?? await _mixSource(parsed.first);
        if (source == null) return;
        return music.playSource(source, label: 'mix:${parsed.first}');
      case CarKind.radio:
        final kind = GRadioKind.valueOf(parsed.first);
        return music.playSource(
          radioSource(
            kind,
            value: parsed.second.isEmpty ? null : parsed.second,
          ),
          label: 'radio:${parsed.args.join(':')}',
        );
      case CarKind.playlist:
        return music.playSource(playlistSource(parsed.first));
      case CarKind.album:
        return music.playSource(albumSource(parsed.first));
      case CarKind.track:
        final album = parsed.first;
        return music.playSource(
          album.isEmpty ? worksSource([parsed.second]) : albumSource(album),
          startWorkId: parsed.second,
        );
      case CarKind.shuffleArtist:
        return music.playSource(artistSource(parsed.first), shuffle: true);
      case CarKind.offlineAlbum:
        final album = _kept.albums
            .where((a) => a.id == parsed.first)
            .firstOrNull;
        if (album != null) {
          return _playKept((title: album.title, tracks: album.tracks));
        }
      case CarKind.offlineArtist:
        final artist = _kept.artists
            .where((a) => (a.id ?? a.name) == parsed.first)
            .firstOrNull;
        if (artist != null) {
          return _playKept((
            title: artist.name,
            tracks: [for (final album in artist.albums) ...album.tracks],
          ), shuffle: true);
        }
      case CarKind.offlineTrack:
        final album = _kept.albums
            .where((a) => a.id == parsed.first)
            .firstOrNull;
        final tracks =
            album?.tracks ??
            _kept.tracks.where((t) => t.id == parsed.second).toList();
        return _playKept((
          title: album?.title ?? '',
          tracks: tracks,
        ), start: tracks.indexWhere((t) => t.id == parsed.second));
      case CarKind.offlineSource:
        final source = _offline.manifest.peek().source(parsed.first);
        if (source != null) {
          return _playKept((
            title: source.title,
            tracks: _kept.tracksOf(source),
          ));
        }
      default:
        return;
    }
  }

  Future<GPlayQueueSourceInput?> _mixSource(String key) async {
    final data = await _run(
      GMusicMixesReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    );
    final mix = data.musicMixes.where((m) => m.key == key).firstOrNull;
    if (mix == null) return null;
    return mix.radio == null
        ? worksSource(mix.tracks.toList())
        : radioSource(
            mix.radio!.kind,
            seed: mix.radio!.seed,
            value: mix.radio!.value,
            seeds: mix.radio!.seeds?.toList(),
          );
  }

  ({String title, List<StoredTrack> tracks}) _offlineEverything() =>
      (title: 'Downloads', tracks: _kept.tracks);

  Future<void> _playKept(
    ({String title, List<StoredTrack> tracks}) kept, {
    int start = 0,
    bool shuffle = false,
  }) async {
    if (kept.tracks.isEmpty) return;
    await _music.playLocal(
      [for (final track in kept.tracks) track.track],
      title: kept.title,
      start: start < 0 ? 0 : start,
      shuffle: shuffle || kept.title == 'Downloads',
    );
  }
}
