// SPDX-License-Identifier: AGPL-3.0-only
//
// Music on the device, PlexAmp's way: albums, discographies, playlists and
// hours of a station kept at the downloads' quality, following their source
// as it changes; recently streamed tracks cached to play again; and listens,
// favorites and ratings made while the server was away, told to it in order
// once it's back. The files are downloads like any other (DownloadsService
// transfers them and keeps the manifest); this keeps music's side of the
// manifest (`MusicManifest`) and plays from it through `TrackSources`.

import 'dart:async';
import 'dart:io';

import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/create_play_queue.req.gql.dart';
import '../../../graphql/queries/__generated__/delete_play_queue.req.gql.dart';
import '../../../graphql/queries/__generated__/device_download.req.gql.dart';
import '../../../graphql/queries/__generated__/music_album_head.req.gql.dart';
import '../../../graphql/queries/__generated__/music_transition.req.gql.dart';
import '../../../graphql/queries/__generated__/play_queue.req.gql.dart';
import '../../../graphql/queries/__generated__/play_queue_position.req.gql.dart';
import '../../../graphql/queries/__generated__/report_progress.req.gql.dart';
import '../../../graphql/queries/__generated__/server_info.req.gql.dart';
import '../../../graphql/queries/__generated__/set_favorite.req.gql.dart';
import '../../../graphql/queries/__generated__/set_rating.req.gql.dart';
import '../../../graphql/queries/__generated__/start_audio_session.req.gql.dart';
import '../../../graphql/queries/__generated__/track_editions.req.gql.dart';
import '../../../graphql/queries/__generated__/track_media.req.gql.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/network_service.dart';
import '../../../services/session.dart';
import '../../../services/toast_service.dart';
import '../../../services/tokens.dart';
import '../../../services/watch_state.dart';
import '../../../widgets/nf_overlays.dart';
import '../../downloads/download_models.dart';
import '../../downloads/downloads_service.dart';
import '../engine/audio_chain.dart';
import '../engine/music_engine.dart';
import '../music_models.dart';
import '../music_service.dart';
import '../music_settings.dart';
import '../track_sources.dart';
import '../waveform.dart';
import 'music_cache.dart';
import 'music_manifest.dart';

/// How often kept music is compared with its sources while online.
const refreshEvery = Duration(minutes: 30);

/// The lengths of a station offered to keep.
const stationHours = [1, 2, 4, 8];

class MusicOffline {
  MusicOffline({required this.settings});

  final MusicSettings settings;
  DownloadsService get _downloads => getIt<DownloadsService>();
  GraphqlService get _graphql => getIt<GraphqlService>();
  ToastService get _toasts => getIt<ToastService>();
  SessionService get _session => getIt<SessionService>();
  NetworkService get _network => getIt<NetworkService>();

  final _stops = <void Function()>[];
  Timer? _timer;
  var _started = false;
  var _refreshing = false;
  var _flushing = false;

  /// Sources being fetched now, by key, for their buttons.
  final keeping = signal<Set<String>>(const {});

  late final manifest = computed(() => _downloads.music.value);

  /// The music tracks downloaded, by id, whatever their state.
  late final _trackItems = computed(() {
    final known = manifest.value.tracks;
    return {
      for (final item in _downloads.items.value)
        if (known.containsKey(item.work.id) && item.partIndex == 0)
          item.work.id: item,
    };
  });

  /// Tracks whose file is whole on the device.
  late final playable = computed(
    () => {
      for (final MapEntry(:key, :value) in _trackItems.value.entries)
        if (value.isFinished) key,
    },
  );

  late final library = computed(
    () => OfflineLibrary.of(manifest.value, playable.value),
  );

  /// The kept track whose cover stands for an album or an artist.
  late final covers = computed(() {
    final lib = library.value;
    return {
      for (final album in lib.albums) album.id: album.cover.id,
      for (final artist in lib.artists)
        ?artist.id: artist.albums.first.cover.id,
    };
  });

  /// The server stopped answering while the app was open; probed until it
  /// does again.
  final away = signal(false);

  /// Whether the server can be reached, as far as the app knows.
  late final online = computed(
    () =>
        _network.online.value &&
        _session.reachable.value &&
        _session.phase.value == AppPhase.app &&
        !away.value,
  );

  Timer? _probe;

  /// The socket dropping is the first sign the server went away; a request
  /// that can't reach it settles it, and one that can brings music back.
  void _watchServer() {
    _stops.add(
      effect(() {
        final open = _graphql.socketOpen.value;
        final phase = _session.phase.value;
        untracked(() {
          _probe?.cancel();
          if (open || phase != AppPhase.app) {
            away.value = false;
            return;
          }
          _probe = Timer.periodic(const Duration(seconds: 8), (_) {
            unawaited(_ask());
          });
          unawaited(_ask());
        });
      }),
    );
  }

