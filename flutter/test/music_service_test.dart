// SPDX-License-Identifier: AGPL-3.0-only
//
// MusicService with a stand-in engine and server: which track plays, what it
// hands the engine next and how the two join, what it tells the server as
// it moves on, and how leveling's gain is chosen.

import 'dart:async';

import 'package:ferry/ferry.dart' show OperationRequest;
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/music/engine/audio_chain.dart';
import 'package:noflex/features/music/engine/music_engine.dart';
import 'package:noflex/features/music/music_models.dart';
import 'package:noflex/features/music/music_service.dart';
import 'package:noflex/features/music/music_settings.dart';
import 'package:noflex/features/music/track_sources.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/__generated__/create_play_queue.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/create_play_queue.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/music_transition.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/music_transition.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/play_queue_position.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/report_progress.req.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/playback_focus.dart';
import 'package:noflex/services/toast_service.dart';
import 'package:noflex/services/tokens.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

Map<String, dynamic> _track(int n) => {
  '__typename': 'Work',
  'id': 't$n',
  'kind': 'TRACK',
  'parentId': 'album',
  'libraryId': 'l',
  'title': 'Track $n',
  'year': null,
  'communityRating': null,
  'indexNumber': n,
  'indexEnd': null,
  'parentIndex': 1,
  'runtimeMs': 200000,
  'indexing': null,
  'externalIds': <Object>[],
  'images': <Object>[],
  'userData': null,
  'musicTrack': {
    '__typename': 'MusicTrack',
    'artistCredit': 'Someone',
    'discTotal': 1,
    'hasLyrics': false,
    'replayGain': {
      '__typename': 'ReplayGainTags',
      'trackGainDb': null,
      'trackPeak': null,
      'albumGainDb': null,
      'albumPeak': null,
    },
    'artists': <Object>[],
  },
};

Map<String, dynamic> _queue({String source = 'album', int length = 3}) => {
  '__typename': 'PlayQueue',
  'id': 'q',
  'title': 'An album',
  'source': {source: 'album'},
  'shuffle': false,
  'repeat': 'OFF',
  'autoplay': false,
  'radio': false,
  'dj': null,
  'currentItemId': 101,
  'currentIndex': 0,
  'positionMs': 0,
  'version': 1,
  'length': length,
  'updatedAt': '2026-12-09T00:00:00Z',
  'items': [
    for (var i = 0; i < length; i++)
      {
        '__typename': 'PlayQueueEntry',
        'itemId': 101 + i,
        'index': i,
        'origin': 'SOURCE',
        'hidden': false,
        'track': _track(i + 1),
      },
  ],
};

class _Graphql extends Fake implements GraphqlService {
  var mode = 'SWEET';
  var source = 'album';
  final transitions = <(String, String)>[];
  final reports = <(String, int, GPlaybackState)>[];
  final positions = <(int, int)>[];

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    switch (request) {
      case GCreatePlayQueueReq():
        return GCreatePlayQueueData.fromJson({
              'createPlayQueue': _queue(source: source),
            })!
            as TData;
      case GMusicTransitionReq(:final vars):
        transitions.add((vars.from, vars.to));
        return GMusicTransitionData.fromJson({
              'musicTransition': {
                '__typename': 'TransitionPlan',
                'mode': mode,
                'outgoingEndMs': 198000,
                'fadeOutStartMs': 192000,
                'incomingStartMs': 400,
                'fadeInMs': 1500,
                'overlapMs': 6000,
              },
            })!
            as TData;
      case GReportProgressReq(:final vars):
        reports.add((vars.id, vars.position, vars.state));
      case GPlayQueuePositionReq(:final vars):
        positions.add((vars.item, vars.position));
    }
    throw const ServerUnreachable();
  }
}

class _Sources implements TrackSources {
  final released = <String>[];
  final _held = <String, Completer<void>>{};

  /// Keeps [trackId] from being ready until the result is completed.
  Completer<void> hold(String trackId) => _held[trackId] = Completer();

  @override
  Future<PreparedTrack> prepare(MusicTrack track, GAudioQuality quality) async {
    await _held[track.id]?.future;
    return _ready(track);
  }

