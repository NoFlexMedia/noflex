// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:background_downloader/background_downloader.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/downloads/download_models.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/features/player/playback_service.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/device_fields.data.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/linked_server_fields.data.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/user_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/network_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

OfflineItem item(
  String id, {
  String account = 'vera',
  int part = 0,
  OfflineOrigin origin = OfflineOrigin.manual,
  String? seriesId,
}) => OfflineItem(
  accountId: account,
  work: WorkSummary(id: id, kind: 'MOVIE', libraryId: 'l', title: id),
  partIndex: part,
  origin: origin,
  subscriptionSeriesId: seriesId,
  status: OfflineStatus.complete,
  sizeBytes: 1,
  fileName: part == 0 ? '$id.mkv' : '$id-part$part.mkv',
  addedAt: DateTime(2026),
);

StoredAccount _account(String id) => StoredAccount(
  userId: id,
  name: id,
  access: 'access-$id',
  refresh: 'refresh-$id',
);

http.Response _progress(int at, {String field = 'reportProgress'}) =>
    http.Response(
      jsonEncode({
        'data': {
          field: {
            '__typename': 'UserData',
            'played': false,
            'positionMs': at,
            'playCount': 0,
            'favorite': false,
          },
        },
      }),
      200,
    );

http.Response _deviceDownload(
  String url, {
  int partIndex = 0,
  String workId = 'work-film',
}) => http.Response(
  jsonEncode({
    'data': {
      'deviceDownload': {
        '__typename': 'SmartDownload',
        'partIndex': partIndex,
        'url': url,
        'sizeBytes': 1,
        'optimized': false,
        'work': {
          '__typename': 'Work',
          'id': workId,
          'kind': 'MOVIE',
          'libraryId': 'library',
          'title': 'Film',
          'indexing': false,
          'externalIds': [],
          'images': [],
        },
        'subtitles': [
          {
            '__typename': 'SubtitleDelivery',
            'index': 0,
            'forced': false,
            'default': false,
            'url': '/sub/film',
            'offsetMs': 0,
          },
        ],
      },
    },
  }),
  200,
);

http.Response _plan({
  List<Map<String, Object?>> candidates = const [],
  List<Map<String, Object?>> held = const [],
  int? budget,
  bool wifiOnly = true,
}) => http.Response(
  jsonEncode({
    'data': {
      'automaticDownloadPlan': {
        '__typename': 'AutomaticDownloadPlan',
        'downloadsAllowed': true,
        'predictiveEnabled': false,
        'wifiOnly': wifiOnly,
        'budgetBytes': budget,
        'asOf': '2026-02-10T12:00:00Z',
        'candidates': candidates,
        'held': [
          for (final row in held)
            {'__typename': 'HeldDownloadStatus', 'unsubscribed': false, ...row},
        ],
      },
    },
  }),
  200,
);

Map<String, Object?> _offer(String id, List<int> parts) => {
  '__typename': 'AutomaticDownloadCandidate',
  'workId': id,
  'subscriptionSeriesId': 'series-id',
  'files': [
    for (final part in parts)
      jsonDecode(
        _deviceDownload('/file/$id/$part', workId: id, partIndex: part).body,
      )['data']['deviceDownload'],
  ],
};

class _TestNetwork extends Fake implements NetworkService {
  @override
  final online = signal(true);
  @override
  final unmetered = signal(true);
  @override
  final changes = signal(0);
}

class _TestPlayback extends Fake implements PlaybackService {
  @override
  final current = signal<ActivePlayback?>(null);
  @override
  final preparing = signal<String?>(null);
}

class _NativeRecords extends Fake implements PersistentStorage {
  Future<void> Function(String?)? onRemove;

  @override
  Future<void> initialize() async {}

  @override
  Future<List<TaskRecord>> retrieveAllTaskRecords() async => [];

  @override
  Future<List<Task>> retrieveAllPausedTasks() async => [];

