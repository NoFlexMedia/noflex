// SPDX-License-Identifier: AGPL-3.0-only
//
// One playback at a time: a book and a video each claim the focus as they
// start playing, which pauses the other, and the OS's interruptions pause
// whichever holds it.

import 'dart:async';
import 'dart:io';

import 'package:audio_session/audio_session.dart';
import 'package:ferry/ferry.dart' show OperationRequest;
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/books/audiobook_engine.dart';
import 'package:noflex/features/books/audiobook_service.dart';
import 'package:noflex/features/books/books.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/graphql/queries/__generated__/set_playback_speed.req.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/playback_focus.dart';
import 'package:noflex/services/toast_service.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:shared_preferences/shared_preferences.dart';

class _Session implements FocusSession {
  final activated = <PlaybackKind>[];
  var deactivated = 0;
  var grant = true;
  final interruptionEvents = StreamController<AudioInterruptionEvent>(
    sync: true,
  );
  final noisy = StreamController<void>(sync: true);

  @override
  Future<bool> activate(PlaybackKind kind) async {
    activated.add(kind);
    return grant;
  }

  @override
  Future<void> deactivate() async => deactivated++;

  @override
  Stream<AudioInterruptionEvent> get interruptions => interruptionEvents.stream;

  @override
  Stream<void> get becomingNoisy => noisy.stream;
}

/// A player standing in for one kind, playing or not.
class _Side {
  _Side(this.focus, this.kind) {
    focus.register(kind, (pause: () => playing = false, resume: play));
  }
  final PlaybackFocus focus;
  final PlaybackKind kind;
  var playing = false;

  void play() {
    playing = true;
    focus.claim(kind);
  }
}

/// libmpv for a book, as the service sees it.
class _BookAudio implements BookAudio {
  final _playing = StreamController<bool>.broadcast(sync: true);
  var isPlaying = false;
  double rate = 1;

  void _set(bool now) {
    isPlaying = now;
    _playing.add(now);
  }

  @override
  Future<void> open(
    List<String> sources, {
    required int index,
    required Duration start,
    required bool play,
  }) async => _set(play);

  @override
  Future<void> play() async => _set(true);

  @override
  Future<void> pause() async => _set(false);

  @override
  Future<void> seek(Duration to) async {}

  @override
  Future<void> setRate(double value) async => rate = value;

  @override
  Future<void> setVolume(double volume) async {}

  @override
  Stream<bool> get playing => _playing.stream;

  @override
  Stream<Duration> get position => const Stream.empty();

  @override
  Stream<int> get index => const Stream.empty();

  @override
  Stream<bool> get buffering => const Stream.empty();

  @override
  Stream<bool> get completed => const Stream.empty();

  @override
  Stream<Duration> get duration => const Stream.empty();

  @override
  Stream<String> get error => const Stream.empty();

  @override
  Future<void> dispose() async {}
}

class _Graphql extends Fake implements GraphqlService {
  var sent = 0;
  final speedServers = <String?>[];
  Completer<void>? gate;

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    sent++;
    if (request is GSetPlaybackSpeedReq) speedServers.add(server?.id);
    await gate?.future;
    throw const ServerUnreachable();
  }
}

class _Downloads extends Fake implements DownloadsService {
  final queued = <(String?, String?)>[];

  @override
  void queueProgress(
    String workId, {
    required int positionMs,
    required ActiveProfile profile,
    bool played = false,
    String? serverId,
  }) => queued.add((profile.userId, serverId));
}