  PreparedTrack _ready(MusicTrack track) => PreparedTrack(
    track: track,
    mediaFileId: 'm-${track.id}',
    sessionId: 's-${track.id}',
    url: 'http://server/${track.id}.opus',
    loudness: const TrackLoudness(
      trackGainDb: -5,
      albumGainDb: -3,
      trackPeakDb: -2,
      albumPeakDb: -1.5,
      measured: true,
    ),
    durationMs: 199000,
  );

  @override
  PreparedTrack freshest(PreparedTrack prepared) => prepared;

  @override
  Future<void> release(PreparedTrack prepared) async =>
      released.add(prepared.track.id);
}

class _Engine implements MusicEngine {
  final started = <(EngineTrack, int)>[];
  final nexts = <(EngineTrack?, EngineJoin)>[];
  final seeks = <int>[];

  final _key = signal<String?>(null);
  final _position = signal(0);
  final _playing = signal(false);

  @override
  ReadonlySignal<String?> get currentKey => _key;
  @override
  ReadonlySignal<int> get positionMs => _position;
  @override
  ReadonlySignal<bool> get playing => _playing;
  @override
  final buffering = signal(false);
  @override
  final bufferedMs = signal(0);
  @override
  final fading = signal(false);
  @override
  final ended = signal(false);
  @override
  final output = signal<OutputParams?>(null);
  @override
  final error = signal<String?>(null);

  /// The engine reaching the next track it was given.
  void advance() => batch(() {
    _key.value = nexts.last.$1!.key;
    _position.value = 0;
  });

  @override
  Future<void> start(
    EngineTrack track, {
    int positionMs = 0,
    bool play = true,
  }) async {
    started.add((track, positionMs));
    batch(() {
      _key.value = track.key;
      _position.value = positionMs;
      _playing.value = play;
    });
  }

  @override
  Future<void> setNext(EngineTrack? track, EngineJoin join) async =>
      nexts.add((track, join));

  @override
  Future<void> play() async => _playing.value = true;
  @override
  Future<void> pause() async => _playing.value = false;
  @override
  Future<void> seek(int ms) async {
    seeks.add(ms);
    _position.value = ms;
  }

  void at(int ms) => _position.value = ms;

  @override
  Future<void> setVolume(double volume) async {}
  @override
  Future<void> setEqualizer(EqSettings eq) async {}
  @override
  Future<void> setOutput(OutputConfig config) async {}
  @override
  Future<List<AudioOutput>> outputs() async => const [];
  @override
  Future<void> stop() async => _key.value = null;
  @override
  Future<void> dispose() async {}
}

Future<void> _settle() async {
  for (var i = 0; i < 20; i++) {
    await Future<void>.delayed(Duration.zero);
  }
}

