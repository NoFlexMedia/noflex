// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:ferry/ferry.dart' show OperationRequest;
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:media_kit/media_kit.dart' hide SubtitleTrack;
import 'package:media_kit/media_kit.dart' as mk show SubtitleTrack;
import 'package:media_kit_video/media_kit_video.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/downloads/download_models.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/features/player/decoders.dart';
import 'package:noflex/features/player/playback_service.dart';
import 'package:noflex/features/player/player_controller.dart';
import 'package:noflex/features/player/player_engine.dart';
import 'package:noflex/features/player/quality.dart';
import 'package:noflex/features/player/seek_run.dart';
import 'package:noflex/features/player/segments.dart';
import 'package:noflex/features/player/video_surface.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/__generated__/mark_played.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/set_subtitle_offset.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/set_subtitle_offset.req.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/edition_full.data.gql.dart';
import 'package:noflex/models/media_probe.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:noflex/utils/tracks.dart';
import 'package:signals_flutter/signals_flutter.dart';

const _minute = 60000;

/// libmpv as the controller sees it: what it was asked to do, and events a
/// test plays back.
class _Engine implements PlayerEngine {
  final opened = <Media>[];
  final seeks = <Duration>[];
  final _playing = StreamController<bool>.broadcast(sync: true);
  final _completed = StreamController<bool>.broadcast(sync: true);
  final _position = StreamController<Duration>.broadcast(sync: true);
  final _duration = StreamController<Duration>.broadcast(sync: true);
  final _audio = StreamController<AudioParams>.broadcast(sync: true);
  final _error = StreamController<String>.broadcast(sync: true);

  /// mpv's properties as last set.
  final properties = <String, String>{};

  @override
  PlayerState state = const PlayerState();

  @override
  late final PlayerStream stream = PlayerStream(
    const Stream.empty(),
    _playing.stream,
    _completed.stream,
    _position.stream,
    _duration.stream,
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    _audio.stream,
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    const Stream.empty(),
    _error.stream,
  );

  /// The audio decodes with [channels], as libmpv reports once it starts.
  void decodes(int channels) => _audio.add(AudioParams(channelCount: channels));

  void fails(String message) => _error.add(message);

  void lasts(int ms) {
    state = state.copyWith(duration: Duration(milliseconds: ms));
    _duration.add(state.duration);
  }

  void reaches(int ms) {
    state = state.copyWith(position: Duration(milliseconds: ms));
    _position.add(state.position);
  }

  void buffers(int ms) =>
      state = state.copyWith(buffer: Duration(milliseconds: ms));

  void ends() {
    state = state.copyWith(playing: false, completed: true);
    _playing.add(false);
    _completed.add(true);
  }

  /// As media_kit's: it reports the start, with no length, as soon as it's
  /// asked to open a file, before libmpv has loaded it.
  @override
  Future<void> open(Media media) async {
    opened.add(media);
    state = state.copyWith(
      playing: true,
      completed: false,
      position: Duration.zero,
      duration: Duration.zero,
    );
    _position.add(Duration.zero);
    _duration.add(Duration.zero);
    _playing.add(true);
  }

  @override
  Future<void> play() async {
    state = state.copyWith(playing: true);
    _playing.add(true);
  }

  @override
  Future<void> pause() async {
    state = state.copyWith(playing: false);
    _playing.add(false);
  }

  @override
  Future<void> playOrPause() => state.playing ? pause() : play();

  /// libmpv refuses a seek until the file has loaded, which it has once it
  /// has a length.
  @override
  Future<void> seek(Duration to) async {
    if (state.duration > Duration.zero) seeks.add(to);
  }

  @override
  Future<void> setVolume(double volume) async {}

  @override
  Future<void> setAudioTrack(AudioTrack track) async {}

  @override
  Future<void> setSubtitleTrack(mk.SubtitleTrack track) async {}

  @override
  Future<void> setProperty(String name, String value) async =>
      properties[name] = value;

  /// Nothing measured, as before anything has arrived.
  @override
  Future<String> getProperty(String name) async => '';

