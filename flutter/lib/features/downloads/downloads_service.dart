// SPDX-License-Identifier: AGPL-3.0-only
//
// Offline titles. background_downloader owns the transfers, natively: URLSession
// background tasks on iOS and macOS, WorkManager on Android, so they carry on with
// the app suspended or gone. This keeps the manifest of what's held, mirrors
// transfer updates into signals, and reconciles with the server's automatic plan.
//
// Downloads belong to an account. Each person signed in on the device has a
// manifest and a folder of their own, and this holds the active one's: the
// downloader is shared, so a transfer says whose it is in its id, and an update
// for anyone else's is left for their manifest to catch up on when they're back.
//
// iOS gives no guarantee about when an app runs in the background, so everything
// wanted is handed to the system at once rather than one at a time: the transfers
// then finish whether or not Dart ever wakes. See this folder's AGENTS.md.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:background_downloader/background_downloader.dart';
import 'package:ferry/ferry.dart';
import 'package:flutter/widgets.dart' show AppLifecycleListener;
import 'package:flutter/foundation.dart';
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/automatic_download_plan.req.gql.dart';
import '../../graphql/queries/__generated__/create_export_job.req.gql.dart';
import '../../graphql/queries/__generated__/device_download.req.gql.dart';
import '../../graphql/queries/__generated__/device_series_subscriptions.req.gql.dart';
import '../../graphql/queries/__generated__/mark_played.req.gql.dart';
import '../../graphql/queries/__generated__/register_device.req.gql.dart';
import '../../graphql/queries/__generated__/remove_device_series_subscription.req.gql.dart';
import '../../graphql/queries/__generated__/report_progress.req.gql.dart';
import '../../graphql/queries/__generated__/set_device_series_subscription.req.gql.dart';
import '../../graphql/queries/__generated__/set_subtitle_offset.req.gql.dart';
import '../../graphql/queries/__generated__/update_device.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/device_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/download_fields.data.gql.dart';
import '../../models/work.dart';
import '../../services/device_identity.dart';
import '../../services/graphql.dart';
import '../../services/network_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../books/audiobook_service.dart';
import '../music/offline/music_manifest.dart';
import '../player/capabilities.dart';
import '../player/decoder_probe.dart';
import '../player/decoders.dart';
import '../player/playback_service.dart';
import 'download_models.dart';
import 'smart_planner.dart';

const _mediaGroup = 'noflex.media';
const _extrasGroup = 'noflex.extras';
const _storageDir = 'offline';
const _targetKey = 'noflex.downloadDirectory';
const _manifestName = 'manifest.json';
const _evictionSuffix = '.noflex-eviction';

/// Stamped while the app is on screen for the separate headless Photos backup.
const foregroundStampKey = 'noflex.foregroundAt';

/// Where [accountId]'s downloads live, under the app's own storage.
String offlineDirectory(String accountId) => p.join(_storageDir, accountId);

/// The folder for [account]'s downloads inside one the viewer chose, or null
/// for the app's own storage. Named for people browsing it, with enough of the
/// id that two people of one name don't share it.
String? chosenDirectory(String? target, StoredAccount account) => target == null
    ? null
    : p.join(
        target,
        safeFileName(
          '${account.name} [${account.userId.substring(account.userId.length - 8)}]',
        ),
      );

/// One account's offline manifest on disk. With no account it saves nowhere.
class OfflineStore {
  OfflineStore(this.accountId);

  final String? accountId;
  List<OfflineItem> items = const [];
  List<PendingReport> reports = const [];
  List<OfflineItem> _evicted = const [];

  /// Music kept here: its sources, its tracks' facts, and listens waiting
  /// for the server.
  MusicManifest music = MusicManifest.empty;

  /// Transfers stopped when their profile was locked, to start again when
  /// it's opened.
  List<String> held = const [];

  static Future<Directory> _root() async {
    final base = await getApplicationSupportDirectory();
    return Directory(p.join(base.path, _storageDir));
  }

  /// Every account with a manifest here, signed in or not.
  static Future<List<String>> accountIds() async {
    final root = await _root();
    if (!root.existsSync()) return const [];
    return [
      for (final entry in root.listSync())
        if (entry is Directory &&
            File(p.join(entry.path, _manifestName)).existsSync())
          p.basename(entry.path),
    ];
  }

  Future<File> _file() async {
    final directory = Directory(p.join((await _root()).path, accountId));
    await directory.create(recursive: true);
    return File(p.join(directory.path, _manifestName));
  }

  Future<void> load() async {
    if (accountId == null) return;
    try {
      final file = await _file();
      if (!file.existsSync()) return;
      final json =
          jsonDecode(await file.readAsString()) as Map<String, dynamic>;
      items = [
        for (final item in json['items'] as List? ?? const [])
          OfflineItem.fromJson((item as Map).cast<String, dynamic>()),
      ];
      reports = [
        for (final report in json['reports'] as List? ?? const [])
          PendingReport.fromJson((report as Map).cast<String, dynamic>()),
      ];
      held = [...(json['held'] as List? ?? const []).cast<String>()];
      final music = json['music'];
      if (music is Map) {
        this.music = MusicManifest.fromJson(music.cast<String, dynamic>());
      }
      _evicted = [
        for (final row in json['evicted'] as List? ?? const [])
          OfflineItem.fromJson((row as Map).cast<String, dynamic>()),
      ];
      final support = file.parent.parent.parent.path;
      final committed = {
        for (final row in _evicted) ..._offlinePaths(row, support),
      };
      for (final row in items) {
        for (final path in _offlinePaths(row, support)) {
          if (!committed.contains(path)) _restoreEviction(path);
        }
      }
      _cleanEvicted(support);
    } catch (error) {
      debugPrint('offline manifest unreadable: $error');
    }
  }

  Future<void> _lastSave = Future.value();

  /// One at a time: they share a temp file, which the first to finish would
  /// rename away from the rest. Each writes what's current when its turn comes.
  Future<void> save() =>
      _lastSave = _lastSave.catchError((Object _) {}).then((_) => _write());

  String _contents() => jsonEncode({
    'items': [for (final item in items) item.toJson()],
    'reports': [for (final report in reports) report.toJson()],
    'held': held,
    if (!music.isEmpty) 'music': music.toJson(),
    if (_evicted.isNotEmpty)
      'evicted': [for (final row in _evicted) row.toJson()],
  });

  Future<void> _write() async {
    if (accountId == null || _deleted) return;
    final file = await _file();
    final temp = File('${file.path}.tmp');
    await temp.writeAsString(_contents());
    await temp.rename(file.path);
  }

  Future<bool> _commitEviction(
    String support,
    List<OfflineItem> parts,
    bool Function() isCurrent,
    void Function() committed,
  ) {
    final next = _lastSave.catchError((Object _) {}).then((_) {
      if (_deleted || !isCurrent() || !parts.every(items.contains)) {
        return false;
      }
      final paths = {for (final part in parts) ..._offlinePaths(part, support)};
      final staged = <String>[];
      final previous = items;
      final oldEvicted = _evicted;
      try {
        for (final path in paths) {
          final backup = '$path$_evictionSuffix';
          if (_pathExists(backup) || Directory(path).existsSync()) {
            throw FileSystemException('Cannot stage offline copy', path);
          }
          if (!_pathExists(path)) continue;
          File(path).renameSync(backup);
          staged.add(path);
        }
        final removed = parts.map((row) => row.taskId).toSet();
        items = [
          for (final row in previous)
            if (!removed.contains(row.taskId)) row,
        ];
        _evicted = [...oldEvicted, ...parts];
        // The old manifest restores staged files; the renamed manifest discards
        // them. Do not yield between the ownership check and that decision.
        final file = p.join(
          support,
          offlineDirectory(accountId!),
          _manifestName,
        );
        File('$file.tmp')
          ..writeAsStringSync(_contents())
          ..renameSync(file);
      } on FileSystemException catch (error) {
        items = previous;
        _evicted = oldEvicted;
        for (final path in staged.reversed) {
          _restoreEviction(path);
        }
        debugPrint('offline cleanup: $error');
        return false;
      }
      _cleanEvicted(support);
      committed();
      return true;
    });
    _lastSave = next.then<void>((_) {}, onError: (Object _, StackTrace _) {});
    return next;
  }

  void _cleanEvicted(String support) {
    _evicted = [
      for (final row in _evicted)
        if (_offlinePaths(
          row,
          support,
        ).map(_discardEviction).toList().contains(false))
          row,
    ];
  }

  bool _deleted = false;

  /// Remove the manifest and the folder it's in, once its files are gone. A
  /// save still waiting writes nothing.
  Future<void> delete() async {
    if (accountId == null) return;
    _deleted = true;
    await _lastSave.catchError((Object _) {});
    final directory = Directory(p.join((await _root()).path, accountId));
    if (directory.existsSync()) await directory.delete(recursive: true);
  }
}

String safeFileName(String value) => value
    .replaceAll(RegExp(r'[<>:"/\\|?*\x00-\x1f]'), ' ')
    .replaceAll(RegExp(r'\s+'), ' ')
    .trim();