const _work = WorkSummary(
  id: 'book',
  kind: 'AUDIO_BOOK',
  libraryId: 'l',
  title: 'The Lantern Road',
);

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  SharedPreferences.setMockInitialValues({});
  late _Session session;
  late PlaybackFocus focus;

  setUp(() {
    session = _Session();
    focus = PlaybackFocus(session: session);
  });

  test(
    'a video starting pauses the book, and the book back pauses the video',
    () {
      final book = _Side(focus, PlaybackKind.book)..play();
      final video = _Side(focus, PlaybackKind.video)..play();
      expect((book.playing, video.playing), (false, true));
      book.play();
      expect((book.playing, video.playing), (true, false));
      expect(session.activated, [
        PlaybackKind.book,
        PlaybackKind.video,
        PlaybackKind.book,
      ]);
    },
  );

  test('a call pauses what plays and gives it back; another app keeps it', () {
    final book = _Side(focus, PlaybackKind.book)..play();
    session.interruptionEvents.add(
      AudioInterruptionEvent(true, AudioInterruptionType.pause),
    );
    expect(book.playing, isFalse);
    session.interruptionEvents.add(
      AudioInterruptionEvent(false, AudioInterruptionType.pause),
    );
    expect(book.playing, isTrue);

    session.interruptionEvents.add(
      AudioInterruptionEvent(true, AudioInterruptionType.unknown),
    );
    session.interruptionEvents.add(
      AudioInterruptionEvent(false, AudioInterruptionType.unknown),
    );
    expect(book.playing, isFalse);
  });

  test('a film plays on under a duck, a book pauses for it', () {
    final video = _Side(focus, PlaybackKind.video)..play();
    session.interruptionEvents.add(
      AudioInterruptionEvent(true, AudioInterruptionType.duck),
    );
    expect(video.playing, isTrue);
    final book = _Side(focus, PlaybackKind.book)..play();
    session.interruptionEvents.add(
      AudioInterruptionEvent(true, AudioInterruptionType.duck),
    );
    expect(book.playing, isFalse);
  });

  test('headphones coming out pause it, and closing lets the focus go', () {
    final video = _Side(focus, PlaybackKind.video)..play();
    session.noisy.add(null);
    expect(video.playing, isFalse);
    focus.release(PlaybackKind.book);
    expect(session.deactivated, 0, reason: 'the book never held it');
    focus.release(PlaybackKind.video);
    expect((focus.owner.value, session.deactivated), (null, 1));
  });

  test('a refused focus keeps the sound off', () async {
    session.grant = false;
    final book = _Side(focus, PlaybackKind.book)..play();
    await Future<void>.delayed(Duration.zero);
    expect(book.playing, isFalse);
  });

  group('the audiobook service', () {
    late _BookAudio audio;
    late AudiobookService books;
    late _Graphql graphql;
    late _Downloads downloads;
    late TokenStore tokens;

    setUpAll(() async {
      final dir = await Directory.systemTemp.createTemp('noflex-audio');
      const channel = MethodChannel('plugins.flutter.io/path_provider');
      final messenger =
          TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
      messenger.setMockMethodCallHandler(channel, (_) async => dir.path);
      addTearDown(() async {
        messenger.setMockMethodCallHandler(channel, null);
        await dir.delete(recursive: true);
      });
    });

    setUp(() {
      audio = _BookAudio();
      graphql = _Graphql();
      downloads = _Downloads();
      tokens = TokenStore();
      getIt
        ..registerSingleton(tokens)
        ..registerSingleton<GraphqlService>(graphql)
        ..registerSingleton<DownloadsService>(downloads)
        ..registerSingleton(WatchStateService())
        ..registerSingleton(ToastService())
        ..registerSingleton(focus);
      books = AudiobookService(engine: () => audio);
    });
    tearDown(() async {
      await books.dispose();
      await getIt.reset();
    });

    test(
      'the final report for an old profile does not queue on switch',
      () async {
        tokens.activeId.value = 'vera';
        await books.startBook(
          const Audiobook(
            work: _work,
            editionId: '',
            editionName: '',
            parts: [
              BookPart(id: 'p', index: 0, durationMs: 60000, offsetMs: 0),
            ],
            chapters: [],
            sources: ['file:///book.m4b'],
          ),
          0,
        );
        graphql.gate = Completer<void>();
        await books.pause();
        expect(graphql.sent, 1);

        tokens.activeId.value = 'kid';
        graphql.gate!.complete();
        await pumpEventQueue();

        expect(graphql.sent, 1);
        expect(downloads.queued, isEmpty);
      },
    );

    test('an unavailable linked book queues progress and keeps speed changes local', () async {
      tokens.activeId.value = 'vera';
      await books.startBook(
        const Audiobook(
          work: _work,
          editionId: '',
          editionName: '',
          parts: [BookPart(id: 'p', index: 0, durationMs: 60000, offsetMs: 0)],
          chapters: [],
          sources: ['file:///book.m4b'],
          offlineServerId: 'neighbor',
        ),
        0,
      );
      await books.pause();

      expect(graphql.sent, 0);
      expect(downloads.queued, [('vera', 'neighbor')]);
      await books.setSpeed(1.5);
      expect((books.speed.value, audio.rate), (1.5, 1.5));
      await Future<void>.delayed(const Duration(milliseconds: 600));
      expect(graphql.speedServers, isEmpty);
    });

    test(
      'debounced speed writes use the linked server only for the same profile',
      () async {
        tokens.activeId.value = 'vera';
        await books.startBook(
          Audiobook(
            work: _work.withServer(
              const ServerRef(
                id: 'neighbor',
                name: 'Neighbor',
                origin: 'http://neighbor',
                apiKey: 'key',
              ),
            ),
            editionId: '',
            editionName: '',
            parts: const [
              BookPart(id: 'p', index: 0, durationMs: 60000, offsetMs: 0),
            ],
            chapters: const [],
            sources: const ['file:///book.m4b'],
            offlineServerId: 'neighbor',
          ),
          0,
        );
        await books.setSpeed(1.5);
        await Future<void>.delayed(const Duration(milliseconds: 600));
        expect(graphql.speedServers, ['neighbor']);

        await books.setSpeed(2);
        tokens.activeId.value = 'kid';
        await Future<void>.delayed(const Duration(milliseconds: 600));
        expect(graphql.speedServers, ['neighbor']);
      },
    );

    test('a book and a video never play at once', () async {
      final video = _Side(focus, PlaybackKind.video)..play();
      await books.startBook(
        const Audiobook(
          work: _work,
          editionId: '',
          editionName: '',
          parts: [BookPart(id: 'p', index: 0, durationMs: 60000, offsetMs: 0)],
          chapters: [],
          sources: ['file:///book.m4b'],
        ),
        0,
      );
      expect((audio.isPlaying, video.playing), (true, false));
      expect(focus.owner.value, PlaybackKind.book);

      video.play();
      expect((audio.isPlaying, books.playing.value), (false, false));

      await books.resume();
      expect((audio.isPlaying, video.playing), (true, false));
    });
  });
}