  Future<void> _ask() async {
    try {
      await _graphql.run(
        GServerInfoReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      away.value = false;
    } on ServerUnreachable {
      away.value = true;
    } on Exception {
      // Answered, if not well: it's there.
      away.value = false;
    }
  }

  /// Works kept as a whole (albums, artists, playlists, a track on its
  /// own), by id: what a Download button reflects.
  late final keptIds = computed(
    () => {for (final source in manifest.value.sources) ?source.id},
  );

  /// How far [key]'s tracks are: whole on the device, of all it holds.
  ({int done, int total}) progressOf(String key) {
    final source = manifest.value.source(key);
    if (source == null) return (done: 0, total: 0);
    final ready = playable.value;
    return (
      done: source.trackIds.where(ready.contains).length,
      total: source.trackIds.length,
    );
  }

  /// The kept source made from [workId], if any.
  MusicSource? sourceFor(String workId) =>
      manifest.value.sources.where((source) => source.id == workId).firstOrNull;

  /// Starts following the network: refreshes kept music and tells the
  /// server what waited for it, now, whenever it's back, and every
  /// [refreshEvery].
  void start() {
    if (_started) return;
    _started = true;
    _watchServer();
    _stops.add(
      effect(() {
        final now = online.value;
        _downloads.music.value.isEmpty;
        if (now) {
          untracked(() {
            unawaited(flushJournal());
            unawaited(refresh());
          });
        }
      }),
    );
    _timer = Timer.periodic(refreshEvery, (_) {
      if (!online.peek()) return;
      unawaited(flushJournal());
      unawaited(refresh());
    });
  }

  void dispose() {
    for (final stop in _stops) {
      stop();
    }
    _timer?.cancel();
    _probe?.cancel();
  }

  // ---- keeping ----------------------------------------------------------------

  /// Keeps a track, an album or an artist's discography.
  Future<void> keepWork(WorkSummary work, {MusicTrack? track}) {
    final kind = switch (work.kind) {
      'ALBUM' => SourceKind.album,
      'ARTIST' => SourceKind.artist,
      _ => SourceKind.works,
    };
    return _keep(
      key: kind == SourceKind.works
          ? 'track:${work.id}'
          : '${kind.name}:${work.id}',
      kind: kind,
      id: work.id,
      title: work.title,
      subtitle: switch (kind) {
        SourceKind.album => 'Album',
        SourceKind.artist => 'Discography',
        _ => track?.artistCredit ?? '',
      },
      source: switch (kind) {
        SourceKind.album => albumSource(work.id),
        SourceKind.artist => artistSource(work.id),
        _ => worksSource([work.id]),
      },
    );
  }

  /// Keeps a playlist, following it as it's edited (or, for a smart one, as
  /// it matches differently).
  Future<void> keepPlaylist(String id, String title, {bool smart = false}) =>
      _keep(
        key: 'playlist:$id',
        kind: SourceKind.playlist,
        id: id,
        title: title,
        subtitle: smart ? 'Smart playlist' : 'Playlist',
        smart: smart,
        source: playlistSource(id),
      );

  /// Keeps a fixed list of tracks, like a mix.
  Future<void> keepWorks(
    List<String> ids, {
    required String title,
    required String key,
  }) => _keep(
    key: 'list:$key',
    kind: SourceKind.works,
    title: title,
    subtitle: 'Mix',
    source: worksSource(ids),
  );

  /// Asks how long, then keeps that much of a station.
  Future<void> downloadStationPicking(
    GPlayQueueSourceInput station,
    String title,
  ) async {
    final hours = await pickOption<int>(
      title: 'Download $title',
      subtitle: 'Enough of the station for offline listening',
      options: [
        for (final hours in stationHours)
          NfOption(hours, hours == 1 ? 'An hour' : '$hours hours'),
      ],
    );
    if (hours == null) return;
    await downloadStation(station, title, Duration(hours: hours));
  }

  /// Keeps [length] of a station: its queue is made, then asked to go on
  /// (as a player nearing its end would) until it holds that much.
  Future<void> downloadStation(
    GPlayQueueSourceInput station,
    String title,
    Duration length,
  ) async {
    final hours = length.inHours;
    await _keep(
      key: 'station:${DateTime.now().microsecondsSinceEpoch}',
      kind: SourceKind.station,
      title: title,
      subtitle: hours == 1 ? 'An hour of radio' : '$hours hours of radio',
      source: station,
      targetMs: length.inMilliseconds,
    );
  }

  Future<void> _keep({
    required String key,
    required SourceKind kind,
    required String title,
    required String subtitle,
    required GPlayQueueSourceInput source,
    String? id,
    bool smart = false,
    int? targetMs,
  }) async {
    if (keeping.peek().contains(key)) return;
    final budget = _downloads.budgetBytes;
    if (budget != null && _downloads.usedBytes.peek() >= budget) {
      _toasts.show(
        'This device’s downloads are full. Remove some, or raise its '
        'budget in Settings.',
        kind: ToastKind.error,
      );
      return;
    }
    keeping.value = {...keeping.peek(), key};
    try {
      final read = targetMs == null
          ? await _tracksOf(source)
          : await _stationTracks(source, targetMs);
      final tracks = read.tracks;
      if (tracks.isEmpty) {
        _toasts.show('There’s nothing in “$title” to download yet.');
        return;
      }
      _downloads.editMusic(
        (music) => music.withSource(
          MusicSource(
            key: key,
            kind: kind,
            id: id,
            title: title,
            subtitle: subtitle,
            cover: tracks.first.id,
            trackIds: [for (final track in tracks) track.id],
            addedAt: DateTime.now(),
            refreshedAt: DateTime.now(),
            smart: smart,
          ),
        ),
      );
      _toasts.show(
        'Downloading “$title”: ${tracks.length} '
        '${tracks.length == 1 ? 'track' : 'tracks'}',
      );
      await _fetchAll(tracks);
    } on SessionExpired {
      return;
    } on Exception catch (error) {
      _toasts.show('Couldn’t download “$title”: $error', kind: ToastKind.error);
    } finally {
      keeping.value = {...keeping.peek()}..remove(key);
    }
  }

  /// Lets go of a kept source, and the tracks nothing else kept holds.
  Future<void> removeSource(String key) async {
    _downloads.editMusic(
      (music) => music.copyWith(
        sources: [
          for (final source in music.sources)
            if (source.key != key) source,
        ],
      ),
    );
    await _dropOrphans();
  }

  /// Removes everything kept for [workId].
  Future<void> removeWork(String workId) async {
    final keys = [
      for (final source in manifest.peek().sources)
        if (source.id == workId) source.key,
    ];
    for (final key in keys) {
      await removeSource(key);
    }
  }

  Future<void> _dropOrphans() async {
    final wanted = manifest.peek().wanted;
    final items = _trackItems.peek();
    for (final MapEntry(key: id, value: item) in items.entries) {
      if (wanted.contains(id)) continue;
      await _downloads.remove(item);
    }
    _downloads.editMusic(
      (music) => music.copyWith(
        tracks: {
          for (final MapEntry(:key, :value) in music.tracks.entries)
            if (wanted.contains(key)) key: value,
        },
      ),
    );
  }

  /// What [source] plays, as the server makes a queue of it: the queue is
  /// read whole, then let go.
  Future<({String title, List<MusicTrack> tracks})> _tracksOf(
    GPlayQueueSourceInput source,
  ) async {
    final made = await _graphql.run(_queueOf(source));
    final queue = made.createPlayQueue;
    try {
      return (title: queue.title, tracks: await _readQueue(queue.id));
    } finally {
      unawaited(_forget(queue.id));
    }
  }

  GCreatePlayQueueReq _queueOf(GPlayQueueSourceInput source) =>
      GCreatePlayQueueReq(
        (b) => b.vars
          ..source.replace(source)
          ..shuffle = false
          ..repeat = GRepeatMode.OFF
          ..autoplay = false,
      );

  Future<List<MusicTrack>> _readQueue(String id) async {
    final tracks = <MusicTrack>[];
    var offset = 0;
    while (true) {
      final data = await _graphql.run(
        GPlayQueueReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = id
            ..vars.offset = offset
            ..vars.first = 200,
        ),
      );
      final queue = data.playQueue;
      if (queue == null) break;
      for (final item in queue.items) {
        if (item.track case final track?) tracks.add(MusicTrack.of(track));
      }
      offset += queue.items.length;
      if (queue.items.isEmpty || offset >= queue.length) break;
    }
    return tracks;
  }