/// A readable name, for folders people browse themselves.
String offlineFileName(
  WorkSummary work,
  int partIndex, {
  String extension = 'mkv',
}) {
  final title = safeFileName(
    work.isEpisode && work.seriesTitle != null
        ? '${work.seriesTitle} ${work.subtitle.replaceAll(' · ', '')}'
        : work.title,
  );
  final part = partIndex > 0 ? ' part ${partIndex + 1}' : '';
  return '$title$part [${work.id.substring(work.id.length - 8)}].$extension';
}

typedef EnqueueDownloadTask = Future<bool> Function(DownloadTask task);

Future<bool> _nativeEnqueue(DownloadTask task) =>
    FileDownloader().enqueue(task);

const downloadStartError = 'Couldn’t start the download. Try again.';

/// Whether the native downloader accepted the primary transfer.
Future<bool> enqueueTransfer(
  OfflineItem item,
  String url, {
  required bool wifiOnly,
  EnqueueDownloadTask enqueue = _nativeEnqueue,
}) async {
  final task = DownloadTask(
    taskId: item.taskId,
    group: _mediaGroup,
    url: url,
    filename: item.fileName,
    directory: item.directory ?? offlineDirectory(item.accountId),
    baseDirectory: item.directory != null
        ? BaseDirectory.root
        : BaseDirectory.applicationSupport,
    updates: Updates.statusAndProgress,
    requiresWiFi: wifiOnly,
    allowPause: true,
    retries: 5,
    displayName: item.work.heading,
    // The finished notification's title: a book is ready to read, not watch.
    metaData: '${OfflineUse.of(item.work.kind).ready} offline',
  );
  try {
    return await enqueue(task);
  } on Exception catch (error) {
    debugPrint('start download: ${error.runtimeType}');
    return false;
  }
}

Future<void> enqueueExtras(
  OfflineItem item,
  WantedFile file, {
  required String Function(String) absolute,
  EnqueueDownloadTask enqueue = _nativeEnqueue,
  bool Function()? isCurrent,
}) async {
  final poster = item.posterFile;
  final posterUrl =
      file.work.images
          .where((image) => image.kind == 'PRIMARY')
          .firstOrNull
          ?.url ??
      (file.work.images.isEmpty ? null : file.work.images.first.url);
  final tasks = <DownloadTask>[
    if (poster != null && posterUrl != null)
      DownloadTask(
        taskId: '${item.taskId}-poster',
        group: _extrasGroup,
        url: '${absolute(posterUrl)}&w=480',
        filename: poster,
        directory: offlineDirectory(item.accountId),
        baseDirectory: BaseDirectory.applicationSupport,
        updates: Updates.none,
        retries: 3,
      ),
    for (final saved in item.subtitles)
      if (file.subtitles.where((s) => s.index == saved.index).firstOrNull
          case final subtitle?)
        DownloadTask(
          taskId: '${item.taskId}-sub-${subtitle.index}',
          group: _extrasGroup,
          url: absolute(subtitle.url),
          filename: saved.fileName,
          directory: offlineDirectory(item.accountId),
          baseDirectory: BaseDirectory.applicationSupport,
          updates: Updates.none,
          retries: 3,
        ),
  ];
  for (final task in tasks) {
    if (isCurrent?.call() == false) return;
    try {
      await enqueue(task);
    } on Exception catch (error) {
      debugPrint('start download extra: ${error.runtimeType}');
    }
  }
}

OfflineItem itemFor(
  WantedFile file,
  OfflineOrigin origin, {
  required String accountId,
  String? directory,
  String? mediaId,
  String? subscriptionSeriesId,
}) => OfflineItem(
  accountId: accountId,
  work: file.work,
  partIndex: file.partIndex,
  origin: origin,
  subscriptionSeriesId: subscriptionSeriesId,
  status: OfflineStatus.queued,
  sizeBytes: file.sizeBytes,
  fileName: offlineFileName(
    file.work,
    file.partIndex,
    extension: file.extension,
  ),
  addedAt: DateTime.now(),
  directory: directory,
  serverId: file.work.server?.id,
  mediaId: mediaId,
  optimized: file.optimized,
  // What's been watched so far, so an offline resume starts in the right place.
  positionMs: file.work.userData?.positionMs ?? 0,
  played: file.work.userData?.played ?? false,
  posterFile: file.work.images.isEmpty ? null : '${file.key}-poster.jpg',
  subtitles: [
    for (final subtitle in file.subtitles)
      OfflineSubtitle(
        index: subtitle.index,
        fileName: '${file.key}-${subtitle.index}.vtt',
        language: subtitle.language,
        title: subtitle.title,
        forced: subtitle.forced,
        isDefault: subtitle.isDefault,
        offsetMs: subtitle.offsetMs,
      ),
  ],
);

WantedFile wantedFromDownload(
  GDownloadFields download, {
  ServerRef? server,
  String extension = 'mkv',
}) {
  final work = download.work;
  return WantedFile(
    work: WorkSummary.fromCard(
      work,
      seriesTitle: work.seriesTitle,
      overview: work.overview,
      server: server,
    ),
    partIndex: download.partIndex,
    url: download.url,
    sizeBytes: download.sizeBytes,
    extension: extension,
    optimized: download.optimized,
    subtitles: [
      for (final subtitle in download.subtitles)
        WantedSubtitle(
          index: subtitle.index,
          url: subtitle.url,
          language: subtitle.language,
          title: subtitle.title,
          forced: subtitle.forced,
          isDefault: subtitle.Gdefault,
          offsetMs: subtitle.offsetMs,
        ),
    ],
  );
}

Future<String?> mediaPathOf(OfflineItem item) async {
  if (item.directory != null) return p.join(item.directory!, item.fileName);
  final base = await getApplicationSupportDirectory();
  return p.join(base.path, offlineDirectory(item.accountId), item.fileName);
}

Iterable<String> _offlinePaths(OfflineItem item, String support) sync* {
  final root = p.join(support, offlineDirectory(item.accountId));
  yield p.join(item.directory ?? root, item.fileName);
  if (item.posterFile case final poster?) yield p.join(root, poster);
  for (final subtitle in item.subtitles) {
    yield p.join(root, subtitle.fileName);
  }
}

Future<void> deleteOfflineFiles(OfflineItem item) async {
  final base = await getApplicationSupportDirectory();
  for (final path in _offlinePaths(item, base.path)) {
    try {
      await File(path).delete();
    } on FileSystemException {
      // Already gone.
    }
  }
}

bool _pathExists(String path) =>
    FileSystemEntity.typeSync(path, followLinks: false) !=
    FileSystemEntityType.notFound;

void _restoreEviction(String path) {
  final staged = '$path$_evictionSuffix';
  try {
    if (_pathExists(staged) && !_pathExists(path)) {
      File(staged).renameSync(path);
    }
  } on FileSystemException catch (error) {
    debugPrint('restore offline copy: $error');
  }
}

bool _discardEviction(String path) {
  final staged = '$path$_evictionSuffix';
  try {
    if (_pathExists(staged)) File(staged).deleteSync();
    return true;
  } on FileSystemException catch (error) {
    debugPrint('discard offline staging file: $error');
    return false;
  }
}

class DownloadSeriesSubscription {
  const DownloadSeriesSubscription({
    required this.seriesId,
    required this.title,
    required this.episodeCount,
    required this.paused,
  });

  final String seriesId;
  final String title;
  final int episodeCount;
  final bool paused;
}

typedef _DeviceScope = (OfflineStore, ActiveProfile, GDeviceFields);

class _CapacitySubmission {
  final accepted = <OfflineItem>[];
  final extras = <Future<void> Function()>[];
}

class DownloadsService {
  DownloadsService({EnqueueDownloadTask enqueue = _nativeEnqueue})
    : _enqueueTask = enqueue;

  final EnqueueDownloadTask _enqueueTask;
  final _starting = <String, ({String accountId, Future<bool> result})>{};
  final _capacityPending = <String, Future<void>>{};
  final _removing = <(OfflineStore, String), Future<void>>{};
  var _store = OfflineStore(null);
  String? _storeOrigin;
  int _accountChange = 0;
  OfflineStore? _retiring;
  ActiveProfile? _locking;
  StreamSubscription<TaskUpdate>? _updates;
  Timer? _periodic;
  Timer? _saveDebounce;
  Timer? _stamp;
  AppLifecycleListener? _lifecycle;
  void Function()? _stopWatching;
  bool _foreground = true;
  int _lifecycleChange = 0;
  bool _reconciling = false;
  bool _reconcileAgain = false;
  int _automaticIntent = 0;
  int _automaticEdits = 0;
  int _subscriptionsRead = 0;
  Future<void> _subscriptionsWrite = Future.value();
  (ActiveProfile, String)? _subscriptionsOwner;
  int _heldOffset = 0;
  final _progressDuringPlan = <String>{};
  final _flushing = <(String, String)>{};
  String _supportPath = '';

  final items = signal<List<OfflineItem>>(const []);
  final seriesSubscriptions = signal<List<DownloadSeriesSubscription>>(
    const [],
  );

  /// The active account's kept music (`features/music/offline/`).
  final music = signal(MusicManifest.empty);

  /// The folder new downloads go to; null is the app's own storage.
  final targetDirectory = signal<String?>(null);

  /// Bytes taken by finished files.
  late final usedBytes = computed(
    () => items.value
        .where((i) => i.isFinished)
        .fold<int>(0, (sum, i) => sum + i.sizeBytes),
  );