  @override
  VideoController? get video => null;

  @override
  Future<VideoSurface>? get surface => null;

  @override
  Future<void> dispose() async {}
}

class _Service extends Fake implements PlaybackService {
  @override
  final current = signal<ActivePlayback?>(null);
  @override
  final minimized = signal(false);
  @override
  final skipStep = signal(10);
  @override
  int? measuredBps;
  @override
  bool boostOnServer = false;

  final restarts = <int>[];
  final stopped = <String?>[];
  var closings = 0;

  @override
  Future<bool> restart({
    required int positionMs,
    int? burn,
    bool clearBurn = false,
    int? audio,
    QualityChoice? quality,
    bool? leftOriginal,
  }) async {
    restarts.add(positionMs);
    return true;
  }

  @override
  Future<void> stopSession(String? sessionId, {ServerRef? server}) async =>
      stopped.add(sessionId);

  @override
  void closed() => closings++;

  @override
  Future<void> rememberQuality(QualityChoice value) async {}

  @override
  Future<WorkSummary?> nextSibling(WorkSummary work) async => null;
}

class _Session extends Fake implements SessionService {
  @override
  final playbackPrefs = signal(
    const PlaybackPrefs(skip: SegmentSkip(recap: GSkipMode.AUTO)),
  );
}

class _Graphql extends Fake implements GraphqlService {
  final sent = <Object>[];
  Completer<void>? gate;

  @override
  final tokens = TokenStore()
    ..origin.value = 'http://server'
    ..activeId.value = 'vera';

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    sent.add(request);
    await gate?.future;
    if (request case final GSetSubtitleOffsetReq shift) {
      return GSetSubtitleOffsetData(
        (b) => b..setSubtitleOffset = shift.vars.offsetMs,
      ) as TData;
    }
    // Offline: reports wait for the server instead.
    throw Exception('unreachable');
  }
}

class _Downloads extends Fake implements DownloadsService {
  final queued = <(String?, String?)>[];

  @override
  void recordProgress(
    String workId, {
    required int positionMs,
    required ActiveProfile profile,
    bool played = false,
    String? serverId,
  }) {}

  @override
  void queueProgress(
    String workId, {
    required int positionMs,
    required ActiveProfile profile,
    bool played = false,
    String? serverId,
  }) => queued.add((profile.userId, serverId));
}

const _work = WorkSummary(id: 'w', kind: 'MOVIE', libraryId: 'l', title: 'F');

ActivePlayback _direct({int resumeMs = 0}) => ActivePlayback(
  title: 'F',
  subtitle: '',
  work: _work,
  resumeMs: resumeMs,
  session: const SessionInfo(
    sessionId: 's1',
    route: GPlaybackRouteKind.DIRECT,
    url: 'http://server/s1/master.m3u8',
  ),
);

/// An episode that opens on a recap, from 0:00 to 0:30.
ActivePlayback _recapFirst() => ActivePlayback(
  title: 'F',
  subtitle: '',
  work: _work,
  edition: GEditionFullData(
    (b) => b
      ..id = 'e'
      ..workId = 'w'
      ..name = 'Theatrical'
      ..chaptersSource = GChaptersSource.FILE
      ..segments.add(
        GEditionFullData_segments(
          (s) => s
            ..kind = GSegmentKind.RECAP
            ..source = GSegmentSource.MANUAL
            ..startMs = 0
            ..endMs = 30000,
        ),
      ),
  ),
  session: const SessionInfo(
    sessionId: 's1',
    route: GPlaybackRouteKind.DIRECT,
    url: 'http://server/s1/master.m3u8',
  ),
);

/// A copied-video stream: linear from its offset, never the whole title.
ActivePlayback _linear() => ActivePlayback(
  title: 'F',
  subtitle: '',
  work: _work,
  session: const SessionInfo(
    sessionId: 's1',
    route: GPlaybackRouteKind.TRANSCODE,
    url: 'http://server/s1/master.m3u8',
  ),
);