  Future<void> _forget(String queueId) async {
    try {
      await _graphql.run(GDeletePlayQueueReq((b) => b.vars.id = queueId));
    } on Exception {
      // A queue nobody plays is no harm.
    }
  }

  /// A station's tracks until they last [targetMs]. The server adds to a
  /// station as its player nears the end, so this says it's there, waits
  /// for more, and reads again.
  Future<({String title, List<MusicTrack> tracks})> _stationTracks(
    GPlayQueueSourceInput station,
    int targetMs,
  ) async {
    final made = await _graphql.run(_queueOf(station));
    final queue = made.createPlayQueue;
    try {
      var tracks = await _readQueue(queue.id);
      var still = 0;
      for (var round = 0; round < 60 && still < 3; round++) {
        if (stationTracks(tracks, targetMs).length < tracks.length ||
            _length(tracks) >= targetMs) {
          break;
        }
        final last = await _lastItem(queue.id);
        if (last == null) break;
        await _graphql.run(
          GPlayQueuePositionReq(
            (b) => b.vars
              ..id = queue.id
              ..item = last
              ..position = 0,
          ),
        );
        await Future<void>.delayed(const Duration(milliseconds: 1500));
        final more = await _readQueue(queue.id);
        still = more.length > tracks.length ? 0 : still + 1;
        tracks = more;
      }
      return (title: queue.title, tracks: stationTracks(tracks, targetMs));
    } finally {
      unawaited(_forget(queue.id));
    }
  }

  int _length(List<MusicTrack> tracks) => tracks.fold(
    0,
    (sum, track) => sum + (track.durationMs > 0 ? track.durationMs : 210000),
  );