  GraphqlService get _graphql => getIt<GraphqlService>();
  SessionService get _session => getIt<SessionService>();

  bool get _wifiOnly => _session.device.value?.downloadsWifiOnly ?? true;

  Future<void> load() async {
    _supportPath = (await getApplicationSupportDirectory()).path;
    final prefs = await SharedPreferences.getInstance();
    targetDirectory.value = prefs.getString(_targetKey);
    await _configure();
    _updates = FileDownloader().updates.listen(_onUpdate);
    await FileDownloader().start();
    final network = getIt<NetworkService>();
    _stopWatching = effect(() {
      final device = _session.device.value;
      final phase = _session.phase.value;
      final userId = _session.tokens.activeId.value;
      _session.tokens.origin.value;
      final online = network.online.value;
      network.changes.value;
      untracked(() {
        if (_subscriptionsOwner case (final profile, final id)) {
          if (_session.tokens.profile != profile ||
              device?.id != id ||
              phase != AppPhase.app) {
            _clearSeriesSubscriptions();
          }
        }
        if (userId != null &&
            device != null &&
            online &&
            phase == AppPhase.app) {
          if (_subscriptionsOwner == null) {
            unawaited(_refreshSeriesOnOpen());
          }
          unawaited(reconcile());
        }
      });
    });
    _lifecycle = AppLifecycleListener(onResume: _onResume, onHide: _onPause);
    await _startForegroundWork();
  }

  /// Whose downloads these are from now on, or nobody's with null. The session
  /// says so as someone is chosen or leaves. Transfers of whoever was here carry
  /// on in the downloader, and their manifest catches up when they're back.
  Future<void> useAccount(String? accountId) async {
    final profile = _graphql.tokens.profile;
    final change = ++_accountChange;
    if (accountId == _store.accountId && profile.origin == _storeOrigin) return;
    _automaticIntent++;
    _heldOffset = 0;
    _clearSeriesSubscriptions();
    bool current() =>
        change == _accountChange && _graphql.tokens.profile == profile;
    if (accountId != null) {
      await _capacityPending[accountId];
      await _finishStarting(accountId);
      await Future.wait([
        for (final entry in _removing.entries)
          if (entry.key.$1.accountId == accountId) entry.value,
      ]);
    }
    if (!current()) return;
    _saveDebounce?.cancel();
    await _store.save();
    final store = OfflineStore(accountId);
    await store.load();
    if (!current()) return;
    _store = store;
    _storeOrigin = profile.origin;
    batch(() {
      items.value = store.items;
      music.value = store.music;
    });
    await _release(store, profile);
    await _syncWithDownloader(store);
  }

  /// Stop the active account's transfers before its session is locked. Their
  /// URLs carry tokens the lock refuses, so left running they'd fail; stopped,
  /// they pick up from [_release] with the same URLs, which the PIN makes good
  /// again. What the viewer paused themselves is left paused.
  Future<void> hold() async {
    final store = _store;
    final profile = _graphql.tokens.profile;
    _locking = profile;
    _automaticIntent++;
    final held = <String>[];
    for (final item in store.items) {
      if (!_ownsReports(store, profile)) break;
      if (item.isFinished ||
          item.status == OfflineStatus.failed ||
          item.status == OfflineStatus.paused) {
        continue;
      }
      final task = await FileDownloader().taskForId(item.taskId);
      if (!_ownsReports(store, profile)) break;
      if (task is! DownloadTask) continue;
      // Only a running transfer can pause; one still queued is taken out, and
      // goes back in from its record.
      if (!await FileDownloader().pause(task)) {
        await FileDownloader().cancelTaskWithId(item.taskId);
      }
      held.add(item.taskId);
    }
    if (held.isEmpty) return;
    store.held = held;
    if (identical(store, _store)) _saveDebounce?.cancel();
    await store.save();
  }

  Future<void> _release(OfflineStore store, ActiveProfile profile) async {
    for (final taskId in store.held) {
      final record = await FileDownloader().database.recordForId(taskId);
      if (!_ownsReports(store, profile)) break;
      final task = record?.task;
      if (task is DownloadTask) {
        if (record!.status == TaskStatus.paused) {
          await FileDownloader().resume(task);
        } else {
          await FileDownloader().enqueue(task);
        }
      }
      store.held = store.held.where((id) => id != taskId).toList();
      await store.save();
    }
  }

  /// Photos backup shares a session, not the media manifest.
  Future<void> _startForegroundWork() async {
    final change = _lifecycleChange;
    _periodic?.cancel();
    _stamp?.cancel();
    _periodic = Timer.periodic(
      const Duration(minutes: 30),
      (_) => unawaited(reconcile()),
    );
    await _markForeground();
    if (change != _lifecycleChange) return;
    _stamp = Timer.periodic(
      const Duration(minutes: 1),
      (_) => unawaited(_markForeground()),
    );
  }

  void _onPause() {
    _foreground = false;
    _lifecycleChange++;
    _automaticIntent++;
    _periodic?.cancel();
    _stamp?.cancel();
    _saveNow();
    unawaited(_clearForeground());
  }

  Future<void> _onResume() async {
    final change = ++_lifecycleChange;
    final tokens = _graphql.tokens;
    final before = tokens.profile;
    _foreground = false;
    try {
      await _startForegroundWork();
      if (tokens.profile == before && change == _lifecycleChange) {
        await tokens.reloadTokens();
        if (change == _lifecycleChange) await _session.lostWhileAway();
      }
      // Only the downloader records, not the manifest, change while suspended.
      if (change == _lifecycleChange) await _syncWithDownloader(_store);
    } on Exception catch (error) {
      debugPrint('downloads resume: $error');
    } finally {
      if (change == _lifecycleChange) {
        _foreground = true;
        unawaited(_refreshSeriesOnOpen());
        unawaited(reconcile());
      }
    }
  }

