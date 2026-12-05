// SPDX-License-Identifier: AGPL-3.0-only
//
// The viewer's own Photos library: its settings, and its timeline with every
// month's count up front and each month's photos read as it nears the screen.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/create_photo_library.req.gql.dart';
import '../../graphql/queries/__generated__/photo_home.data.gql.dart';
import '../../graphql/queries/__generated__/photo_home.req.gql.dart';
import '../../graphql/queries/__generated__/photo_month.req.gql.dart';
import '../../graphql/queries/__generated__/save_photo_library.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_library_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/tokens.dart';
import 'backup/backup_service.dart';
import 'backup/hashing.dart';
import 'backup/photo_api.dart';
import 'backup/transports.dart';
import 'backup/upload_queue.dart';
import 'photo_models.dart';

typedef PhotoPolicy = GPhotoHomeData_photoPolicy;

/// How long until pictures still being made are asked after again.
const _pendingRetry = Duration(milliseconds: 2500);
const _pendingRetries = 12;

class PhotosService {
  PhotosService({GraphqlService? graphql})
    : _graphql = graphql ?? getIt<GraphqlService>();

  final GraphqlService _graphql;

  final library = signal<GPhotoLibraryFields?>(null);
  final policy = signal<PhotoPolicy?>(null);
  final months = signal<List<RemoteMonth>>(const []);

  /// Whether the first answer is in; [error] says why not, when it isn't.
  final loaded = signal(false);
  final error = signal<String?>(null);

  /// What's only on this device, merged into the timeline on a phone.
  late final local = computed(
    () => getIt.isRegistered<PhotoBackupService>()
        ? getIt<PhotoBackupService>().local.value
        : const <LocalPhoto>[],
  );

  late final timeline = computed(
    () => mergeTimeline(months.value, local.value),
  );

  /// Every photo read so far, newest first, for stepping through.
  late final items = computed(
    () => [for (final month in timeline.value) ...?month.items],
  );

  late final total = computed(
    () => months.value.fold<int>(0, (sum, month) => sum + month.count),
  );

  UploadQueue? _uploads;

  /// Files picked on this device or shared to the app from another, sent
  /// from the app itself.
  UploadQueue get uploads => _uploads ??= UploadQueue(
    api: GraphqlPhotoUploadApi(_graphql, getIt<TokenStore>()),
    transport: HttpTransport(),
    hasher: sha256OfFile,
    onFinished: (_, status) {
      if (status == UploadStatus.done) landed();
    },
  );

  /// Queue files at [paths], returning how many aren't photos or videos and
  /// were left out.
  int uploadFiles(List<String> paths) {
    final readable = [
      for (final path in paths)
        if (readablePhotoName(path)) path,
    ];
    uploads.add([
      for (final path in readable)
        UploadSource(
          key: path,
          fileName: '',
          size: 0,
          resolve: () async => path,
        ),
    ]);
    return paths.length - readable.length;
  }

  final _retries = <String, int>{};
  final _timers = <Timer>{};
  Timer? _landed;
  Future<void>? _loading;

  Future<void> load() =>
      _loading ??= _load().whenComplete(() => _loading = null);

  Future<void> _load() async {
    try {
      final data = await _graphql.run(
        GPhotoHomeReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      batch(() {
        library.value = data.photoLibrary;
        policy.value = data.photoPolicy;
        _setMonths([
          for (final row in data.photoTimeline) (row.month, row.count),
        ]);
        error.value = null;
        loaded.value = true;
      });
      getIt<SessionService>().photoLibraryId.value =
          data.photoLibrary?.libraryId;
    } on Exception catch (cause) {
      error.value = cause.toString();
    }
  }

  /// Lay the months out; ones already read keep their photos unless their
  /// count moved, in which case they're read again.
  void _setMonths(List<(String, int)> rows) {
    final known = {for (final month in months.value) month.month: month};
    final stale = <String>[];
    months.value = [
      for (final (key, count) in rows)
        () {
          final before = known[key];
          if (before != null && before.count == count) return before;
          if (before?.assets != null) stale.add(key);
          return RemoteMonth(month: key, count: count, assets: before?.assets);
        }(),
    ];
    for (final key in stale) {
      unawaited(loadMonth(key, again: true));
    }
  }

  RemoteMonth? _find(String key) {
    for (final month in months.value) {
      if (month.month == key) return month;
    }
    return null;
  }

  void _put(String key, RemoteMonth Function(RemoteMonth month) change) {
    months.value = [
      for (final month in months.value)
        month.month == key ? change(month) : month,
    ];
  }

  /// Read a month's photos, once unless [again].
  Future<void> loadMonth(String key, {bool again = false}) async {
    final month = _find(key);
    if (month == null || month.loading || (month.assets != null && !again)) {
      return;
    }
    _put(key, (month) => month.copyWith(loading: true));
    try {
      final data = await _graphql.run(
        GPhotoMonthReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.month = key,
        ),
      );
      final assets = [
        for (final tile in data.photoMonth) RemotePhoto.fromTile(tile),
      ];
      _put(
        key,
        (month) =>
            month.copyWith(assets: assets, loading: false, clearError: true),
      );
      _followPending(key, assets);
    } on Exception catch (cause) {
      _put(
        key,
        (month) => month.copyWith(loading: false, error: cause.toString()),
      );
    }
  }

  /// Pictures are made just after an upload lands and nothing announces them
  /// yet, so a month showing photos without them asks again shortly.
  void _followPending(String key, List<RemotePhoto> assets) {
    final pending = assets.any(
      (asset) => !asset.isVideo && asset.thumbUrl == null,
    );
    if (!pending) {
      _retries.remove(key);
      return;
    }
    final tries = _retries[key] ?? 0;
    if (tries >= _pendingRetries) return;
    _retries[key] = tries + 1;
    late final Timer timer;
    timer = Timer(_pendingRetry, () {
      _timers.remove(timer);
      unawaited(loadMonth(key, again: true));
    });
    _timers.add(timer);
  }

  /// Uploads that land redraw the timeline and the usage, a moment after the
  /// last of a burst.
  void landed() {
    _landed?.cancel();
    _landed = Timer(const Duration(milliseconds: 700), () => unawaited(load()));
  }

  Future<bool> create(String name) async {
    final data = await _graphql.run(
      GCreatePhotoLibraryReq((b) => b.vars.name = name),
    );
    getIt<SessionService>().photoLibraryId.value =
        data.createPhotoLibrary.libraryId;
    await load();
    return true;
  }

  Future<bool> save({
    required String name,
    required GPhotoFidelity fidelity,
    required int? graceDays,
    required bool pregenerate,
  }) async {
    final data = await _graphql.run(
      GSavePhotoLibraryReq(
        (b) => b.vars
          ..name = name
          ..input.defaultFidelity = fidelity
          ..input.originalGraceDays = graceDays
          ..input.pregeneratePreviews = pregenerate,
      ),
    );
    library.value = data.updatePhotoLibrary;
    return true;
  }

  void dispose() {
    _uploads?.cancel();
    _uploads?.dispose();
    _landed?.cancel();
    for (final timer in _timers) {
      timer.cancel();
    }
    _timers.clear();
  }
}