  Future<int?> _lastItem(String queueId) async {
    final head = await _graphql.run(
      GPlayQueueReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.id = queueId
          ..vars.offset = 0
          ..vars.first = 1,
      ),
    );
    final length = head.playQueue?.length ?? 0;
    if (length == 0) return null;
    final tail = await _graphql.run(
      GPlayQueueReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.id = queueId
          ..vars.offset = length - 1
          ..vars.first = 1,
      ),
    );
    return tail.playQueue?.items.lastOrNull?.itemId;
  }

  /// Fetches [tracks] not already here, a few at a time, then the sweet
  /// fades between neighbours.
  Future<void> _fetchAll(List<MusicTrack> tracks) async {
    final held = _trackItems.peek();
    final wanted = [
      for (final track in tracks)
        if (held[track.id] case final item?
            when item.status != OfflineStatus.failed)
          null
        else
          track,
    ].nonNulls.toList();
    final albums = <String, Future<_AlbumFacts?>>{};
    var next = 0;
    Future<void> worker() async {
      while (next < wanted.length) {
        final track = wanted[next++];
        final album = track.albumId;
        final facts = album == null
            ? null
            : await (albums[album] ??= _albumFacts(album));
        try {
          await _fetchTrack(track, facts);
        } on SessionExpired {
          rethrow;
        } on Exception catch (error) {
          debugPrint('music download ${track.title}: $error');
        }
      }
    }

    await Future.wait([for (var i = 0; i < 4; i++) worker()]);
    unawaited(_planTransitions(tracks));
    unawaited(_readWaveforms(wanted));
  }

  Future<Waveform?> _waveformOf(
    String editionId,
    String mediaFileId,
    ServerRef? server,
  ) async {
    try {
      return await askWaveform(editionId, mediaFileId, server: server);
    } on Exception {
      return null;
    }
  }

  /// The waveforms the first ask found unread: the server has read them
  /// since, so they're asked for once more and kept with their tracks.
  Future<void> _readWaveforms(List<MusicTrack> tracks) async {
    final missing = [
      for (final track in tracks)
        if (manifest.peek().tracks[track.id] case final stored?
            when stored.waveform == null)
          track,
    ];
    if (missing.isEmpty) return;
    await Future<void>.delayed(waveformReadTime);
    for (final track in missing) {
      final stored = manifest.peek().tracks[track.id];
      if (stored == null || stored.waveform != null) continue;
      try {
        final editions = await _graphql.run(
          GTrackEditionsReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.CacheFirst
              ..vars.id = track.id,
          ),
          server: track.work.server,
        );
        final edition = editions.editions.firstOrNull;
        if (edition == null) continue;
        final waveform = await _waveformOf(
          edition.id,
          stored.mediaFileId,
          track.work.server,
        );
        if (waveform != null) keepWaveform(track.id, waveform);
      } on Exception {
        // The bar draws plain without one.
      }
    }
  }

  /// Keeps [waveform] with [trackId], if it's kept without one.
  void keepWaveform(String trackId, Waveform waveform) {
    final stored = manifest.peek().tracks[trackId];
    if (stored == null || stored.waveform != null) return;
    _downloads.editMusic(
      (music) => music.copyWith(
        tracks: {...music.tracks, trackId: stored.withWaveform(waveform)},
      ),
    );
  }

  Future<_AlbumFacts?> _albumFacts(String albumId) async {
    try {
      final data = await _graphql.run(
        GMusicAlbumHeadReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.id = albumId,
        ),
      );
      final work = data.work;
      if (work == null) return null;
      final album = MusicAlbum.of(work);
      return (
        title: album.work.title,
        artist: album.artistCredit,
        artistId: album.work.parentId,
        year: album.year,
      );
    } on Exception {
      return null;
    }
  }

  /// Downloads one track at the downloads' quality: its file as stored when
  /// that's what the tier asks for, else the server's encode, with what's
  /// needed to play it as online.
  Future<void> _fetchTrack(MusicTrack track, _AlbumFacts? album) async {
    final quality = settings.prefs.peek().downloadQuality;
    final server = track.work.server;
    final editions = await _graphql.run(
      GTrackEditionsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.CacheFirst
          ..vars.id = track.id,
      ),
      server: server,
    );
    final edition = editions.editions.firstOrNull;
    if (edition == null) return;
    final media = await _graphql.run(
      GTrackMediaReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.edition = edition.id,
      ),
      server: server,
    );
    final files = media.mediaFiles.toList()
      ..sort((a, b) => a.partIndex.compareTo(b.partIndex));
    final file = files.firstOrNull;
    if (file == null) return;
    final started = await _graphql.run(
      GStartAudioSessionReq(
        (b) => b.vars
          ..media = file.id
          ..capabilities.replace(noVideoCapabilities)
          ..audio.replace(audioOptions(quality)),
      ),
      server: server,
    );
    final delivery = started.startPlaybackSession.audio;
    if (delivery == null) return;
    // The file as stored comes through deviceDownload, whose link outlasts
    // a wait for Wi-Fi; a remux or encode only exists as the session's.
    var url = delivery.url;
    if (delivery.route == GAudioRoute.DIRECT) {
      try {
        final kept = await _graphql.run(
          GDeviceDownloadReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.device = _session.identity.id
              ..vars.media = file.id,
          ),
          server: server,
        );
        final download = kept.deviceDownload;
        if (download != null && !download.optimized) url = download.url;
      } on ApiError {
        // The session's link serves as well while it lasts.
      }
    }
    final loudness = file.loudness;
    final stored = StoredTrack(
      track: track,
      mediaFileId: file.id,
      quality: quality.name,
      delivery: delivery.toJson(),
      trackGainDb: loudness?.trackGainDb,
      albumGainDb: loudness?.albumGainDb,
      truePeakDb: loudness?.truePeakDb,
      albumTruePeakDb: loudness?.albumTruePeakDb,
      albumTitle: album?.title ?? '',
      albumArtist: album?.artist ?? '',
      albumArtistId: album?.artistId,
      albumYear: album?.year,
      // The first ask sets the server reading it; _readWaveforms asks again.
      waveform: await _waveformOf(edition.id, file.id, server),
    );
    _downloads.editMusic(
      (music) => music.copyWith(tracks: {...music.tracks, track.id: stored}),
    );
    final accepted = await _downloads.keepFile(
      WantedFile(
        work: track.work,
        partIndex: 0,
        url: url,
        // Counted once it's here: an encode's size isn't known before.
        sizeBytes: 0,
        extension: audioExtension(delivery.container),
      ),
      mediaId: file.id,
    );
    if (!accepted) throw ApiError(downloadStartError);
  }

  /// The server's sweet fades between neighbouring [tracks], kept so they
  /// fade offline as online.
  Future<void> _planTransitions(List<MusicTrack> tracks) async {
    final prefs = settings.prefs.peek();
    if (!prefs.sweetFades) return;
    final known = manifest.peek();
    for (var i = 0; i + 1 < tracks.length; i++) {
      final from = known.tracks[tracks[i].id]?.mediaFileId;
      final to = known.tracks[tracks[i + 1].id]?.mediaFileId;
      if (from == null || to == null) continue;
      final key = transitionKey(from, to, prefs.maxOverlapMs);
      if (manifest.peek().transitions.containsKey(key)) continue;
      try {
        final data = await _graphql.run(
          GMusicTransitionReq(
            (b) => b.vars
              ..from = from
              ..to = to
              ..maxOverlapMs = prefs.maxOverlapMs,
          ),
        );
        final plan = data.musicTransition;
        if (plan == null) continue;
        recordTransition(
          from,
          to,
          prefs.maxOverlapMs,
          StoredTransition(
            sweet: plan.mode == GTransitionMode.SWEET,
            outgoingEndMs: plan.outgoingEndMs,
            fadeOutStartMs: plan.fadeOutStartMs,
            incomingStartMs: plan.incomingStartMs,
            fadeInMs: plan.fadeInMs,
            overlapMs: plan.overlapMs,
          ),
        );
      } on Exception {
        return;
      }
    }
  }

  /// Keeps a transition the server planned, for kept tracks only.
  void recordTransition(
    String from,
    String to,
    int maxOverlapMs,
    StoredTransition plan,
  ) {
    final kept = {
      for (final track in manifest.peek().tracks.values) track.mediaFileId,
    };
    if (!kept.contains(from) || !kept.contains(to)) return;
    _downloads.editMusic(
      (music) => music.copyWith(
        transitions: {
          ...music.transitions,
          transitionKey(from, to, maxOverlapMs): plan,
        },
      ),
    );
  }

  /// How two kept tracks join while the server is away.
  EngineJoin? storedJoin(String from, String to, int maxOverlapMs) {
    final plan = manifest
        .peek()
        .transitions[transitionKey(from, to, maxOverlapMs)];
    if (plan == null || !plan.sweet) return null;
    return CrossfadeJoin(
      outgoingEndMs: plan.outgoingEndMs,
      fadeOutStartMs: plan.fadeOutStartMs,
      incomingStartMs: plan.incomingStartMs,
      fadeInMs: plan.fadeInMs,
      overlapMs: plan.overlapMs,
    );
  }

  // ---- following sources ------------------------------------------------------------

  /// Compares each kept source with what it holds now: new tracks are
  /// fetched, ones it lost go, and downloads that failed are tried again.
  Future<void> refresh() async {
    if (_refreshing || !online.peek()) return;
    final music = manifest.peek();
    if (music.sources.isEmpty) return;
    _refreshing = true;
    try {
      final fresh = <String, List<String>>{};
      final found = <String, MusicTrack>{};
      for (final source in music.sources) {
        if (!source.follows) continue;
        final input = switch (source.kind) {
          SourceKind.album => albumSource(source.id!),
          SourceKind.artist => artistSource(source.id!),
          _ => playlistSource(source.id!),
        };
        try {
          final read = await _tracksOf(input);
          fresh[source.key] = [for (final track in read.tracks) track.id];
          for (final track in read.tracks) {
            found[track.id] = track;
          }
        } on ApiError catch (error) {
          // A source that's gone holds nothing now.
          debugPrint('music refresh ${source.title}: $error');
          if (error.message.contains('not found')) fresh[source.key] = const [];
        } on Exception catch (error) {
          debugPrint('music refresh ${source.title}: $error');
        }
      }
      final items = _trackItems.peek();
      final plan = planRefresh(
        music.sources,
        fresh,
        held: items.keys.toSet(),
        failed: {
          for (final MapEntry(:key, :value) in items.entries)
            if (value.status == OfflineStatus.failed) key,
        },
        now: DateTime.now(),
      );
      _downloads.editMusic((music) => music.copyWith(sources: plan.sources));
      if (plan.drop.isNotEmpty) await _dropOrphans();
      final fetch = [
        for (final id in plan.fetch)
          found[id] ?? manifest.peek().tracks[id]?.track,
      ].nonNulls.toList();
      if (fetch.isNotEmpty) {
        // A failed download is fetched again from the start.
        for (final track in fetch) {
          final item = items[track.id];
          if (item != null && item.status == OfflineStatus.failed) {
            await _downloads.remove(item);
          }
        }
        await _fetchAll(fetch);
      }
    } on Exception catch (error) {
      debugPrint('music refresh: $error');
    } finally {
      _refreshing = false;
    }
  }

  // ---- while the server is away -----------------------------------------------------

  /// Reports a listen's progress, or keeps it for the server in order when
  /// it can't be reached (or earlier reports are still waiting).
  Future<void> report(
    WorkSummary work,
    int positionMs,
    GPlaybackState state,
    ActiveProfile profile,
  ) async {
    final entry = JournalEntry(
      kind: JournalKind.progress,
      workId: work.id,
      serverId: work.server?.id,
      at: DateTime.now(),
      state: state.name,
      positionMs: positionMs,
    );
    if (manifest.peek().journal.isEmpty && online.peek()) {
      try {
        await _send(entry, profile: profile);
        return;
      } on ApiError {
        return;
      } on SessionExpired {
        return;
      } on ServerUnreachable {
        away.value = true;
      } on Exception {
        // Kept below.
      }
    }
    _keepForLater(entry);
  }

  /// Sets a favorite, kept for the server while it's away.
  Future<void> setFavorite(WorkSummary work, bool favorite) async {
    final watch = getIt<WatchStateService>();
    final before = watch.of(work);
    watch.set(work.id, before.copyWith(favorite: favorite));
    await _changeOrKeep(
      JournalEntry(
        kind: JournalKind.favorite,
        workId: work.id,
        serverId: work.server?.id,
        at: DateTime.now(),
        favorite: favorite,
      ),
      undo: () => watch.set(work.id, before),
    );
  }

  /// Rates out of 10 (null clears), kept for the server while it's away.
  Future<void> rate(WorkSummary work, double? rating) => _changeOrKeep(
    JournalEntry(
      kind: JournalKind.rating,
      workId: work.id,
      serverId: work.server?.id,
      at: DateTime.now(),
      rating: rating,
    ),
    success: rating == null ? 'Rating cleared' : 'Rated',
  );

  Future<void> _changeOrKeep(
    JournalEntry entry, {
    void Function()? undo,
    String? success,
  }) async {
    if (manifest.peek().journal.isEmpty && online.peek()) {
      try {
        await _send(entry);
        if (success != null) _toasts.show(success);
        return;
      } on ApiError catch (error) {
        undo?.call();
        _toasts.show(error.message, kind: ToastKind.error);
        return;
      } on SessionExpired {
        return;
      } on Exception {
        // Kept below.
      }
    }
    _keepForLater(entry);
    _toasts.show('Saved here. Your server hears of it once it’s back.');
  }

  void _keepForLater(JournalEntry entry) {
    if (_downloads.accountId == null) return;
    _downloads.editMusic(
      (music) => music.copyWith(journal: appendToJournal(music.journal, entry)),
    );
  }

  Future<void> _send(JournalEntry entry, {ActiveProfile? profile}) async {
    final server = entry.serverId == null
        ? null
        : _session.connectedServers
              .peek()
              .where((server) => server.id == entry.serverId)
              .firstOrNull;
    if (entry.serverId != null && server == null) {
      throw const ServerUnreachable();
    }
    switch (entry.kind) {
      case JournalKind.progress:
        await _graphql.run(
          GReportProgressReq((b) {
            if (profile != null) b.context = profileRequest(profile);
            b.vars
              ..id = entry.workId
              ..position = entry.positionMs
              ..state = GPlaybackState.valueOf(entry.state ?? 'STOPPED');
          }),
          server: server,
        );
      case JournalKind.favorite:
        await _graphql.run(
          GSetFavoriteReq(
            (b) => b.vars
              ..id = entry.workId
              ..favorite = entry.favorite ?? false,
          ),
          server: server,
        );
      case JournalKind.rating:
        await _graphql.run(
          GSetRatingReq(
            (b) => b.vars
              ..id = entry.workId
              ..rating = entry.rating,
          ),
          server: server,
        );
    }
  }

  /// Tells the server, in order, what happened while it was away. Each
  /// listen goes as it was heard, PLAYING to STOPPED, so it counts as a
  /// play; one the server refuses is let go, and one it can't hear yet
  /// waits with everything after it.
  Future<void> flushJournal({
    Duration gap = const Duration(milliseconds: 20),
  }) async {
    if (_flushing) return;
    _flushing = true;
    try {
      await replayJournal(
        () => online.peek() ? manifest.peek().journal.firstOrNull : null,
        send: (entry) async {
          try {
            await _send(entry);
            return true;
          } on ApiError catch (error) {
            debugPrint('music journal: let go of ${entry.workId}: $error');
            return true;
          } on Exception {
            return false;
          }
        },
        done: (entry) => _downloads.editMusic(
          (music) => music.copyWith(
            journal: [
              for (final each in music.journal)
                if (!identical(each, entry)) each,
            ],
          ),
        ),
        gap: gap,
      );
    } finally {
      _flushing = false;
    }
  }

  // ---- playing from the device ------------------------------------------------------

  MusicCache? _cache;
  String? _cacheAccount;

  Future<MusicCache?> _cacheNow() async {
    final account = _downloads.accountId;
    if (account == null) return null;
    if (_cache != null && _cacheAccount == account) return _cache;
    final base = await getApplicationCacheDirectory();
    final cache = MusicCache(
      Directory(p.join(base.path, 'music-cache', account)),
    );
    await cache.load();
    _cache = cache;
    _cacheAccount = account;
    return cache;
  }

  /// [track] from this device: its download, else a cached copy at
  /// [quality] or better; null when neither is here.
  Future<PreparedTrack?> fromDevice(
    MusicTrack track,
    GAudioQuality quality,
  ) async {
    final stored = manifest.peek().tracks[track.id];
    final item = _trackItems.peek()[track.id];
    if (stored != null && item != null && item.isFinished) {
      final path = await _downloads.localPathOf(item);
      if (path != null && File(path).existsSync()) {
        return preparedFrom(stored, path, track: track);
      }
    }
    final cache = await _cacheNow();
    final cached = cache?.lookup(track.id, quality);
    final facts = cache?.storedFor(track.id);
    if (cached != null && facts != null) {
      return preparedFrom(facts, cached, track: track);
    }
    return null;
  }

  /// Keeps a streamed track's whole copy in the cache once it's played.
  Future<void> cacheCopy(
    PreparedTrack prepared,
    String path,
    GAudioQuality quality, {
    Set<String> keep = const {},
  }) async {
    final budget = settings.prefs.peek().cacheBytes;
    final delivery = prepared.delivery;
    if (budget <= 0 || delivery == null) return;
    if (manifest.peek().tracks.containsKey(prepared.track.id)) return;
    final cache = await _cacheNow();
    final loudness = prepared.loudness;
    await cache?.adopt(
      path,
      StoredTrack(
        track: prepared.track,
        mediaFileId: prepared.mediaFileId,
        quality: quality.name,
        delivery: delivery.toJson(),
        trackGainDb: loudness.measured ? loudness.trackGainDb : null,
        albumGainDb: loudness.measured ? loudness.albumGainDb : null,
        truePeakDb: loudness.measured ? loudness.trackPeakDb : null,
        albumTruePeakDb: loudness.measured ? loudness.albumPeakDb : null,
      ),
      budgetBytes: budget,
      keep: keep,
    );
  }

  /// Lets the cache go down to the budget, as it's lowered.
  Future<void> trimCache() async {
    final cache = await _cacheNow();
    await cache?.trim(settings.prefs.peek().cacheBytes);
  }

  /// What of [source] is on the device, for playing while the server is
  /// away.
  Future<({String title, List<MusicTrack> tracks})?> fallback(
    GPlayQueueSourceInput source,
    String? startWorkId,
  ) async {
    final lib = library.peek();
    List<MusicTrack> of(Iterable<StoredTrack> stored) => [
      for (final track in stored) track.track,
    ];
    if (source.album case final id?) {
      final album = lib.albums.where((a) => a.id == id).firstOrNull;
      return album == null
          ? null
          : (title: album.title, tracks: of(album.tracks));
    }
    if (source.artist case final id?) {
      final artist = lib.artists.where((a) => a.id == id).firstOrNull;
      if (artist == null) return null;
      return (
        title: artist.name,
        tracks: [for (final album in artist.albums) ...of(album.tracks)],
      );
    }
    if (source.playlist case final id?) {
      final kept = manifest.peek().source('playlist:$id');
      return kept == null
          ? null
          : (title: kept.title, tracks: of(lib.tracksOf(kept)));
    }
    // A station the server would make is made from what's here instead.
    if (source.radio case final radio?) {
      if (lib.tracks.isEmpty) return null;
      return offlineRadio(
        lib,
        seedId: radio.seed ?? radio.seeds?.firstOrNull,
        decade: radio.kind == GRadioKind.DECADE
            ? int.tryParse(radio.value ?? '')
            : null,
      );
    }
    if (source.works case final ids?) {
      final byId = {for (final track in lib.tracks) track.id: track};
      final tracks = <MusicTrack>[];
      for (final id in ids) {
        if (byId[id] case final track?) {
          tracks.add(track.track);
          continue;
        }
        final album = lib.albums.where((a) => a.id == id).firstOrNull;
        if (album != null) tracks.addAll(of(album.tracks));
      }
      return (
        title: tracks.length == 1 ? tracks.first.title : 'Downloads',
        tracks: tracks,
      );
    }
    return null;
  }
}