  @override
  Future<void> removeTaskRecord(String? taskId) async => onRemove?.call(taskId);
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  final records = _NativeRecords();
  setUpAll(() async {
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    const connectivity = MethodChannel(
      'dev.fluttercommunity.plus/connectivity',
    );
    const events = MethodChannel(
      'dev.fluttercommunity.plus/connectivity_status',
    );
    messenger.setMockMethodCallHandler(connectivity, (_) async => ['wifi']);
    messenger.setMockMethodCallHandler(events, (_) async => null);
    addTearDown(() {
      messenger.setMockMethodCallHandler(connectivity, null);
      messenger.setMockMethodCallHandler(events, null);
    });
    debugDefaultTargetPlatformOverride = TargetPlatform.linux;
    try {
      await FileDownloader(persistentStorage: records).ready;
    } finally {
      debugDefaultTargetPlatformOverride = null;
    }
  });

  late Directory directory;
  setUp(() async {
    directory = await Directory.systemTemp.createTemp('noflex-store');
    addTearDown(() => directory.delete(recursive: true));
    const channel = MethodChannel('plugins.flutter.io/path_provider');
    final messenger =
        TestDefaultBinaryMessengerBinding.instance.defaultBinaryMessenger;
    messenger.setMockMethodCallHandler(channel, (_) async => directory.path);
    addTearDown(() => messenger.setMockMethodCallHandler(channel, null));
  });

  test(
    'overlapping saves all land, and the newest state is what stays',
    () async {
      final store = OfflineStore('vera')..items = [item('a')];
      final first = store.save();
      store.items = [item('a'), item('b')];
      await Future.wait([first, store.save(), store.save()]);

      final reloaded = OfflineStore('vera');
      await reloaded.load();
      expect(reloaded.items.map((i) => i.work.id), ['a', 'b']);
    },
  );

  test('each account keeps a manifest of its own', () async {
    final vera = OfflineStore('vera')
      ..items = [item('a')]
      ..held = ['vera-a-0'];
    final kid = OfflineStore('kid')..items = [item('a', account: 'kid')];
    await Future.wait([vera.save(), kid.save()]);
    // The same title for two people is two transfers and two files.
    expect(vera.items.single.taskId, isNot(kid.items.single.taskId));
    expect(
      await mediaPathOf(vera.items.single),
      isNot(await mediaPathOf(kid.items.single)),
    );

    await kid.delete();
    expect(await OfflineStore.accountIds(), ['vera']);
    final reloaded = OfflineStore('vera');
    await reloaded.load();
    expect(reloaded.items.single.accountId, 'vera');
    expect(reloaded.held, ['vera-a-0']);

    // Nobody active holds nothing, and writes nowhere.
    final nobody = OfflineStore(null)..items = [item('b')];
    await nobody.save();
    expect(await OfflineStore.accountIds(), ['vera']);
  });