  static Future<void> _clearForeground() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.remove(foregroundStampKey);
  }

  static Future<void> _markForeground() async {
    final prefs = await SharedPreferences.getInstance();
    await prefs.setInt(
      foregroundStampKey,
      DateTime.now().millisecondsSinceEpoch,
    );
  }

  Future<void> _configure() async {
    await FileDownloader().configure(
      globalConfig: [
        (Config.requestTimeout, const Duration(seconds: 60)),
        // On iOS a resource timeout ends a task, however it's doing. A film
        // over a slow link, after a wait for Wi-Fi, takes far longer than the
        // default 4 hours. It can only be set before the first task runs.
        (Config.resourceTimeout, const Duration(days: 7)),
        // Leave room for the system; a full disk breaks more than downloads.
        (Config.checkAvailableSpace, 1024),
        (Config.excludeFromCloudBackup, Config.always),
        // Android's cache quota is too small for films, and it can vanish.
        (Config.useCacheDir, Config.never),
      ],
    );
    FileDownloader().configureNotificationForGroup(
      _mediaGroup,
      running: const TaskNotification('Downloading', '{displayName}'),
      complete: const TaskNotification('{metaData}', '{displayName}'),
      error: const TaskNotification('Download stopped', '{displayName}'),
      progressBar: true,
    );
  }

  /// Transfers carry on without the app, so the manifest can be behind.
  Future<void> _syncWithDownloader(OfflineStore store) async {
    if (!identical(store, _store) || store.items.isEmpty) return;
    final records = await FileDownloader().database.allRecords(
      group: _mediaGroup,
    );
    if (!identical(store, _store)) return;
    final byId = {for (final record in records) record.taskId: record};
    var changed = false;
    final next = [
      for (final item in store.items)
        () {
          final record = byId[item.taskId];
          if (record == null || item.isFinished) return item;
          final status = _statusFrom(record.status);
          if (status == item.status && record.progress == item.progress) {
            return item;
          }
          changed = true;
          return item.copyWith(
            status: status,
            progress: record.progress < 0 ? item.progress : record.progress,
          );
        }(),
    ];
    if (changed) _setItems(next);
    for (final item in next) {
      if (!identical(store, _store)) return;
      if (item.isFinished) await _recordSize(item.taskId);
    }
  }

  /// An export's size isn't known until it's here, and what's kept on the
  /// device is counted from these.
  Future<void> _recordSize(String taskId) async {
    final store = _store;
    final item = store.items.where((i) => i.taskId == taskId).firstOrNull;
    if (item == null || item.sizeBytes > 0) return;
    final path = await localPathOf(item);
    if (path == null) return;
    try {
      final size = await File(path).length();
      if (identical(store, _store)) {
        _update(
          taskId,
          (row) =>
              row.addedAt == item.addedAt ? row.copyWith(sizeBytes: size) : row,
        );
      }
    } on FileSystemException {
      // The copy can be removed before its size is recorded.
    }
  }

  static OfflineStatus _statusFrom(TaskStatus status) => switch (status) {
    TaskStatus.running => OfflineStatus.downloading,
    TaskStatus.complete => OfflineStatus.complete,
    TaskStatus.paused => OfflineStatus.paused,
    TaskStatus.notFound ||
    TaskStatus.failed ||
    TaskStatus.canceled => OfflineStatus.failed,
    TaskStatus.enqueued || TaskStatus.waitingToRetry => OfflineStatus.queued,
  };

  void _onUpdate(TaskUpdate update) {
    if (update.task.group != _mediaGroup) return;
    final id = update.task.taskId;
    switch (update) {
      case TaskStatusUpdate():
        final status = _statusFrom(update.status);
        _update(
          id,
          (item) => item.copyWith(
            status: status,
            progress: status == OfflineStatus.complete ? 1 : item.progress,
            error: status == OfflineStatus.failed
                ? update.exception?.description ?? 'The download stopped.'
                : null,
            clearError: status != OfflineStatus.failed,
          ),
        );
        if (status == OfflineStatus.complete) {
          _saveNow();
          unawaited(_recordSize(id));
        }
      case TaskProgressUpdate():
        if (update.progress >= 0) {
          _update(
            id,
            (item) => item.copyWith(
              progress: update.progress,
              status: OfflineStatus.downloading,
            ),
          );
        }
    }
  }

  void _update(String taskId, OfflineItem Function(OfflineItem) change) {
    // Someone else's transfer: theirs to hear about when they're active.
    if (!_store.items.any((item) => item.taskId == taskId)) return;
    _setItems([
      for (final item in _store.items)
        item.taskId == taskId ? change(item) : item,
    ]);
  }

  void _setItems(List<OfflineItem> next, {bool saveLater = true}) {
    _store.items = next;
    items.value = next;
    if (!saveLater) return;
    _saveDebounce?.cancel();
    _saveDebounce = Timer(const Duration(seconds: 2), _saveNow);
  }

  void _saveNow() {
    _saveDebounce?.cancel();
    unawaited(_store.save());
  }

  /// Whose downloads are held now; null for nobody's.
  String? get accountId => _store.accountId;

  /// What this device may hold, from its settings on the server.
  int? get budgetBytes => _session.device.peek()?.downloadBudgetBytes;

  /// Changes the active account's kept music and saves it.
  void editMusic(MusicManifest Function(MusicManifest music) change) {
    final store = _store;
    if (store.accountId == null) return;
    store.music = change(store.music);
    music.value = store.music;
    _saveDebounce?.cancel();
    _saveDebounce = Timer(const Duration(seconds: 2), _saveNow);
  }

  /// Keeps [file] for the viewer, as a download they chose. False when the
  /// downloader refused it.
  Future<bool> keepFile(WantedFile file, {String? mediaId}) =>
      _enqueue(file, OfflineOrigin.manual, mediaId: mediaId);

  /// A finished copy of the first part, which is what playing a title opens.
  OfflineItem? completedFor(String workId) {
    for (final item in _store.items) {
      if (item.work.id == workId && item.isFinished && item.partIndex == 0) {
        return item;
      }
    }
    return null;
  }

  /// Every file for a work, reactively, for a button to reflect.
  List<OfflineItem> itemsFor(String workId) => [
    for (final item in items.value)
      if (item.work.id == workId) item,
  ];

  Future<String?> localPathOf(OfflineItem item) => mediaPathOf(item);

  Future<String?> localSubtitlePath(
    OfflineItem item,
    OfflineSubtitle subtitle,
  ) async {
    final path = p.join(
      _supportPath,
      offlineDirectory(item.accountId),
      subtitle.fileName,
    );
    return File(path).existsSync() ? path : null;
  }

  String? localPosterPath(OfflineItem item) {
    final file = item.posterFile;
    if (file == null) return null;
    final path = p.join(_supportPath, offlineDirectory(item.accountId), file);
    return File(path).existsSync() ? path : null;
  }

  /// Keep one version of a title on this device. Returns false when the server
  /// has nothing this device can play yet; an export can stand in. Throws if
  /// the transfer cannot start locally. [server] is the linked source.
  Future<bool> download(
    MediaVersion version, {
    WorkSummary? seed,
    ServerRef? server,
  }) async {
    final store = _store;
    final profile = _graphql.tokens.profile;
    bool current() => _ownsReports(store, profile) && _sourceCurrent(server);
    final answer = await _deviceDownload(
      version.id,
      profile,
      current,
      server: server,
    );
    if (!current()) throw const SessionExpired();
    if (answer == null) return false;
    final file = wantedFromDownload(answer, server: server);
    unawaited(_ensurePermission());
    await _enqueueManual(file, version.id);
    return true;
  }

  /// How this device keeps [mediaId]: `deviceDownload`'s answer, whose URL
  /// lasts as long as a transfer may wait for Wi-Fi. Null while the server
  /// has nothing this device plays.
  Future<GDownloadFields?> _deviceDownload(
    String mediaId,
    ActiveProfile profile,
    bool Function() current, {
    ServerRef? server,
  }) async {
    if (!current()) throw const SessionExpired();
    final device = _session.identity.id;
    if (server != null) await _registerOn(server, profile, device, current);
    if (!current()) throw const SessionExpired();
    final data = await _graphql.run(
      GDeviceDownloadReq(
        (b) => b
          ..context = profileRequest(profile, isCurrent: current)
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.device = device
          ..vars.media = mediaId,
      ),
      server: server,
    );
    return data.deviceDownload;
  }

  /// Keep a book's files on this device, as they're stored on the server:
  /// an ebook's file, or every part of an audiobook. Each comes from
  /// `deviceDownload`, as a title's does, never from a file URL that runs
  /// out in six hours while a transfer waits.
  Future<void> keepBook(
    WorkSummary work,
    List<({String mediaId, int partIndex, String extension})> files,
  ) async {
    final store = _store;
    final profile = _graphql.tokens.profile;
    unawaited(_ensurePermission());
    var unready = false;
    var refused = false;
    bool current() =>
        _ownsReports(store, profile) && _sourceCurrent(work.server);
    for (final file in files) {
      final answer = await _deviceDownload(
        file.mediaId,
        profile,
        current,
        server: work.server,
      );
      if (!current()) throw const SessionExpired();
      if (answer == null) {
        unready = true;
        continue;
      }
      final accepted = await _enqueue(
        WantedFile(
          work: work,
          partIndex: file.partIndex,
          url: answer.url,
          sizeBytes: answer.sizeBytes,
          extension: file.extension,
        ),
        OfflineOrigin.manual,
        mediaId: file.mediaId,
      );
      if (!accepted) refused = true;
    }
    if (refused) throw ApiError(downloadStartError);
    if (unready) {
      throw ApiError(
        'Some files for “${work.title}” aren’t ready to download.',
      );
    }
  }

  Future<void> _registerOn(
    ServerRef server,
    ActiveProfile profile,
    String device,
    bool Function() current,
  ) async {
    final decoders = await getIt<DecoderProbeService>().ready();
    if (!current()) throw const SessionExpired();
    await _graphql.run(
      GRegisterDeviceReq((b) {
        b.context = profileRequest(profile, isCurrent: current);
        b.vars
          ..id = device
          ..name = getIt<DeviceIdentity>().name
          ..capabilities.replace(buildCapabilities(decoders));
      }),
      server: server,
    );
  }

  ServerRef? _linked(String? id) {
    if (id == null) return null;
    final session = _session;
    final viewer = session.viewer.peek();
    return viewer == null || viewer.id != session.tokens.profile.userId
        ? null
        : session.connectedServers
              .peek()
              .where((server) => server.id == id)
              .firstOrNull;
  }

  bool _sourceCurrent(ServerRef? server) {
    if (server == null) return true;
    final linked = _linked(server.id);
    return linked?.origin == server.origin && linked?.apiKey == server.apiKey;
  }

  /// [item]'s work, with its linked server if the session has that server.
  WorkSummary workOf(OfflineItem item) => item.serverId == null
      ? item.work
      : item.work.withServer(_linked(item.serverId));

  Future<void> _ensurePermission() async {
    try {
      final permissions = FileDownloader().permissions;
      final status = await permissions.status(PermissionType.notifications);
      if (status != PermissionStatus.granted) {
        await permissions.request(PermissionType.notifications);
      }
    } on Exception catch (error) {
      debugPrint('download notifications: $error');
    }
  }

  Future<void> _enqueueManual(WantedFile file, String mediaId) async {
    if (!await _enqueue(file, OfflineOrigin.manual, mediaId: mediaId)) {
      throw ApiError(downloadStartError);
    }
  }

  Future<bool> _enqueue(
    WantedFile file,
    OfflineOrigin origin, {
    String? mediaId,
    String? subscriptionSeriesId,
    bool? wifiOnly,
    bool Function()? isCurrent,
    _CapacitySubmission? submission,
  }) async {
    final tokens = _graphql.tokens;
    final store = _store;
    final profile = tokens.profile;
    bool current() =>
        _ownsReports(store, profile) &&
        !_isRetiring(store) &&
        _locking != profile &&
        _sourceCurrent(file.work.server) &&
        (isCurrent?.call() ?? true);
    final account = tokens.account(store.accountId);
    if (account == null || !current()) throw const SessionExpired();
    if (_removing.containsKey((store, '${account.userId}-${file.key}'))) {
      return false;
    }
    final existing = store.items
        .where((item) => item.key == file.key)
        .firstOrNull;
    if (existing != null) {
      final pending = _starting[existing.taskId]?.result;
      if (pending != null || existing.status != OfflineStatus.failed) {
        // Asking to keep what the server fetched makes it the viewer's to keep.
        if (origin == OfflineOrigin.manual &&
            existing.origin != OfflineOrigin.manual &&
            existing.serverId == file.work.server?.id) {
          _update(
            existing.taskId,
            (item) => item.copyWith(origin: origin, mediaId: mediaId),
          );
          await store.save();
        }
        final accepted = pending == null || await pending;
        if (!current()) throw const SessionExpired();
        return accepted;
      }
      // A plan may predate an explicit attempt for the same title.
      if (origin != OfflineOrigin.manual &&
          (existing.origin == OfflineOrigin.manual ||
              existing.serverId != null)) {
        return false;
      }
    }
    final item =
        existing != null &&
            existing.serverId == file.work.server?.id &&
            (origin != OfflineOrigin.manual ||
                (mediaId != null && existing.mediaId == mediaId))
        ? existing.copyWith(
            origin: origin,
            subscriptionSeriesId: subscriptionSeriesId,
            status: OfflineStatus.queued,
            sizeBytes: file.sizeBytes,
            progress: 0,
            optimized: file.optimized,
            clearError: true,
          )
        : itemFor(
            file,
            origin,
            accountId: account.userId,
            directory: chosenDirectory(targetDirectory.value, account),
            mediaId: mediaId,
            subscriptionSeriesId: subscriptionSeriesId,
          );
    final serverOrigin = file.work.server?.origin ?? profile.origin;
    String absolute(String url) =>
        url.startsWith('/') ? '$serverOrigin$url' : url;
    final start = Completer<bool>();
    _starting[item.taskId] = (accountId: account.userId, result: start.future);
    start.complete(
      _startPrimary(
        store,
        item,
        absolute(file.url),
        wifiOnly ?? _wifiOnly,
        onAccepted: submission == null
            ? null
            : () => submission.accepted.add(item),
      ),
    );
    final bool accepted;
    try {
      accepted = await start.future;
    } finally {
      _starting.remove(item.taskId);
    }
    if (!_ownsReports(store, profile)) throw const SessionExpired();
    if (accepted) {
      Future<void> extras() => enqueueExtras(
        item,
        file,
        absolute: absolute,
        enqueue: _enqueueTask,
        isCurrent: () =>
            _ownsReports(store, profile) &&
            !_isRetiring(store) &&
            _sourceCurrent(file.work.server) &&
            (origin == OfflineOrigin.manual || _foreground) &&
            !_removing.containsKey((store, item.taskId)) &&
            store.items.any((row) => row.taskId == item.taskId),
      );
      if (submission == null) {
        await extras();
      } else {
        submission.extras.add(extras);
      }
    }
    return accepted;
  }

  Future<bool> _startPrimary(
    OfflineStore store,
    OfflineItem item,
    String url,
    bool wifiOnly, {
    void Function()? onAccepted,
  }) async {
    // Native updates can arrive before enqueue returns, so expose the row to
    // the listener now but save the result before attempting any extras.
    _setItems([
      for (final other in store.items)
        if (other.key != item.key) other,
      item,
    ], saveLater: false);
    final accepted = await enqueueTransfer(
      item,
      url,
      wifiOnly: wifiOnly,
      enqueue: _enqueueTask,
    );
    if (accepted) {
      onAccepted?.call();
    } else {
      store.items = [
        for (final row in store.items)
          if (row.taskId == item.taskId)
            row.copyWith(
              status: OfflineStatus.failed,
              error: downloadStartError,
            )
          else
            row,
      ];
      if (identical(store, _store)) items.value = store.items;
    }
    await store.save();
    return accepted;
  }

  // Reopening a manifest must not race the submit still writing to it.
  Future<void> _finishStarting(String? accountId) => Future.wait([
    for (final start in _starting.values)
      if (start.accountId == accountId) _settle(start.result),
  ]);

  Future<void> _settle(Future<bool> start) async {
    try {
      await start;
    } on Exception {
      // The caller that started it handles the failure.
    }
  }

  bool _isRetiring(OfflineStore store) => identical(store, _retiring);

  /// Stop a transfer and delete what's on disk.
  Future<void> remove(OfflineItem item) async {
    final store = _store;
    if (!_ownsReports(store, _graphql.tokens.profile)) return;
    await _removeItem(store, item);
  }

  Future<void> _removeItem(OfflineStore store, OfflineItem item) async {
    if (item.accountId != store.accountId) return;
    _automaticIntent++;
    _reconcileAgain = false;
    final key = (store, item.taskId);
    final pending = _removing[key];
    if (pending != null) return pending;
    final row = store.items
        .where(
          (row) =>
              row.taskId == item.taskId &&
              row.addedAt == item.addedAt &&
              row.serverId == item.serverId,
        )
        .firstOrNull;
    if (row == null) return;
    final removing = _remove(store, row);
    _removing[key] = removing;
    try {
      await removing;
    } finally {
      _removing.remove(key);
    }
  }

  Future<void> _remove(OfflineStore store, OfflineItem item) async {
    final starting = _starting[item.taskId]?.result;
    if (starting != null) await _settle(starting);
    await FileDownloader().cancelTaskWithId(item.taskId);
    await deleteOfflineFiles(item);
    await FileDownloader().database.deleteRecordWithId(item.taskId);
    store.items = [
      for (final other in store.items)
        if (other.key != item.key) other,
    ];
    if (identical(store, _store)) items.value = store.items;
    await store.save();
  }

  /// Everything of the active account's, as they sign out.
  Future<void> removeAll() async {
    final store = _store;
    _retiring = store;
    _automaticIntent++;
    _clearSeriesSubscriptions();
    try {
      for (final item in [...store.items]) {
        await _removeItem(store, item);
      }
      await Future.wait([
        for (final entry in _removing.entries)
          if (identical(entry.key.$1, store)) entry.value,
      ]);
      if (identical(store, _store)) {
        _saveDebounce?.cancel();
        _store = OfflineStore(null);
        _storeOrigin = null;
        batch(() {
          items.value = const [];
          music.value = MusicManifest.empty;
        });
      }
      await store.delete();
    } finally {
      if (_isRetiring(store)) _retiring = null;
    }
  }

  /// Someone's who isn't necessarily active, as they're taken off the device.
  Future<void> removeAccount(String accountId) async {
    if (accountId == _store.accountId) return removeAll();
    await _capacityPending[accountId];
    await _finishStarting(accountId);
    final store = OfflineStore(accountId);
    await store.load();
    for (final item in store.items) {
      await FileDownloader().cancelTaskWithId(item.taskId);
      await deleteOfflineFiles(item);
      await FileDownloader().database.deleteRecordWithId(item.taskId);
    }
    await store.delete();
  }

  /// Everyone's who has a manifest here, as the device leaves the server.
  Future<void> removeEveryone() async {
    await removeAll();
    for (final accountId in await OfflineStore.accountIds()) {
      await removeAccount(accountId);
    }
  }

  Future<void> pause(OfflineItem item) async {
    final task = await FileDownloader().taskForId(item.taskId);
    if (task is DownloadTask) await FileDownloader().pause(task);
  }

  Future<void> resume(OfflineItem item) async {
    final record = await FileDownloader().database.recordForId(item.taskId);
    final task = record?.task;
    if (task is DownloadTask) await FileDownloader().resume(task);
  }

  /// Ask again for a failed title; the old URL may be what went wrong.
  Future<void> retry(OfflineItem item, MediaVersion? version) async {
    final store = _store;
    final profile = _graphql.tokens.profile;
    if (!_ownsReports(store, profile) || item.accountId != store.accountId) {
      return;
    }
    if (item.origin == OfflineOrigin.manual || version != null) {
      bool stillFailed() =>
          item.status == OfflineStatus.failed &&
          store.items.any((row) => identical(row, item)) &&
          !_removing.containsKey((store, item.taskId));
      if (!stillFailed()) return;
      final mediaId = version?.id ?? item.mediaId;
      if (mediaId == null) {
        throw ApiError(
          'Remove this failed download, then start it again from its original source.',
        );
      }
      final server = _linked(item.serverId);
      if (item.serverId != null && server == null) {
        throw const ServerUnreachable();
      }
      bool current() => _ownsReports(store, profile) && _sourceCurrent(server);
      final answer = await _deviceDownload(
        mediaId,
        profile,
        current,
        server: server,
      );
      if (!current()) throw const SessionExpired();
      if (!stillFailed()) return;
      if (answer == null ||
          answer.work.id != item.work.id ||
          answer.partIndex != item.partIndex) {
        throw ApiError('“${item.work.title}” can’t be downloaded yet.');
      }
      await _enqueueManual(
        wantedFromDownload(
          answer,
          server: server,
          extension: p.extension(item.fileName).replaceFirst('.', ''),
        ),
        mediaId,
      );
      return;
    }
    await reconcile();
  }

  _DeviceScope? _activeDevice() {
    final device = _session.device.peek();
    if (device == null) return null;
    final scope = (_store, _graphql.tokens.profile, device);
    return _ownsDevice(scope) ? scope : null;
  }

  bool _ownsDevice(_DeviceScope scope) {
    final (store, profile, device) = scope;
    return _foreground &&
        !_isRetiring(store) &&
        _locking != profile &&
        _session.phase.peek() == AppPhase.app &&
        _graphql.tokens.hasSession &&
        _ownsReports(store, profile) &&
        identical(_session.device.peek(), device) &&
        _session.identity.id == device.id;
  }

  _DeviceScope _requireDevice() =>
      _activeDevice() ??
      (throw ApiError('This device isn’t registered for downloads.'));

  void _clearSeriesSubscriptions() {
    _subscriptionsRead++;
    _subscriptionsOwner = null;
    seriesSubscriptions.value = const [];
  }

  void _setSeriesSubscriptions(
    _DeviceScope scope,
    List<DownloadSeriesSubscription> subscriptions,
  ) {
    _subscriptionsOwner = (scope.$2, scope.$3.id);
    seriesSubscriptions.value = List.unmodifiable(subscriptions);
  }

  Future<void> _refreshSeriesOnOpen() async {
    if (_activeDevice() == null || !getIt<NetworkService>().online.peek()) {
      return;
    }
    try {
      await refreshSeriesSubscriptions();
    } on Exception catch (error) {
      debugPrint('series downloads: $error');
    }
  }

  Future<void> refreshSeriesSubscriptions() async {
    final scope = _requireDevice();
    final read = ++_subscriptionsRead;
    bool current() => _ownsDevice(scope) && read == _subscriptionsRead;
    final data = await _graphql.run(
      GDeviceSeriesSubscriptionsReq(
        (b) => b
          ..context = profileRequest(scope.$2, isCurrent: current)
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.deviceId = scope.$3.id,
      ),
    );
    if (!current()) return;
    _setSeriesSubscriptions(scope, [
      for (final row in data.deviceSeriesSubscriptions)
        DownloadSeriesSubscription(
          seriesId: row.seriesId,
          title: row.series.title,
          episodeCount: row.episodeCount,
          paused: row.paused,
        ),
    ]);
  }

  Future<void> saveSeriesSubscription(
    String seriesId, {
    required int episodeCount,
    bool paused = false,
  }) => _editSeriesSubscriptions((scope, current) async {
    final data = await _graphql.run(
      GSetDeviceSeriesSubscriptionReq(
        (b) => b
          ..context = profileRequest(scope.$2, isCurrent: current)
          ..vars.deviceId = scope.$3.id
          ..vars.seriesId = seriesId
          ..vars.episodeCount = episodeCount
          ..vars.paused = paused,
      ),
    );
    if (!current()) throw const SessionExpired();
    if (!paused) unawaited(_ensurePermission());
    final row = data.setDeviceSeriesSubscription;
    final saved = DownloadSeriesSubscription(
      seriesId: row.seriesId,
      title: row.series.title,
      episodeCount: row.episodeCount,
      paused: row.paused,
    );
    _subscriptionsRead++;
    final existing = seriesSubscriptions.peek();
    _setSeriesSubscriptions(scope, [
      for (final sub in existing) sub.seriesId == row.seriesId ? saved : sub,
      if (!existing.any((sub) => sub.seriesId == row.seriesId)) saved,
    ]);
  });

  Future<void> removeSeriesSubscription(String seriesId) =>
      _editSeriesSubscriptions((scope, current) async {
        final data = await _graphql.run(
          GRemoveDeviceSeriesSubscriptionReq(
            (b) => b
              ..context = profileRequest(scope.$2, isCurrent: current)
              ..vars.deviceId = scope.$3.id
              ..vars.seriesId = seriesId,
          ),
        );
        if (!current()) throw const SessionExpired();
        if (!data.removeDeviceSeriesSubscription) {
          throw ApiError('This series subscription is no longer available.');
        }
        _subscriptionsRead++;
        _setSeriesSubscriptions(scope, [
          for (final sub in seriesSubscriptions.peek())
            if (sub.seriesId != seriesId) sub,
        ]);
      });

  Future<void> _editSeriesSubscriptions(
    Future<void> Function(_DeviceScope, bool Function()) edit,
  ) async {
    final scope = _requireDevice();
    bool current() => _ownsDevice(scope);
    // Invalidate before sending: an earlier reply may arrive while this waits.
    _automaticIntent++;
    _automaticEdits++;
    final pending = _subscriptionsWrite.then((_) async {
      if (!current()) throw const SessionExpired();
      await edit(scope, current);
    });
    _subscriptionsWrite = pending.catchError((Object _) {});
    try {
      await pending;
    } finally {
      _automaticEdits--;
      unawaited(reconcile());
    }
  }

  /// Make all existing parts of this copy manual without touching its files.
  Future<void> keepDownload(OfflineItem item) async {
    final store = _store;
    final profile = _graphql.tokens.profile;
    final phase = _session.phase.peek();
    if (!_foreground ||
        _isRetiring(store) ||
        _locking == profile ||
        (phase != AppPhase.app && phase != AppPhase.offline) ||
        !_ownsReports(store, profile) ||
        item.accountId != store.accountId) {
      throw const SessionExpired();
    }
    bool sameCopy(OfflineItem row) =>
        row.work.id == item.work.id && row.serverId == item.serverId;
    if (!store.items.any(
          (row) =>
              sameCopy(row) &&
              row.taskId == item.taskId &&
              row.addedAt == item.addedAt,
        ) ||
        store.items.any(
          (row) => sameCopy(row) && _removing.containsKey((store, row.taskId)),
        )) {
      throw ApiError('This download is no longer available to keep.');
    }
    _automaticIntent++;
    _setItems([
      for (final row in store.items)
        if (sameCopy(row) && row.origin != OfflineOrigin.manual)
          row.copyWith(origin: OfflineOrigin.manual)
        else
          row,
    ], saveLater: false);
    await store.save();
  }

  /// Compare with what the server wants here, then fetch and evict.
  Future<void> reconcile() async {
    final scope = _activeDevice();
    if (scope == null || _automaticEdits != 0) return;
    final network = getIt<NetworkService>();
    if (!network.online.peek()) return;
    if (_reconciling) {
      _reconcileAgain = true;
      return;
    }
    final (store, profile, device) = scope;
    final intent = _automaticIntent;
    final connection = network.changes.peek();
    bool current() =>
        _ownsDevice(scope) &&
        _automaticIntent == intent &&
        network.online.peek() &&
        network.changes.peek() == connection;
    _reconciling = true;
    _progressDuringPlan
      ..clear()
      ..addAll(_playingWorkIds())
      ..addAll(
        store.reports.where((r) => r.serverId == null).map((r) => r.workId),
      );
    try {
      await flushReports();
      if (!current()) return;
      final held = _heldForPlan(store);
      final data = await _graphql.run(
        GAutomaticDownloadPlanReq(
          (b) => b
            ..context = profileRequest(profile, isCurrent: current)
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.deviceId = device.id
            ..vars.held.addAll([
              for (final MapEntry(key: workId, value: seriesId) in held.entries)
                GHeldDownloadInput(
                  (b) => b
                    ..workId = workId
                    ..subscriptionSeriesId = seriesId,
                ),
            ]),
        ),
      );
      if (!current()) return;
      final remote = data.automaticDownloadPlan;
      if (!remote.downloadsAllowed) return;
      final snapshot = AutomaticSnapshot(
        downloadsAllowed: remote.downloadsAllowed,
        predictiveEnabled: remote.predictiveEnabled,
        wifiOnly: remote.wifiOnly,
        budgetBytes: remote.budgetBytes,
        candidates: [
          for (final candidate in remote.candidates)
            AutomaticCandidate(
              workId: candidate.workId,
              subscriptionSeriesId: candidate.subscriptionSeriesId,
              files: [
                for (final file in candidate.files) wantedFromDownload(file),
              ],
            ),
        ],
        held: [
          for (final state in remote.held)
            if (held.containsKey(state.workId))
              AutomaticHeldState(
                workId: state.workId,
                playedAt: state.playedAt,
                unsubscribed: state.unsubscribed,
              ),
        ],
      );
      await _applyAutomatic(store, snapshot, remote.asOf, current);
    } on Exception catch (error) {
      // A refused or unsupported plan is not evidence for removing anything.
      debugPrint('automatic downloads: $error');
    } finally {
      _progressDuringPlan.clear();
      _reconciling = false;
      if (_reconcileAgain) {
        _reconcileAgain = false;
        unawaited(reconcile());
      }
    }
  }

  Map<String, String?> _heldForPlan(OfflineStore store) {
    final held = <String, String?>{};
    for (final item in store.items) {
      if (item.serverId != null) continue;
      held.putIfAbsent(item.work.id, () => null);
      if (item.origin == OfflineOrigin.subscription) {
        held[item.work.id] ??= item.subscriptionSeriesId;
      }
    }
    // Ask for one bounded batch per poll. Unreported IDs have no cleanup signal.
    const limit = 512;
    if (held.length <= limit) return held;
    final entries = held.entries.toList();
    final offset = _heldOffset % entries.length;
    _heldOffset = (offset + limit) % entries.length;
    return Map.fromEntries([
      for (var i = 0; i < limit; i++) entries[(offset + i) % entries.length],
    ]);
  }

  Set<String> _playingWorkIds() {
    final video = getIt.isRegistered<PlaybackService>()
        ? getIt<PlaybackService>()
        : null;
    final audio =
        getIt.isRegistered<AudiobookService>() &&
            getIt.checkLazySingletonInstanceExists<AudiobookService>()
        ? getIt<AudiobookService>()
        : null;
    return {
      ?video?.current.peek()?.work?.id,
      ?video?.preparing.peek(),
      ?audio?.book.peek()?.work.id,
      ?audio?.preparing.peek(),
    };
  }

  Set<String> _protectedWorks(OfflineStore store) => {
    ..._progressDuringPlan,
    ..._playingWorkIds(),
    for (final report in store.reports)
      if (report.serverId == null) report.workId,
    for (final item in store.items)
      if (_removing.containsKey((store, item.taskId))) item.work.id,
  };

  Future<void> _applyAutomatic(
    OfflineStore store,
    AutomaticSnapshot snapshot,
    DateTime asOf,
    bool Function() current,
  ) async {
    final support = _supportPath.isNotEmpty
        ? _supportPath
        : (await getApplicationSupportDirectory()).path;
    if (!current()) return;
    final attempted = <String>{};
    AutomaticPlan plan() => planAutomaticDownloads(
      snapshot: snapshot,
      items: store.items,
      now: asOf,
      protectedWorkIds: {...attempted, ..._protectedWorks(store)},
    );
    final evidence = {for (final state in snapshot.held) state.workId: state};
    bool cleanup(String workId) {
      final state = evidence[workId];
      final playedAt = state?.playedAt;
      return state?.unsubscribed == true ||
          (playedAt != null &&
              asOf.difference(playedAt) >= const Duration(hours: 24));
    }

    List<OfflineItem> settledParts(String workId) {
      if (_protectedWorks(store).contains(workId)) return const [];
      final parts = store.items
          .where((row) => row.serverId == null && row.work.id == workId)
          .toList();
      // Let native transfers settle rather than cancelling something the viewer
      // might pin or open while cancellation is in flight.
      return parts.any(
            (row) =>
                row.origin == OfflineOrigin.manual ||
                _starting.containsKey(row.taskId) ||
                (!row.isFinished && row.status != OfflineStatus.failed),
          )
          ? const []
          : parts;
    }

    final cleanupIds = {
      for (final row in plan().evictions)
        if (cleanup(row.work.id)) row.work.id,
    };
    for (final workId in cleanupIds) {
      if (!current()) return;
      attempted.add(workId);
      final parts = settledParts(workId);
      if (parts.isNotEmpty) {
        await _evictSettled(
          store,
          parts,
          support,
          () => current() && !_protectedWorks(store).contains(workId),
        );
      }
    }
    if (!current()) return;
    final promotions = {for (final row in plan().promotions) row.taskId: row};
    if (promotions.isNotEmpty) {
      _setItems([
        for (final row in store.items)
          if (promotions[row.taskId] case final promoted?)
            row.copyWith(
              origin: promoted.origin,
              subscriptionSeriesId: promoted.subscriptionSeriesId,
            )
          else
            row,
      ]);
    }
    final network = getIt<NetworkService>();
    bool mayStart() =>
        current() && (!snapshot.wifiOnly || network.unmetered.peek());
    final budget = snapshot.budgetBytes;
    final proposed = {
      for (final candidate in snapshot.candidates) candidate.workId: candidate,
    };
    int reserved() => store.items
        .where(
          (row) =>
              row.serverId == null &&
              row.origin != OfflineOrigin.manual &&
              row.status != OfflineStatus.failed,
        )
        .fold(0, (bytes, row) => bytes + row.sizeBytes);
    for (final offer in plan().additions) {
      if (!mayStart()) return;
      final next = plan();
      final group = next.additions
          .where((group) => group.workId == offer.workId)
          .firstOrNull;
      attempted.add(offer.workId);
      if (group == null) continue;
      final victims = <OfflineItem>[];
      final needed = group.files.fold(
        0,
        (bytes, file) => bytes + file.sizeBytes,
      );
      if (budget != null && reserved() + needed > budget) {
        var shortfall = reserved() + needed - budget;
        for (final workId in next.evictions.map((row) => row.work.id).toSet()) {
          final state = evidence[workId];
          if (workId == group.workId ||
              state == null ||
              state.playedAt != null ||
              state.unsubscribed ||
              proposed[workId]?.subscriptionSeriesId != null ||
              (proposed[group.workId]?.subscriptionSeriesId == null &&
                  proposed.containsKey(workId))) {
            continue;
          }
          final parts = settledParts(workId);
          if (parts.isEmpty ||
              !parts.every(
                (row) =>
                    row.origin == OfflineOrigin.smart &&
                    row.isFinished &&
                    !row.played &&
                    row.positionMs == 0,
              )) {
            continue;
          }
          victims.addAll(parts);
          shortfall -= parts.fold(0, (bytes, row) => bytes + row.sizeBytes);
          if (shortfall <= 0) break;
        }
        if (shortfall > 0) continue;
      }
      if (!mayStart()) return;
      final seriesId = group.subscriptionSeriesId;
      final submission = victims.isEmpty ? null : _CapacitySubmission();
      final done = submission == null ? null : Completer<void>();
      if (done != null) _capacityPending[store.accountId!] = done.future;
      var committed = false;
      try {
        final accepted = await Future.wait([
          for (final file in group.files)
            _enqueue(
              file,
              seriesId == null
                  ? OfflineOrigin.smart
                  : OfflineOrigin.subscription,
              subscriptionSeriesId: seriesId,
              wifiOnly: snapshot.wifiOnly,
              isCurrent: mayStart,
              submission: submission,
            ),
        ]);
        if (submission == null) continue;
        if (!accepted.every((result) => result) || !mayStart()) continue;
        if (reserved() > budget!) {
          final workIds = victims.map((row) => row.work.id).toSet();
          final bytes = victims.fold(0, (sum, row) => sum + row.sizeBytes);
          final removed = await _evictSettled(
            store,
            victims,
            support,
            () =>
                mayStart() &&
                reserved() > budget &&
                reserved() - bytes <= budget &&
                !workIds.any(_protectedWorks(store).contains),
          );
          if (!removed && (!mayStart() || reserved() > budget)) continue;
          if (removed) attempted.addAll(workIds);
        }
        committed = true;
        await Future.wait(submission.extras.map((start) => start()));
      } finally {
        try {
          if (!committed && submission != null) {
            await _rollbackCapacity(store, submission.accepted);
          }
        } finally {
          if (done != null) {
            _capacityPending.remove(store.accountId);
            done.complete();
          }
        }
      }
    }
  }

  Future<bool> _evictSettled(
    OfflineStore store,
    List<OfflineItem> parts,
    String support,
    bool Function() isCurrent,
  ) async {
    final done = Completer<void>();
    final removed = await store._commitEviction(support, parts, isCurrent, () {
      for (final row in parts) {
        _removing[(store, row.taskId)] = done.future;
      }
      items.value = store.items;
    });
    if (!removed) return false;
    try {
      for (final row in parts) {
        try {
          await FileDownloader().database.deleteRecordWithId(row.taskId);
        } on Exception catch (error) {
          debugPrint('offline transfer record: $error');
        }
      }
    } finally {
      for (final row in parts) {
        _removing.remove((store, row.taskId));
      }
      done.complete();
    }
    return true;
  }

  Future<void> _rollbackCapacity(
    OfflineStore store,
    List<OfflineItem> accepted,
  ) async {
    final done = Completer<void>();
    final owned = <String>{};
    for (final item in accepted) {
      final key = (store, item.taskId);
      if (_removing.containsKey(key) ||
          !store.items.any(
            (row) =>
                row.taskId == item.taskId &&
                row.addedAt == item.addedAt &&
                row.origin == item.origin &&
                row.serverId == item.serverId,
          )) {
        continue;
      }
      owned.add(item.taskId);
      _removing[key] = done.future;
    }
    if (owned.isEmpty) return;
    try {
      final retired = <String>{};
      for (final id in owned) {
        try {
          final downloader = FileDownloader();
          if (!await downloader.cancelTaskWithId(id) &&
              await downloader.taskForId(id) != null) {
            continue;
          }
          retired.add(id);
          await downloader.database.deleteRecordWithId(id);
        } on Exception catch (error) {
          debugPrint('cancel replacement download: $error');
        }
      }
      store.items = [
        for (final row in store.items)
          if (retired.contains(row.taskId))
            row.copyWith(
              status: OfflineStatus.failed,
              progress: 0,
              error: downloadStartError,
            )
          else
            row,
      ];
      if (identical(store, _store)) items.value = store.items;
      await store.save();
    } finally {
      for (final id in owned) {
        _removing.remove((store, id));
      }
      done.complete();
    }
  }

  // ---- offline progress -------------------------------------------------

  void recordProgress(
    String workId, {
    required int positionMs,
    required ActiveProfile profile,
    bool played = false,
    String? serverId,
  }) {
    if (!_ownsReports(_store, profile)) return;
    bool matches(OfflineItem item) =>
        item.work.id == workId && item.serverId == serverId;
    if (!_store.items.any(matches)) return;
    if (_reconciling && serverId == null) _progressDuringPlan.add(workId);
    _setItems([
      for (final item in _store.items)
        matches(item)
            ? item.copyWith(
                positionMs: positionMs,
                played: played || item.played,
              )
            : item,
    ]);
  }

  bool _ownsReports(OfflineStore store, ActiveProfile profile) =>
      identical(store, _store) &&
      profile.userId != null &&
      profile.userId == store.accountId &&
      profile.origin == _storeOrigin &&
      _graphql.tokens.profile == profile;

  /// The server was away; tell it later. Only the latest position matters.
  void queueProgress(
    String workId, {
    required int positionMs,
    required ActiveProfile profile,
    bool played = false,
    String? serverId,
  }) {
    if (!_ownsReports(_store, profile)) return;
    if (_reconciling && serverId == null) _progressDuringPlan.add(workId);
    final next = PendingReport(
      workId: workId,
      positionMs: positionMs,
      played: played,
      serverId: serverId,
    );
    _store.reports = [
      for (final report in _store.reports)
        if (report.target != next.target) report,
      next,
    ];
    _saveDebounce?.cancel();
    _saveDebounce = Timer(const Duration(seconds: 2), _saveNow);
  }

  /// The viewer shifted subtitle [index] of [item] while playing it: the
  /// download plays it so from now on, and the server hears once it's back
  /// unless it already has ([saved]).
  void recordSubtitleShift(
    OfflineItem item,
    int index,
    int offsetMs, {
    required ActiveProfile profile,
    required bool saved,
  }) {
    if (!_ownsReports(_store, profile)) return;
    _update(
      item.taskId,
      (row) => row.copyWith(
        subtitles: [
          for (final subtitle in row.subtitles)
            subtitle.index == index
                ? subtitle.withShift(offsetMs, unsaved: !saved)
                : subtitle,
        ],
      ),
    );
  }

  static const _lostShiftTargets = {
    'media file not found',
    'subtitle track not found',
  };

  Future<void> flushReports() async {
    final store = _store;
    final pending = store.reports;
    // Only a download that knows its file can say which file was shifted.
    final shifted = [
      for (final item in store.items)
        if (item.mediaId != null && item.subtitles.any((s) => s.shiftUnsaved))
          item,
    ];
    if (pending.isEmpty && shifted.isEmpty) return;
    final profile = _graphql.tokens.profile;
    final origin = profile.origin;
    final userId = profile.userId;
    if (origin == null || userId == null) return;
    final owner = (origin, userId);
    bool current() => _ownsReports(store, profile);
    if (!current() || !_flushing.add(owner)) return;
    try {
      for (final report in pending) {
        if (!current()) return;
        bool queued() => store.reports.any((entry) => identical(entry, report));
        if (!queued()) continue;
        final server = _linked(report.serverId);
        // Its server isn't back yet, as far as this profile knows.
        if (report.serverId != null && server == null) continue;
        bool stillLinked() => identical(server, _linked(report.serverId));
        final context = profileRequest(
          profile,
          isCurrent: () => current() && stillLinked() && queued(),
        );
        try {
          if (report.played) {
            await _graphql.run(
              GMarkPlayedReq(
                (b) => b
                  ..context = context
                  ..vars.id = report.workId,
              ),
              server: server,
            );
          } else {
            await _graphql.run(
              GReportProgressReq(
                (b) => b
                  ..context = context
                  ..vars.id = report.workId
                  ..vars.position = report.positionMs
                  ..vars.state = GPlaybackState.STOPPED,
              ),
              server: server,
            );
          }
        } on ApiError catch (error) {
          // authorize_target uses this exact refusal for missing/invisible works.
          if (error.codes.isNotEmpty || error.message != 'target not found') {
            continue;
          }
        } on Exception {
          continue;
        }
        if (!current()) return;
        if (!stillLinked() || !queued()) continue;
        store.reports = [
          for (final entry in store.reports)
            if (!identical(entry, report)) entry,
        ];
        _saveNow();
      }
      for (final item in shifted) {
        if (!current()) return;
        final server = _linked(item.serverId);
        if (item.serverId != null && server == null) continue;
        final context = profileRequest(profile, isCurrent: current);
        for (final subtitle in item.subtitles) {
          if (!subtitle.shiftUnsaved) continue;
          try {
            await _graphql.run(
              GSetSubtitleOffsetReq(
                (b) => b
                  ..context = context
                  ..vars.media = item.mediaId
                  ..vars.index = subtitle.index
                  ..vars.offsetMs = subtitle.offsetMs,
              ),
              server: server,
            );
          } on ApiError catch (error) {
            // setSubtitleOffset's refusals for a file or track this download
            // still has but the server no longer does: asking again won't help.
            if (error.codes.isNotEmpty ||
                !_lostShiftTargets.contains(error.message)) {
              continue;
            }
          } on Exception {
            continue;
          }
          if (!current()) return;
          // Moved again meanwhile: that shift is still to be told.
          final now = store.items
              .where((row) => row.taskId == item.taskId)
              .firstOrNull
              ?.subtitles
              .where((s) => s.index == subtitle.index)
              .firstOrNull;
          if (now?.offsetMs != subtitle.offsetMs) continue;
          _update(
            item.taskId,
            (row) => row.copyWith(
              subtitles: [
                for (final s in row.subtitles)
                  s.index == subtitle.index
                      ? s.withShift(s.offsetMs, unsaved: false)
                      : s,
              ],
            ),
          );
        }
      }
    } finally {
      _flushing.remove(owner);
    }
  }

  // ---- settings ---------------------------------------------------------

  Future<void> setTargetDirectory(String? path) async {
    targetDirectory.value = path;
    final prefs = await SharedPreferences.getInstance();
    if (path == null) {
      await prefs.remove(_targetKey);
    } else {
      await prefs.setString(_targetKey, path);
    }
  }

  /// Change a server-held setting of this device.
  Future<void> updateDevice({
    bool? smartDownloads,
    bool? wifiOnly,
    int? budgetBytes,
    bool clearBudget = false,
    bool? smartTranscode,
    int? maxBitrateBps,
    bool clearBitrate = false,
  }) async {
    final scope = _activeDevice();
    if (scope == null) return;
    bool current() => _ownsDevice(scope);
    _automaticIntent++;
    _automaticEdits++;
    try {
      // Asked now, rather than from an unattended reconcile.
      if (smartDownloads == true) unawaited(_ensurePermission());
      final result = await getIt<ToastService>().attempt(
        () => _graphql.run(
          GUpdateDeviceReq((b) {
            b.context = profileRequest(scope.$2, isCurrent: current);
            b.vars
              ..id = scope.$3.id
              ..smartDownloads = smartDownloads
              ..downloadsWifiOnly = wifiOnly
              ..downloadBudgetBytes = budgetBytes
              ..clearDownloadBudget = clearBudget ? true : null
              ..smartTranscode = smartTranscode
              ..maxBitrateBps = maxBitrateBps
              ..clearMaxBitrate = clearBitrate ? true : null;
          }),
        ),
      );
      if (result == null || !current()) return;
      _session.device.value = result.updateDevice;
      if (wifiOnly != null) {
        await FileDownloader().requireWiFi(
          wifiOnly ? RequireWiFi.forAllTasks : RequireWiFi.forNoTasks,
          rescheduleRunningTasks: true,
        );
      }
    } finally {
      _automaticEdits--;
      unawaited(reconcile());
    }
  }

  /// A copy packaged on the server, for a title with nothing ready for this
  /// device. It's a stream copy, so it changes the container and not the codecs.
  Future<void> createExport(
    String editionId, {
    ServerRef? server,
    GExportFormat? format,
  }) async {
    await getIt<ToastService>().attempt(
      () => _graphql.run(
        GCreateExportJobReq(
          (b) => b.vars
            ..edition = editionId
            ..format = format ?? GExportFormat.MP4,
        ),
        server: server,
      ),
      success: 'Making an offline copy. It’ll be under You → Offline copies when ready.',
    );
  }

  /// Bring a finished export onto this device. Unlike the token-bearing routes
  /// this one wants a header, so on the home server the access token has to be
  /// fresh now. A linked server's key doesn't expire.
  Future<void> fetchExport({
    required String jobId,
    required WorkSummary work,
  }) async {
    final tokens = _graphql.tokens;
    final store = _store;
    final profile = tokens.profile;
    final account = tokens.account(store.accountId);
    final server = work.server;
    bool current() =>
        _ownsReports(store, profile) &&
        !_isRetiring(store) &&
        _sourceCurrent(server);
    if (account == null || !current()) return;
    if (server == null) await tokens.refresh();
    if (!current()) throw const SessionExpired();
    unawaited(_ensurePermission());
    final item = itemFor(
      WantedFile(work: work, partIndex: 0, url: '', sizeBytes: 0),
      OfflineOrigin.manual,
      accountId: account.userId,
      directory: chosenDirectory(targetDirectory.value, account),
    );
    if (_removing.containsKey((store, item.taskId))) return;
    _setItems([
      for (final other in store.items)
        if (other.key != item.key) other,
      item,
    ]);
    await FileDownloader().enqueue(
      DownloadTask(
        taskId: item.taskId,
        group: _mediaGroup,
        url: server != null
            ? '${server.origin}/download/$jobId/file'
            : tokens.absolute('/download/$jobId/file'),
        headers: server != null
            ? {'Authorization': 'Bearer ${server.apiKey}'}
            : tokens.authHeaders,
        filename: item.fileName,
        directory: item.directory ?? offlineDirectory(item.accountId),
        baseDirectory: item.directory != null
            ? BaseDirectory.root
            : BaseDirectory.applicationSupport,
        updates: Updates.statusAndProgress,
        requiresWiFi: _wifiOnly,
        allowPause: true,
        retries: 5,
        displayName: work.heading,
      ),
    );
  }

  void dispose() {
    unawaited(_updates?.cancel());
    _periodic?.cancel();
    _stamp?.cancel();
    _saveDebounce?.cancel();
    _stopWatching?.call();
    _lifecycle?.dispose();
  }
}