typedef _AlbumFacts = ({
  String title,
  String artist,
  String? artistId,
  int? year,
});

/// A file's extension for the container a delivery comes in.
String audioExtension(GAudioContainer container) => switch (container) {
  GAudioContainer.FLAC => 'flac',
  GAudioContainer.OGG => 'ogg',
  GAudioContainer.MP3 => 'mp3',
  GAudioContainer.M4A => 'm4a',
  GAudioContainer.ADTS => 'aac',
  GAudioContainer.WAV => 'wav',
  GAudioContainer.MATROSKA => 'mka',
  _ => 'audio',
};

/// A kept track, ready to play from [path] as it would online: the same
/// gapless trim, loudness and delivery.
PreparedTrack preparedFrom(
  StoredTrack stored,
  String path, {
  MusicTrack? track,
}) {
  final delivery = AudioDelivery.fromJson(stored.delivery);
  final playing = track ?? stored.track;
  final trim = delivery == null
      ? (offsetSec: 0.0, endSec: null)
      : gaplessTrim(
          container: delivery.container.name,
          sampleRate: delivery.sampleRate,
          encoderDelaySamples: delivery.encoderDelaySamples,
          durationSamples: delivery.durationSamples,
        );
  final samples = delivery?.durationSamples;
  return PreparedTrack(
    track: playing,
    mediaFileId: stored.mediaFileId,
    url: path,
    delivery: delivery,
    loudness: loudnessOf(
      playing,
      trackGainDb: stored.trackGainDb,
      albumGainDb: stored.albumGainDb,
      truePeakDb: stored.truePeakDb,
      albumTruePeakDb: stored.albumTruePeakDb,
    ),
    durationMs: samples != null && delivery!.sampleRate > 0
        ? samples * 1000 ~/ delivery.sampleRate
        : playing.durationMs,
    server: playing.work.server,
    offsetSec: trim.offsetSec,
    endSec: trim.endSec,
  );
}