  group('with profiles', () {
    late TokenStore tokens;
    late SessionService session;
    late DeviceIdentity identity;
    late DownloadsService downloads;
    late _TestNetwork network;
    late EnqueueDownloadTask enqueue;
    late Future<http.Response> Function(http.Request) respond;

    setUp(() async {
      SharedPreferences.setMockInitialValues({'noflex.origin': 'http://home'});
      FlutterSecureStorage.setMockInitialValues({});
      final client = MockClient((request) => respond(request));
      tokens = TokenStore(client: client);
      await tokens.load();
      await tokens.signIn(_account('kid'));
      await tokens.signIn(_account('vera'));
      final graphql = GraphqlService(tokens, httpClient: client);
      identity = DeviceIdentity(tokens);
      await identity.load();
      network = _TestNetwork();
      session = SessionService(
        tokens: tokens,
        graphql: graphql,
        identity: identity,
        decoders: DecoderProbeService(),
        watchState: WatchStateService(),
      );
      downloads = DownloadsService(enqueue: (task) => enqueue(task));
      getIt
        ..registerSingleton(graphql)
        ..registerSingleton(identity)
        ..registerSingleton(session)
        ..registerSingleton<NetworkService>(network);
      addTearDown(() async {
        downloads.dispose();
        graphql.reset();
        await getIt.reset();
      });
    });

    void readyDevice({String? id}) {
      session.phase.value = AppPhase.app;
      session.device.value = GDeviceFieldsData(
        (b) => b
          ..id = id ?? identity.id
          ..name = 'Here'
          ..smartTranscode = false
          ..smartDownloads = false
          ..downloadsWifiOnly = true
          ..createdAt = DateTime.utc(2026)
          ..lastSeenAt = DateTime.utc(2026),
      );
    }

    Future<File> writeCopy(OfflineItem row) async {
      final file = File((await mediaPathOf(row))!);
      await file.parent.create(recursive: true);
      return file.writeAsString(row.taskId);
    }

    test('only the active registered device can schedule, even with prediction off', () async {
      await downloads.useAccount('vera');
      var requests = 0;
      respond = (request) async {
        requests++;
        final body = jsonDecode(request.body) as Map<String, dynamic>;
        expect(body['operationName'], 'AutomaticDownloadPlan');
        expect(body['variables'], {'deviceId': identity.id, 'held': []});
        return _plan(
          candidates: [
            _offer('work-episode', [0, 1]),
          ],
        );
      };
      final primary = <String>[];
      enqueue = (task) async {
        if (task.url.contains('/file/')) {
          primary.add(task.taskId);
          expect(task.requiresWiFi, isTrue);
        }
        return true;
      };
      await downloads.reconcile();
      readyDevice(id: 'different-device');
      await downloads.reconcile();
      readyDevice();
      network.online.value = false;
      await downloads.reconcile();
      expect(requests, 0);
      network.online.value = true;
      await downloads.reconcile();
      expect(requests, 1);
      expect(primary, ['vera-work-episode-0', 'vera-work-episode-1']);
      expect(downloads.items.value.map((row) => row.origin), [
        OfflineOrigin.subscription,
        OfflineOrigin.subscription,
      ]);
    });

    test(
      'old servers and missing held facts leave existing files alone',
      () async {
        final row = item('work-legacy', origin: OfflineOrigin.smart);
        final file = await writeCopy(row);
        await (OfflineStore('vera')..items = [row]).save();
        await downloads.useAccount('vera');
        readyDevice();
        respond = (_) async => http.Response(
          '{"errors":[{"message":"Unknown field automaticDownloadPlan"}]}',
          200,
        );
        await downloads.reconcile();
        expect(await file.readAsString(), row.taskId);
        respond = (_) async => _plan(
          budget: 1,
          candidates: [
            _offer('work-episode', [0]),
          ],
        );
        enqueue = (_) async =>
            throw StateError('unverified removal would make room');
        await downloads.reconcile();
        expect(await file.readAsString(), row.taskId);
        expect(downloads.items.value.single.taskId, row.taskId);
      },
    );

    test('capacity waits for Wi-Fi and a whole subscription offer', () async {
      final row = item('work-prediction', origin: OfflineOrigin.smart);
      final file = await writeCopy(row);
      await (OfflineStore('vera')..items = [row]).save();
      await downloads.useAccount('vera');
      readyDevice();
      final primary = <String>[];
      enqueue = (task) async {
        if (task.url.contains('/file/')) primary.add(task.taskId);
        return true;
      };
      var budget = 2;
      respond = (_) async => _plan(
        budget: budget,
        held: [
          {'workId': row.work.id},
        ],
        candidates: [
          _offer('work-episode', [0, 1]),
        ],
      );
      network.unmetered.value = false;
      await downloads.reconcile();
      expect(await file.exists(), isTrue);
      expect(primary, isEmpty);
      network.unmetered.value = true;
      budget = 1;
      await downloads.reconcile();
      expect(await file.exists(), isTrue);
      expect(primary, isEmpty);
      budget = 2;
      await downloads.reconcile();
      expect(await file.exists(), isFalse);
      expect(primary, ['vera-work-episode-0', 'vera-work-episode-1']);
    });

    test(
      'capacity victims survive a refused part of the replacement',
      () async {
        final victim = item('work-prediction', origin: OfflineOrigin.smart);
        final file = await writeCopy(victim);
        await (OfflineStore('vera')..items = [victim]).save();
        await downloads.useAccount('vera');
        readyDevice();
        respond = (_) async => _plan(
          budget: 2,
          held: [
            {'workId': victim.work.id},
          ],
          candidates: [
            _offer('work-episode', [0, 1]),
          ],
        );
        final waiting = Completer<void>();
        final answer = Completer<bool>();
        final urls = <String>[];
        enqueue = (task) async {
          urls.add(Uri.parse(task.url).path);
          if (task.url.endsWith('/1')) {
            waiting.complete();
            return answer.future;
          }
          return true;
        };
        final checking = downloads.reconcile();
        await waiting.future;
        expect(await file.readAsString(), victim.taskId);
        answer.complete(false);
        await checking;
        final persisted = OfflineStore('vera');
        await persisted.load();
        expect(await file.readAsString(), victim.taskId);
        expect(
          persisted.items.where((row) => row.isFinished).single.taskId,
          victim.taskId,
        );
        expect(
          persisted.items
              .where((row) => row.work.id == 'work-episode')
              .map((row) => row.status),
          [OfflineStatus.failed, OfflineStatus.failed],
        );
        expect(urls, ['/file/work-episode/0', '/file/work-episode/1']);
      },
    );

    test(
      'a blocked second capacity victim restores the first copy and sidecar',
      () async {
        final first = item(
          'work-first',
          origin: OfflineOrigin.smart,
        ).copyWith(posterFile: 'first.jpg');
        final second = item('work-second', origin: OfflineOrigin.smart);
        final file = await writeCopy(first);
        final sidecar = await File('${file.parent.path}/first.jpg')
            .writeAsString('poster');
        final blocked = await Directory((await mediaPathOf(second))!).create();
        final sentinel = await File('${blocked.path}/keep')
            .writeAsString('untouched');
        await (OfflineStore('vera')..items = [first, second]).save();
        await downloads.useAccount('vera');
        readyDevice();
        respond = (_) async => _plan(
          budget: 2,
          held: [
            {'workId': first.work.id},
            {'workId': second.work.id},
          ],
          candidates: [
            _offer('work-episode', [0, 1]),
          ],
        );
        enqueue = (_) async => true;
        await downloads.reconcile();
        final persisted = OfflineStore('vera');
        await persisted.load();
        expect(await file.readAsString(), first.taskId);
        expect(await sidecar.readAsString(), 'poster');
        expect(await sentinel.readAsString(), 'untouched');
        expect(
          persisted.items
              .where((row) => row.isFinished)
              .map((row) => row.taskId),
          [first.taskId, second.taskId],
        );
      },
    );

    test('reopening a manifest restores an uncommitted staged copy', () async {
      final row = item('work-staged', origin: OfflineOrigin.smart);
      final file = await writeCopy(row);
      await (OfflineStore('vera')..items = [row]).save();
      final staged = await file.rename('${file.path}.noflex-eviction');
      await downloads.useAccount('vera');
      expect(await file.readAsString(), row.taskId);
      expect(await staged.exists(), isFalse);
      expect(downloads.items.value.single.taskId, row.taskId);
    });

    test('server expiry spares playback and progress that starts after the request', () async {
      final played = item('work-active', origin: OfflineOrigin.smart);
      final pending = item('work-progress', origin: OfflineOrigin.smart);
      final expired = item('work-expired', origin: OfflineOrigin.smart);
      final fresh = item('work-fresh', origin: OfflineOrigin.smart);
      final rows = [played, pending, expired, fresh];
      final files = await Future.wait(rows.map(writeCopy));
      await (OfflineStore('vera')..items = rows).save();
      await downloads.useAccount('vera');
      readyDevice();
      final playback = _TestPlayback();
      getIt.registerSingleton<PlaybackService>(playback);
      final requested = Completer<void>();
      final answer = Completer<http.Response>();
      respond = (_) {
        requested.complete();
        return answer.future;
      };
      final checking = downloads.reconcile();
      await requested.future;
      playback.current.value = ActivePlayback(
        work: played.work,
        title: played.work.title,
        subtitle: '',
      );
      downloads.queueProgress(
        pending.work.id,
        positionMs: 200,
        profile: tokens.profile,
      );
      answer.complete(
        _plan(
          held: [
            for (final row in rows)
              {
                'workId': row.work.id,
                'playedAt': row == fresh
                    ? '2026-02-09T12:00:01Z'
                    : '2026-02-09T12:00:00Z',
              },
          ],
        ),
      );
      await checking;
      expect(await Future.wait(files.map((file) => file.exists())), [
        true,
        true,
        false,
        true,
      ]);
      await downloads.useAccount(null);
    });

    test('keeping offline pins every existing part and preserves their paths and task IDs', () async {
      final rows = [
        for (var part = 0; part < 2; part++)
          item(
            'work-episode',
            part: part,
            origin: OfflineOrigin.subscription,
            seriesId: 'series-id',
          ),
      ];
      final files = await Future.wait(rows.map(writeCopy));
      await (OfflineStore('vera')..items = rows).save();
      await downloads.useAccount('vera');
      session.phase.value = AppPhase.offline;
      await downloads.keepDownload(downloads.items.value.first);
      final reloaded = OfflineStore('vera');
      await reloaded.load();
      expect(reloaded.items.map((row) => row.origin), [
        OfflineOrigin.manual,
        OfflineOrigin.manual,
      ]);
      expect(
        reloaded.items.map((row) => row.taskId),
        rows.map((row) => row.taskId),
      );
      expect(
        await Future.wait(reloaded.items.map(mediaPathOf)),
        files.map((file) => file.path),
      );
      for (var i = 0; i < rows.length; i++) {
        expect(await files[i].readAsString(), rows[i].taskId);
      }
      await downloads.remove(downloads.items.value.first);
      await expectLater(
        downloads.keepDownload(rows.first),
        throwsA(isA<ApiError>()),
      );
    });

    test('pinning wins over an unsubscribe plan already in flight', () async {
      final row = item(
        'work-episode',
        origin: OfflineOrigin.subscription,
        seriesId: 'series-id',
      );
      final file = await writeCopy(row);
      await (OfflineStore('vera')..items = [row]).save();
      await downloads.useAccount('vera');
      readyDevice();
      final requested = Completer<void>();
      final answer = Completer<http.Response>();
      respond = (request) {
        final body = jsonDecode(request.body) as Map<String, dynamic>;
        expect((body['variables'] as Map)['held'], [
          {'workId': row.work.id, 'subscriptionSeriesId': 'series-id'},
        ]);
        requested.complete();
        return answer.future;
      };
      final checking = downloads.reconcile();
      await requested.future;
      await downloads.keepDownload(downloads.items.value.single);
      answer.complete(
        _plan(
          held: [
            {'workId': row.work.id, 'unsubscribed': true},
          ],
        ),
      );
      await checking;
      expect(await file.readAsString(), row.taskId);
      expect(downloads.items.value.single.origin, OfflineOrigin.manual);
    });

    test('a resubscribe invalidates an obsolete unsubscribe response before the mutation returns', () async {
      final row = item(
        'work-episode',
        origin: OfflineOrigin.subscription,
        seriesId: 'series-id',
      );
      final file = await writeCopy(row);
      await (OfflineStore('vera')..items = [row]).save();
      await downloads.useAccount('vera');
      readyDevice();
      final checking = Completer<void>();
      final changing = Completer<void>();
      final plan = Completer<http.Response>();
      final mutation = Completer<http.Response>();
      respond = (request) {
        final body = jsonDecode(request.body) as Map<String, dynamic>;
        if (body['operationName'] == 'SetDeviceSeriesSubscription') {
          changing.complete();
          return mutation.future;
        }
        expect(body['operationName'], 'AutomaticDownloadPlan');
        checking.complete();
        return plan.future;
      };
      final reconcile = downloads.reconcile();
      await checking.future;
      final resubscribe = downloads.saveSeriesSubscription(
        'series-id',
        episodeCount: 2,
        paused: true,
      );
      await changing.future;
      plan.complete(
        _plan(
          held: [
            {'workId': row.work.id, 'unsubscribed': true},
          ],
        ),
      );
      await reconcile;
      expect(await file.readAsString(), row.taskId);
      network.online.value = false;
      mutation.complete(
        http.Response(
          jsonEncode({
            'data': {
              'setDeviceSeriesSubscription': {
                '__typename': 'SeriesDownloadSubscription',
                'seriesId': 'series-id',
                'episodeCount': 2,
                'paused': true,
                'series': {
                  '__typename': 'Work',
                  'id': 'series-id',
                  'title': 'Series',
                },
              },
            },
          }),
          200,
        ),
      );
      await resubscribe;
      expect(downloads.seriesSubscriptions.value.single.episodeCount, 2);
    });

    Future<List<PendingReport>> saved(String account) async {
      final store = OfflineStore(account);
      await store.load();
      return store.reports;
    }

    Future<OfflineItem> failedFilm() async {
      final previous = OfflineItem(
        accountId: 'vera',
        work: item('work-film').work,
        partIndex: 0,
        origin: OfflineOrigin.manual,
        status: OfflineStatus.failed,
        sizeBytes: 1,
        fileName: 'original.mkv',
        directory: '${directory.path}/original',
        mediaId: 'selected-source',
        addedAt: DateTime(2026),
        subtitles: const [OfflineSubtitle(index: 0, fileName: 'original.vtt')],
      );
      await (OfflineStore('vera')..items = [previous]).save();
      await downloads.useAccount('vera');
      return downloads.items.value.single;
    }

    test('manual retry keeps its original files even if the default folder changed', () async {
      final seed = await failedFilm();
      final partial = File('${seed.directory}/${seed.fileName}');
      await partial.parent.create();
      await partial.writeAsString('partial');
      downloads.targetDirectory.value = '${directory.path}/new';
      final urls = <String>[];
      final targets = <(String, String)>[];
      var allowed = false;
      enqueue = (task) async {
        final path = Uri.parse(task.url).path;
        urls.add(path);
        if (path.startsWith('/file/')) {
          targets.add((task.taskId, await task.filePath()));
        }
        return allowed;
      };
      var requestNumber = 0;
      respond = (request) async {
        final body = jsonDecode(request.body) as Map<String, dynamic>;
        expect((body['variables'] as Map)['media'], 'selected-source');
        return _deviceDownload('/file/film-${++requestNumber}');
      };
      await expectLater(downloads.retry(seed, null), throwsA(isA<ApiError>()));
      final reloaded = OfflineStore('vera');
      await reloaded.load();
      final rejected = reloaded.items.single;
      expect(rejected.origin, OfflineOrigin.manual);
      expect(rejected.status, OfflineStatus.failed);
      expect(rejected.error, downloadStartError);
      expect(await mediaPathOf(rejected), partial.path);
      expect(await partial.readAsString(), 'partial');
      expect(urls, ['/file/film-1']);

      allowed = true;
      await downloads.retry(downloads.items.value.single, null);
      await reloaded.load();
      expect(reloaded.items.single.origin, OfflineOrigin.manual);
      expect(reloaded.items.single.status, OfflineStatus.queued);
      expect(reloaded.items.single.error, isNull);
      expect(urls, ['/file/film-1', '/file/film-2', '/sub/film']);
      expect(targets, List.filled(2, (seed.taskId, partial.path)));
    });

    test(
      'removing a failed row wins over a retry waiting for its URL',
      () async {
        final seed = await failedFilm();
        final requested = Completer<void>();
        final answer = Completer<http.Response>();
        respond = (_) {
          requested.complete();
          return answer.future;
        };
        final enqueued = <String>[];
        enqueue = (task) async {
          enqueued.add(task.taskId);
          return true;
        };
        final retrying = downloads.retry(seed, null);
        await requested.future;
        final deleting = Completer<void>();
        final deleted = Completer<void>();
        records.onRemove = (_) {
          deleting.complete();
          return deleted.future;
        };
        addTearDown(() => records.onRemove = null);
        final removing = downloads.remove(seed);
        await deleting.future;
        final duplicate = downloads.remove(seed);
        try {
          answer.complete(_deviceDownload('/file/film'));
          await retrying;
          expect(enqueued, isEmpty);
        } finally {
          deleted.complete();
          await Future.wait([removing, duplicate]);
        }
        await downloads.useAccount(null);

        final store = OfflineStore('vera');
        await store.load();
        expect(store.items, isEmpty);
        expect(enqueued, isEmpty);
      },
    );

    test(
      'an audiobook submits later ready parts before reporting failure',
      () async {
        await downloads.useAccount('vera');
        final media = <String>[];
        respond = (request) async {
          final body = jsonDecode(request.body) as Map<String, dynamic>;
          final id = (body['variables'] as Map)['media'] as String;
          media.add(id);
          return id == 'unready'
              ? http.Response('{"data":{"deviceDownload":null}}', 200)
              : _deviceDownload('/file/$id', partIndex: media.length - 1);
        };
        final enqueued = <String>[];
        enqueue = (task) async {
          enqueued.add(Uri.parse(task.url).path);
          return task.url.endsWith('/later');
        };
        await expectLater(
          downloads.keepBook(
            const WorkSummary(
              id: 'audio-book',
              kind: 'AUDIO_BOOK',
              libraryId: 'l',
              title: 'Book',
            ),
            const [
              (mediaId: 'refused', partIndex: 0, extension: 'm4b'),
              (mediaId: 'unready', partIndex: 1, extension: 'm4b'),
              (mediaId: 'later', partIndex: 2, extension: 'm4b'),
            ],
          ),
          throwsA(
            isA<ApiError>().having(
              (error) => error.message,
              'message',
              downloadStartError,
            ),
          ),
        );
        expect(media, ['refused', 'unready', 'later']);
        expect(enqueued, ['/file/refused', '/file/later']);
        final store = OfflineStore('vera');
        await store.load();
        expect(
          store.items.map((row) => (row.partIndex, row.origin, row.status)),
          [
            (0, OfflineOrigin.manual, OfflineStatus.failed),
            (2, OfflineOrigin.manual, OfflineStatus.queued),
          ],
        );
      },
    );

    test(
      'a native refusal after a switch settles only the old manifest',
      () async {
        final seed = await failedFilm();
        final entered = Completer<void>();
        final pending = Completer<bool>();
        enqueue = (_) {
          entered.complete();
          return pending.future;
        };
        respond = (_) async => _deviceDownload('/file/film');
        final retry = expectLater(
          downloads.retry(seed, null),
          throwsA(isA<SessionExpired>()),
        );
        await entered.future;
        await tokens.activate('kid');
        await downloads.useAccount('kid');
        pending.complete(false);
        await retry;

        expect(downloads.items.value, isEmpty);
        final vera = OfflineStore('vera');
        await vera.load();
        expect(vera.items.single.origin, OfflineOrigin.manual);
        expect(vera.items.single.status, OfflineStatus.failed);
      },
    );

    test(
      'a profile switch stops the old flush without touching either queue',
      () async {
        await (OfflineStore('vera')
              ..reports = const [
                PendingReport(workId: 'first', positionMs: 100),
                PendingReport(workId: 'second', positionMs: 200),
              ])
            .save();
        await (OfflineStore('kid')
              ..reports = const [
                PendingReport(workId: 'kid-only', positionMs: 300),
              ])
            .save();
        await downloads.useAccount('vera');
        final pending = Completer<http.Response>();
        final started = Completer<void>();
        final sent = <String?>[];
        respond = (request) async {
          sent.add(request.headers['authorization']);
          if (sent.length != 1) return _progress(200);
          started.complete();
          return pending.future;
        };
        final flush = downloads.flushReports();
        await started.future;

        await tokens.activate('kid');
        await downloads.flushReports(); // The store still belongs to Vera.
        await downloads.useAccount('kid');
        pending.complete(_progress(100));
        await flush;
        await downloads.useAccount(null);

        expect(sent, ['Bearer access-vera']);
        expect((await saved('vera')).map((r) => r.workId), ['first', 'second']);
        expect((await saved('kid')).map((r) => r.workId), ['kid-only']);
      },
    );

    test(
      'a reopened account does not flush while its old request is in flight',
      () async {
        await (OfflineStore(
              'vera',
            )..reports = const [PendingReport(workId: 'film', positionMs: 100)])
            .save();
        await downloads.useAccount('vera');
        final pending = Completer<http.Response>();
        final started = Completer<void>();
        var sent = 0;
        respond = (_) async {
          if (++sent != 1) return _progress(100);
          started.complete();
          return pending.future;
        };
        final flush = downloads.flushReports();
        await started.future;

        await tokens.activate('kid');
        await downloads.useAccount('kid');
        await tokens.activate('vera');
        await downloads.useAccount('vera');
        await downloads.flushReports();
        expect(sent, 1);

        pending.complete(_progress(100));
        await flush;
        await downloads.flushReports();
        await downloads.useAccount(null);
        expect(sent, 2);
        expect(await saved('vera'), isEmpty);
      },
    );

    test(
      'newer progress survives an acknowledgement and coalesces by server',
      () async {
        session.viewer.value = GUserFieldsData(
          (b) => b
            ..id = 'vera'
            ..name = 'Vera'
            ..username = 'vera'
            ..hasPin = false
            ..isAdmin = false
            ..canBrowsePeople = false
            ..role = GUserRole.USER
            ..createdAt = DateTime.utc(2026),
        );
        session.linkedServers.value = [
          GLinkedServerFieldsData(
            (b) => b
              ..id = 'neighbor'
              ..name = 'Neighbor'
              ..origin = 'http://neighbor'
              ..apiKey = 'vera-linked'
              ..syncEnabled = true,
          ),
        ];
        await downloads.useAccount('vera');
        final profile = tokens.profile;
        downloads.queueProgress('same', positionMs: 100, profile: profile);
        downloads.queueProgress(
          'same',
          positionMs: 200,
          profile: profile,
          serverId: 'neighbor',
          played: true,
        );
        final started = Completer<void>();
        final pending = Completer<http.Response>();
        final sent = <(String, String?, String)>[];
        respond = (request) async {
          final body = jsonDecode(request.body) as Map<String, dynamic>;
          sent.add((
            request.url.host,
            request.headers['authorization'],
            body['operationName'] as String,
          ));
          if (sent.length != 1) return _progress(200, field: 'markPlayed');
          started.complete();
          return pending.future;
        };
        final flush = downloads.flushReports();
        await started.future;
        downloads.queueProgress('same', positionMs: 900, profile: profile);
        pending.complete(_progress(100));
        await flush;
        await downloads.useAccount(null);

        expect(sent, [
          ('home', 'Bearer access-vera', 'ReportProgress'),
          ('neighbor', 'Bearer vera-linked', 'MarkPlayed'),
        ]);
        final report = (await saved('vera')).single;
        expect(
          (report.workId, report.serverId, report.positionMs),
          ('same', null, 900),
        );
      },
    );

    test(
      'only a definitive no-target refusal removes a failed report',
      () async {
        const messages = {
          'gone': 'target not found',
          'locked': 'session locked',
          'internal': 'internal server error',
          'unavailable': 'try again later',
        };
        await (OfflineStore('vera')
              ..reports = [
                for (final work in messages.keys)
                  PendingReport(workId: work, positionMs: 100),
                const PendingReport(
                  workId: 'unlinked',
                  positionMs: 100,
                  serverId: 'unknown',
                ),
              ])
            .save();
        respond = (request) async {
          final body = jsonDecode(request.body) as Map<String, dynamic>;
          final id = (body['variables'] as Map)['id'] as String;
          return http.Response(
            jsonEncode({
              'errors': [
                {
                  'message': messages[id],
                  if (id == 'internal') 'extensions': {'code': 'INTERNAL'},
                  if (id == 'locked') 'extensions': {'code': 'SESSION_LOCKED'},
                },
              ],
            }),
            200,
          );
        };
        await downloads.useAccount('vera');
        await downloads.flushReports();
        await downloads.useAccount(null);

        expect((await saved('vera')).map((r) => r.workId), [
          'locked',
          'internal',
          'unavailable',
          'unlinked',
        ]);
      },
    );

    test('a shift the server can no longer place stops being resent', () async {
      const messages = {
        0: 'subtitle track not found',
        1: 'storage error',
        2: 'media file not found',
      };
      await (OfflineStore('vera')
            ..items = [
              OfflineItem(
                accountId: 'vera',
                work: item('work-film').work,
                partIndex: 0,
                origin: OfflineOrigin.manual,
                status: OfflineStatus.complete,
                sizeBytes: 1,
                fileName: 'film.mkv',
                directory: '${directory.path}/film',
                mediaId: 'film-file',
                addedAt: DateTime(2026),
                subtitles: [
                  for (final index in messages.keys)
                    OfflineSubtitle(
                      index: index,
                      fileName: '$index.vtt',
                      offsetMs: 2000,
                      shiftUnsaved: true,
                    ),
                ],
              ),
            ])
          .save();
      respond = (request) async {
        final body = jsonDecode(request.body) as Map<String, dynamic>;
        final index = (body['variables'] as Map)['index'] as int;
        return http.Response(
          jsonEncode({
            'errors': [
              {'message': messages[index]},
            ],
          }),
          200,
        );
      };
      await downloads.useAccount('vera');
      await downloads.flushReports();

      final subtitles = downloads.items.value.single.subtitles;
      expect(
        [for (final s in subtitles) (s.index, s.offsetMs, s.shiftUnsaved)],
        [(0, 2000, false), (1, 2000, true), (2, 2000, false)],
      );
    });
  });
}