/// A file with its first subtitle track on: drawn by libmpv, or burned into a
/// transcode.
ActivePlayback _subtitled({bool burned = false}) => ActivePlayback(
  title: 'F',
  subtitle: '',
  work: _work,
  version: const MediaVersion(
    id: 'm',
    editionId: 'e',
    partIndex: 0,
    sizeBytes: 1,
    probe: MediaProbe(),
  ),
  subtitleIndex: 0,
  burnedSubtitle: burned ? 0 : null,
  subtitleTracks: const [SubtitleChoice(index: 0, codec: 'subrip')],
  subtitleOffsets: const {0: -400},
  session: SessionInfo(
    sessionId: 's1',
    route: burned ? GPlaybackRouteKind.TRANSCODE : GPlaybackRouteKind.DIRECT,
    url: 'http://server/s1/master.m3u8',
  ),
);

final _playlists = MockClient(
  (request) async => http.Response(
    request.url.path.endsWith('master.m3u8')
        ? '#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=8000000\nv.m3u8\n'
        : '#EXTM3U\n#EXTINF:4,\ns0.ts\n',
    200,
  ),
);

void main() {
  late _Engine engine;
  late _Service service;
  late _Graphql graphql;
  late _Downloads downloads;
  late _Session session;

  setUp(() {
    session = _Session();
    engine = _Engine();
    service = _Service();
    graphql = _Graphql();
    downloads = _Downloads();
    getIt
      ..registerSingleton<PlaybackService>(service)
      ..registerSingleton<GraphqlService>(graphql)
      ..registerSingleton<DownloadsService>(downloads)
      ..registerSingleton<SessionService>(session)
      ..registerSingleton(WatchStateService());
  });
  tearDown(getIt.reset);

  /// Plays [playback] in a new controller, through [_playlists].
  Future<PlayerController> play(
    WidgetTester tester,
    ActivePlayback playback,
  ) async {
    late PlayerController controller;
    http.runWithClient(() {
      service.current.value = playback;
      controller = PlayerController(engine: engine);
    }, () => _playlists);
    await tester.pump();
    return controller;
  }

  testWidgets('a new session at the same address opens again', (tester) async {
    final controller = await play(tester, _direct());
    expect(engine.opened, hasLength(1));

    service.current.value = _direct(resumeMs: 5 * _minute);
    await tester.pump();
    expect(engine.opened, hasLength(2));
    expect(engine.opened.last.start, const Duration(minutes: 5));
    controller.dispose();
  });

  testWidgets(
    'a stream lost mid-film says so, and leaves the title unwatched',
    (tester) async {
      final controller = await play(tester, _direct());
      engine
        ..lasts(100 * _minute)
        ..reaches(1000)
        ..reaches(10 * _minute)
        ..ends();
      await tester.pump();

      expect(controller.error.value, 'The stream stopped before the end.');
      expect(graphql.sent.whereType<GMarkPlayedReq>(), isEmpty);
      expect(service.closings, 0);
      controller.dispose();
    },
  );

  testWidgets('late progress does not queue for the next profile', (
    tester,
  ) async {
    graphql.gate = Completer<void>();
    final controller = await play(tester, _direct());
    expect(graphql.sent, hasLength(1));

    graphql.tokens.activeId.value = 'kid';
    graphql.gate!.complete();
    engine.pause();
    await tester.pump();

    expect(graphql.sent, hasLength(1));
    expect(downloads.queued, isEmpty);
    controller.dispose();
  });

  testWidgets('a linked download without credentials never reports to home', (
    tester,
  ) async {
    final controller = await play(
      tester,
      ActivePlayback(
        title: 'F',
        subtitle: '',
        work: _work,
        localPath: '/downloads/f.mkv',
        offline: OfflineItem(
          accountId: 'vera',
          work: _work,
          partIndex: 0,
          origin: OfflineOrigin.manual,
          status: OfflineStatus.complete,
          sizeBytes: 1,
          fileName: 'f.mkv',
          addedAt: DateTime(2026),
          serverId: 'neighbor',
        ),
      ),
    );

    expect(graphql.sent, isEmpty);
    expect(downloads.queued, [('vera', 'neighbor')]);
    controller.dispose();
  });

  testWidgets('a film that ends is marked played and the player closes', (
    tester,
  ) async {
    final controller = await play(tester, _direct());
    engine
      ..lasts(100 * _minute)
      ..reaches(1000)
      // Into the credits: a jump straight to the last frame would be libmpv's.
      ..reaches(99 * _minute + 40000)
      ..ends();
    await tester.pump();

    expect(graphql.sent.whereType<GMarkPlayedReq>(), hasLength(1));
    expect(getIt<WatchStateService>().overrideFor('w')?.played, isTrue);
    expect(service.stopped, ['s1']);
    expect(service.closings, 1);
    controller.dispose();
  });

  testWidgets('seeks past a linear stream open one session, at the last', (
    tester,
  ) async {
    final controller = await play(tester, _linear());
    expect(engine.opened, hasLength(1));
    engine
      ..lasts(100 * _minute)
      ..buffers(30000)
      ..reaches(1000);

    controller.seekTo(10000);
    expect(engine.seeks, [const Duration(seconds: 10)]);

    controller
      ..seekTo(20 * _minute)
      ..seekTo(30 * _minute);
    expect(controller.restarting.value, 30 * _minute);
    await tester.pump(const Duration(milliseconds: 400));
    expect(service.restarts, [30 * _minute]);
    controller.dispose();
  });

  testWidgets('skips by the step run up a total, and other seeks don’t', (
    tester,
  ) async {
    final controller = await play(tester, _direct());
    engine
      ..lasts(100 * _minute)
      ..reaches(8000);
    service.skipStep.value = 5;

    // As picture-in-picture's buttons and the scrubber seek.
    controller
      ..skip(-1000)
      ..seekTo(7000);
    expect(controller.seekRun.value, isNull);

    // Every press counts, though the seek stops at the start.
    controller
      ..skipByStep(forward: false)
      ..skipByStep(forward: false);
    expect(controller.position.value, 0);
    expect(controller.seekRun.value, -10);
    controller.skipByStep(forward: true);
    expect(controller.seekRun.value, -5);

    await tester.pump(SeekRun.hold);
    expect(controller.seekRun.value, isNull);
    controller.skipByStep(forward: true);
    expect(controller.seekRun.value, 5);
    controller.dispose();
  });

  testWidgets('a recap at 0:00 is skipped once the file can seek', (
    tester,
  ) async {
    final controller = await play(tester, _recapFirst());
    // Opening reported the start before the file loaded: nothing to seek yet.
    expect(engine.seeks, isEmpty);
    expect(controller.skipNow.value, SkipAction.auto);

    // The file has loaded once it has a length.
    engine.lasts(40 * _minute);
    expect(engine.seeks, [const Duration(seconds: 30)]);
    expect(controller.position.value, 30000);
    engine.reaches(30200);
    expect(engine.seeks, hasLength(1));

    // Seeking back into it plays it, with the button to skip it again.
    controller.seekTo(5000);
    engine.reaches(5000);
    expect(engine.seeks, hasLength(2));
    expect(controller.skipNow.value, SkipAction.ask);
    controller.dispose();
  });

  testWidgets('a skip pressed before the file loads lands once it does', (
    tester,
  ) async {
    session.playbackPrefs.value = const PlaybackPrefs();
    final controller = await play(tester, _recapFirst());
    expect(controller.skipNow.value, SkipAction.ask);
    controller.skipSegment();
    expect(engine.seeks, isEmpty);

    engine.lasts(40 * _minute);
    expect(engine.seeks, [const Duration(seconds: 30)]);
    controller.dispose();
  });

  testWidgets('a subtitle shift moves at once and is kept once it settles', (
    tester,
  ) async {
    final controller = await play(tester, _subtitled());
    expect(controller.subtitleShift.value, -400);

    for (var i = 0; i < 5; i++) {
      controller.nudgeSubtitles(1);
    }
    expect(engine.properties['sub-delay'], '0.1');
    expect(controller.subtitleShift.value, 100);
    await tester.pump(const Duration(milliseconds: 500));
    controller.nudgeSubtitles(1);
    await tester.pump(const Duration(milliseconds: 500));
    expect(graphql.sent.whereType<GSetSubtitleOffsetReq>(), isEmpty);

    await tester.pump(const Duration(milliseconds: 100));
    final saved = graphql.sent.whereType<GSetSubtitleOffsetReq>().single;
    expect(
      (saved.vars.media, saved.vars.index, saved.vars.offsetMs),
      ('m', 0, 200),
    );
    expect(engine.properties['sub-delay'], '0.2');
    controller.dispose();
  });

  testWidgets('a burned-in track restarts once, after its shift is kept', (
    tester,
  ) async {
    final controller = await play(tester, _subtitled(burned: true));
    engine
      ..lasts(100 * _minute)
      ..reaches(1000);

    controller
      ..nudgeSubtitles(-1)
      ..nudgeSubtitles(-1);
    expect(engine.properties['sub-delay'], isNull);
    await tester.pump(const Duration(milliseconds: 600));

    expect(
      graphql.sent.whereType<GSetSubtitleOffsetReq>().single.vars.offsetMs,
      -600,
    );
    expect(service.restarts, [1000]);
    controller.dispose();
  });

  testWidgets('dialogue boost filters for the channels decoding', (
    tester,
  ) async {
    session.playbackPrefs.value = const PlaybackPrefs(dialogueBoost: true);
    final controller = await play(tester, _direct());
    expect(engine.properties['af'], isNull);

    // The server's chain, as dialogue_boost_filter's own test has it.
    const shaping =
        'highpass=f=120,equalizer=f=2500:t=q:w=0.9:g=4,'
        'acompressor=threshold=-24dB:ratio=3:attack=10:release=250:knee=2.82843:makeup=6dB,'
        'alimiter=limit=-1dB:level=disabled';
    engine.decodes(6);
    expect(
      engine.properties['af'],
      '@dialogue:lavfi=[pan=stereo|FL=0.6*FL+FC+0.4*SL+0.4*BL|FR=0.6*FR+FC+0.4*SR+0.4*BR,$shaping]',
    );
    engine.decodes(2);
    expect(engine.properties['af'], '@dialogue:lavfi=[$shaping]');

    session.playbackPrefs.value = const PlaybackPrefs();
    expect(engine.properties['af'], '');
    controller.dispose();
  });

  testWidgets('a stream the server boosts is not boosted again', (
    tester,
  ) async {
    session.playbackPrefs.value = const PlaybackPrefs(dialogueBoost: true);
    final controller = await play(
      tester,
      ActivePlayback(
        title: 'F',
        subtitle: '',
        work: _work,
        session: const SessionInfo(
          sessionId: 's1',
          route: GPlaybackRouteKind.DIRECT,
          url: 'http://server/s1/master.m3u8',
          dialogueBoost: true,
        ),
      ),
    );
    engine.decodes(6);
    expect(engine.properties['af'], isNull);
    controller.dispose();
  });

  testWidgets('filters libmpv refuses hand the boost to the server', (
    tester,
  ) async {
    session.playbackPrefs.value = const PlaybackPrefs(dialogueBoost: true);
    final controller = await play(tester, _subtitled());
    engine
      ..lasts(100 * _minute)
      ..reaches(1000)
      ..decodes(6)
      ..fails('Audio filter initialized failed!');

    expect(service.boostOnServer, isTrue);
    expect(engine.properties['af'], '');
    expect(service.restarts, [1000]);
    expect(controller.error.value, isEmpty);

    engine.decodes(2);
    expect(engine.properties['af'], '');
    controller.dispose();
  });

  testWidgets('nothing replaces a stream once it has been handed over', (
    tester,
  ) async {
    final controller = await play(tester, _direct());
    await controller.handOver();
    expect(service.stopped, ['s1']);

    await controller.setQuality(QualityChoice.auto);
    controller.retry();
    await tester.pump(const Duration(milliseconds: 400));
    expect(service.restarts, isEmpty);
    controller.dispose();
  });
}