/// Tracks from the device first: a download, then a cached copy, then the
/// server, whose copies are cached as they finish playing.
class OfflineTrackSources implements TrackSources {
  OfflineTrackSources(this._offline, {ServerTrackSources? server})
    : _server = server ?? ServerTrackSources();

  final MusicOffline _offline;
  final ServerTrackSources _server;

  /// The tier each open session was asked at, for the cache.
  final _asked = <String, GAudioQuality>{};

  @override
  Future<PreparedTrack> prepare(MusicTrack track, GAudioQuality quality) async {
    final here = await _offline.fromDevice(track, quality);
    if (here != null) return here;
    final ready = await _server.prepare(track, quality);
    if (ready.sessionId case final id?) _asked[id] = quality;
    return ready;
  }

  @override
  PreparedTrack freshest(PreparedTrack prepared) =>
      prepared.sessionId == null ? prepared : _server.freshest(prepared);

  @override
  Future<void> release(PreparedTrack prepared) async {
    final id = prepared.sessionId;
    if (id == null) return;
    final quality = _asked.remove(id);
    final copy = _server.copyOf(prepared);
    if (copy != null && quality != null) {
      await _offline.cacheCopy(prepared, copy, quality);
    }
    await _server.release(prepared);
  }
}

/// Wires music to what's kept on the device: where tracks come from, where
/// listens go, and what plays when the server is away.
MusicService musicWithOffline(MusicOffline offline) {
  final music = MusicService(
    sources: OfflineTrackSources(offline),
    settings: offline.settings,
    report: offline.report,
  );
  music
    ..offlineFallback = offline.fallback
    ..toggleFavorite = ((work) => offline.setFavorite(
      work,
      !getIt<WatchStateService>().of(work).favorite,
    ))
    ..storedJoin = offline.storedJoin
    ..onTransition = (from, to, maxOverlapMs, join) =>
        offline.recordTransition(from, to, maxOverlapMs, switch (join) {
          CrossfadeJoin() => StoredTransition(
            sweet: true,
            outgoingEndMs: join.outgoingEndMs,
            fadeOutStartMs: join.fadeOutStartMs,
            incomingStartMs: join.incomingStartMs,
            fadeInMs: join.fadeInMs,
            overlapMs: join.overlapMs,
          ),
          _ => const StoredTransition(sweet: false),
        });
  offline.start();
  return music;
}

/// The playing track's waveform, from its download when it's kept, and
/// kept with it when it's read.
TrackWaveforms waveformsWithOffline(MusicOffline offline) => TrackWaveforms()
  ..stored = ((trackId) => offline.manifest.peek().tracks[trackId]?.waveform)
  ..onRead = offline.keepWaveform;