void main() {
  late _Graphql graphql;
  late _Sources sources;
  late _Engine engine;
  late MusicSettings settings;
  late MusicService music;

  setUp(() async {
    SharedPreferences.setMockInitialValues({});
    graphql = _Graphql();
    sources = _Sources();
    engine = _Engine();
    final tokens = TokenStore()..activeId.value = 'vera';
    getIt
      ..registerSingleton(tokens)
      ..registerSingleton<GraphqlService>(graphql)
      ..registerSingleton(ToastService())
      ..registerSingleton(PlaybackFocus());
    settings = MusicSettings();
    await _settle();
    music = MusicService(
      engine: () => engine,
      sources: sources,
      settings: settings,
      followQueue: false,
      showSession: (_) async => null,
    );
  });

  tearDown(() async {
    await music.dispose();
    await getIt.reset();
  });

  test('a new queue plays its first track and lines up a sweet fade', () async {
    await music.playSource(albumSource('album'));
    await _settle();
    expect(engine.started.single.$1.url, 'http://server/t1.opus');
    expect(music.currentTrack.value?.id, 't1');
    expect(graphql.transitions, [('m-t1', 'm-t2')]);
    final (next, join) = engine.nexts.last;
    expect(next?.url, 'http://server/t2.opus');
    expect(join, isA<CrossfadeJoin>());
    final fade = join as CrossfadeJoin;
    expect(fade.startAtMs, 192000);
    expect(fade.incomingStartMs, 400);
  });

  test(
    'an album in order is leveled by album gain, a playlist by track',
    () async {
      await music.playSource(albumSource('album'));
      await _settle();
      expect(engine.started.single.$1.gainDb, -3);
      await music.close();
      graphql.source = 'playlist';
      await music.playSource(playlistSource('p'));
      await _settle();
      expect(engine.started.last.$1.gainDb, -5);
    },
  );

  test('the server’s gapless plan joins in one player', () async {
    graphql.mode = 'GAPLESS';
    await music.playSource(albumSource('album'));
    await _settle();
    expect(engine.nexts.last.$2, isA<GaplessJoin>());
  });

  test('without sweet fades nothing asks for a plan', () async {
    settings.update((prefs) => prefs.copyWith(sweetFades: false));
    await music.playSource(albumSource('album'));
    await _settle();
    expect(graphql.transitions, isEmpty);
    expect(engine.nexts.last.$2, isA<GaplessJoin>());
  });

  test('bit-perfect plays every sample as it is', () async {
    settings.update(
      (prefs) => prefs.copyWith(output: const OutputConfig(bitPerfect: true)),
    );
    await music.playSource(albumSource('album'));
    await _settle();
    expect(engine.started.single.$1.gainDb, isNull);
    expect(engine.nexts.last.$2, isA<GaplessJoin>());
  });

  test('moving on tells the server and lines up the one after', () async {
    await music.playSource(albumSource('album'));
    await _settle();
    engine.advance();
    await _settle();
    expect(music.currentTrack.value?.id, 't2');
    expect(graphql.reports, contains(('t1', 199000, GPlaybackState.STOPPED)));
    expect(graphql.positions.last, (102, 0));
    expect(engine.nexts.last.$1?.url, 'http://server/t3.opus');
    expect(graphql.transitions.last, ('m-t2', 'm-t3'));
  });

  test('previous restarts a track a few seconds in, else goes back', () async {
    await music.playSource(albumSource('album'));
    await _settle();
    engine.advance();
    await _settle();
    engine.at(12000);
    await music.previous();
    expect(engine.seeks.last, 0);
    expect(music.currentTrack.value?.id, 't2');
    engine.at(1000);
    await music.previous();
    await _settle();
    expect(music.currentTrack.value?.id, 't1');
    expect(engine.started.last.$1.url, 'http://server/t1.opus');
  });

  test('next skips ahead and reports where it left', () async {
    await music.playSource(albumSource('album'));
    await _settle();
    engine.at(42000);
    await music.next();
    await _settle();
    expect(music.currentTrack.value?.id, 't2');
    expect(graphql.reports, contains(('t1', 42000, GPlaybackState.STOPPED)));
    expect(graphql.positions.last, (102, 0));
  });

  test('a skip shows the next track from its start, never where the last '
      'one was', () async {
    final t3 = sources.hold('t3');
    await music.playSource(albumSource('album'));
    await _settle();
    engine.at(42000);
    expect(music.position.value, 42000);
    unawaited(music.skipTo(103));
    await _settle();
    expect(music.currentTrack.value?.id, 't3');
    expect(music.position.value, 0);
    // The engine sounds the track being left until t3 is ready.
    engine.at(43000);
    await _settle();
    expect(music.position.value, 0);
    expect(music.prepared.value, isNull);
    t3.complete();
    await _settle();
    expect(engine.started.last.$1.url, 'http://server/t3.opus');
    expect(music.prepared.value?.track.id, 't3');
    engine.at(1500);
    expect(music.position.value, 1500);
  });

  test('a gapless move shows the next track’s file and gain with it', () async {
    await music.playSource(albumSource('album'));
    await _settle();
    final next = engine.nexts.last.$1!;
    engine.advance();
    expect(music.currentTrack.value?.id, 't2');
    expect(music.prepared.value?.track.id, 't2');
    expect(music.gainDb.value, next.gainDb);
  });

  test('closing lets go of every prepared track', () async {
    await music.playSource(albumSource('album'));
    await _settle();
    await music.close();
    await _settle();
    expect(music.active.value, isFalse);
    expect(sources.released, containsAll(['t1', 't2']));
  });
}
