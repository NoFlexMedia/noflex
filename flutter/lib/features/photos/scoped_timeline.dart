// SPDX-License-Identifier: AGPL-3.0-only
//
// A timeline of one scope (the viewer's own, a part of their library, an
// album, a partner's), as the web's `lib/photos/timeline.svelte.ts`: every
// month's count up front, each month's photos read as it nears the screen.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/photo_library_events.data.gql.dart';
import '../../graphql/queries/__generated__/photo_library_events.req.gql.dart';
import '../../graphql/queries/__generated__/photo_month.req.gql.dart';
import '../../graphql/queries/__generated__/photo_timeline.req.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import 'photo_models.dart';

/// Which photos a timeline shows, as `photoTimeline` takes it.
@immutable
class PhotoScope {
  const PhotoScope._({this.view, this.album, this.partner});

  /// The viewer's own timeline, with what partners merge into it.
  static const timeline = PhotoScope._();
  static const favorites = PhotoScope._(view: GPhotoView.FAVORITES);
  static const archive = PhotoScope._(view: GPhotoView.ARCHIVE);
  static const trash = PhotoScope._(view: GPhotoView.TRASH);

  const PhotoScope.album(String id) : this._(album: id);
  const PhotoScope.partner(String ownerId) : this._(partner: ownerId);

  final GPhotoView? view;
  final String? album;
  final String? partner;

  /// Null for the timeline, which the server takes as no scope at all.
  GPhotoScopeInput? get input =>
      view == null && album == null && partner == null
      ? null
      : GPhotoScopeInput(
          (b) => b
            ..view = view
            ..album = album
            ..partner = partner,
        );

  @override
  bool operator ==(Object other) =>
      other is PhotoScope &&
      other.view == view &&
      other.album == album &&
      other.partner == partner;

  @override
  int get hashCode => Object.hash(view, album, partner);
}

/// The server, as a timeline reads it; tests stand in for it.
abstract interface class TimelineApi {
  Future<List<(String, int)>> months(PhotoScope scope);
  Future<List<RemotePhoto>> month(PhotoScope scope, String month);
}

class GraphqlTimelineApi implements TimelineApi {
  GraphqlTimelineApi([GraphqlService? graphql])
    : _graphql = graphql ?? getIt<GraphqlService>();

  final GraphqlService _graphql;

  @override
  Future<List<(String, int)>> months(PhotoScope scope) async {
    final data = await _graphql.run(
      GPhotoTimelineReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NoCache
          ..vars.scope = scope.input?.toBuilder(),
      ),
    );
    return [for (final row in data.photoTimeline) (row.month, row.count)];
  }

  @override
  Future<List<RemotePhoto>> month(PhotoScope scope, String month) async {
    final data = await _graphql.run(
      GPhotoMonthReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NoCache
          ..vars.month = month
          ..vars.scope = scope.input?.toBuilder(),
      ),
    );
    return [for (final tile in data.photoMonth) RemotePhoto.fromTile(tile)];
  }
}

/// How long until pictures still being made are asked after again.
const _pendingRetry = Duration(milliseconds: 2500);
const _pendingRetries = 12;

class ScopedTimeline {
  ScopedTimeline(
    this.scope, {
    TimelineApi? api,
    GraphqlService? graphql,
    this._local,
  }) : _api = api ?? getIt<TimelineApi>(),
       _graphql =
           graphql ??
           (api == null && getIt.isRegistered<GraphqlService>()
               ? getIt<GraphqlService>()
               : null) {
    if (_graphql case final client?) {
      _stopLive = followSubscription(
        client,
        GPhotoLibraryEventsReq(),
        onData: _onLibraryEvent,
        fallBack: _pollPendingMonths,
        every: _pendingRetry,
      );
    }
  }

  final PhotoScope scope;
  final TimelineApi _api;
  final GraphqlService? _graphql;
  final ReadonlySignal<List<LocalPhoto>>? _local;
  void Function()? _stopLive;

  final months = signal<List<RemoteMonth>>(const []);

  /// Whether the months are in; [error] says why not, when they aren't.
  final loaded = signal(false);
  final error = signal<String?>(null);

  late final timeline = computed(
    () => mergeTimeline(months.value, _local?.value ?? const []),
  );

  /// Every photo read so far, newest first, for stepping through.
  late final items = computed(
    () => [for (final month in timeline.value) ...?month.items],
  );

  /// The library's photos read so far, in order, for ranges.
  late final order = computed(
    () => [
      for (final item in items.value)
        if (item is RemotePhoto) item.workId,
    ],
  );

  late final total = computed(
    () => months.value.fold<int>(0, (sum, month) => sum + month.count),
  );

  final _retries = <String, int>{};
  final _timers = <Timer>{};
  Future<void>? _refreshing;
  var _disposed = false;

  /// Read the months again; ones already read keep their photos unless
  /// their count moved.
  Future<void> refresh() =>
      _refreshing ??= _refresh().whenComplete(() => _refreshing = null);

  Future<void> _refresh() async {
    try {
      final rows = await _api.months(scope);
      if (_disposed) return;
      batch(() {
        setMonths(rows);
        error.value = null;
      });
    } on Exception catch (cause) {
      if (!_disposed) error.value = cause.toString();
      rethrow;
    }
  }

  /// Lay the months out; ones already read keep their photos unless their
  /// count moved, in which case they're read again.
  void setMonths(List<(String, int)> rows) {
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
    loaded.value = true;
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
      final assets = await _api.month(scope, key);
      if (_disposed) return;
      _put(
        key,
        (month) =>
            month.copyWith(assets: assets, loading: false, clearError: true),
      );
      _followPending(key, assets);
    } on Exception catch (cause) {
      if (_disposed) return;
      _put(
        key,
        (month) => month.copyWith(loading: false, error: cause.toString()),
      );
    }
  }

  bool _hasPending(List<RemotePhoto> assets) => assets.any(
    (asset) => !asset.isVideo && (asset.thumbUrl == null || asset.editPending),
  );

  void _onLibraryEvent(GPhotoLibraryEventsData data) {
    if (_disposed) return;
    final update = data.photoLibraryEvents;
    final monthKey = update.month;
    final target = monthKey != null
        ? _find(monthKey)
        : [
            for (final month in months.peek())
              if (month.assets?.any((a) => a.workId == update.workId) ?? false)
                month,
          ].firstOrNull;
    if (target?.assets != null) {
      _retries.remove(target!.month);
      unawaited(loadMonth(target.month, again: true));
    }
  }

  void _pollPendingMonths() {
    if (_disposed) return;
    for (final month in months.peek()) {
      final assets = month.assets;
      if (assets == null || !_hasPending(assets)) continue;
      final tries = _retries[month.month] ?? 0;
      if (tries >= _pendingRetries) continue;
      _retries[month.month] = tries + 1;
      unawaited(loadMonth(month.month, again: true));
    }
  }

  /// Pictures are made just after an upload or edit lands; ask again only when
  /// the live subscription cannot deliver updates.
  void _followPending(String key, List<RemotePhoto> assets) {
    if (!_hasPending(assets)) {
      _retries.remove(key);
      return;
    }
    if (_stopLive != null) return;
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

  /// Show what a change left of [changed]: each one [keep] says still
  /// belongs here takes its new state, the rest leave, and the months
  /// follow. One whose month moved leaves too; a refresh brings it back.
  void apply(
    Iterable<RemotePhoto> changed,
    bool Function(RemotePhoto photo) keep,
  ) {
    final byId = {for (final photo in changed) photo.workId: photo};
    if (byId.isEmpty) return;
    List<RemotePhoto> settle(RemoteMonth month, List<RemotePhoto> assets) {
      final next = <RemotePhoto>[];
      for (final asset in assets) {
        final after = byId[asset.workId];
        if (after == null) {
          next.add(asset);
        } else if (keep(after) &&
            (after.takenMonth ?? month.month) == month.month) {
          next.add(after);
        }
      }
      return next;
    }

    _reshape((month, assets) => settle(month, assets), byId.keys.toSet());
  }

  /// Take photos out by id, as when they've been deleted or left the scope.
  void drop(Iterable<String> ids) {
    final gone = ids.toSet();
    if (gone.isEmpty) return;
    _reshape(
      (_, assets) => [
        for (final asset in assets)
          if (!gone.contains(asset.workId)) asset,
      ],
      gone,
    );
  }

  /// Give months holding any of [touched] what [change] makes of their
  /// photos, keeping counts in step, and leave out months left empty.
  void _reshape(
    List<RemotePhoto> Function(RemoteMonth month, List<RemotePhoto> assets)
    change,
    Set<String> touched,
  ) {
    final next = <RemoteMonth>[];
    for (final month in months.value) {
      final assets = month.assets;
      if (assets == null ||
          !assets.any((asset) => touched.contains(asset.workId))) {
        next.add(month);
        continue;
      }
      final kept = change(month, assets);
      final count = month.count - (assets.length - kept.length);
      if (count > 0) next.add(month.copyWith(assets: kept, count: count));
    }
    months.value = next;
  }

  void dispose() {
    _disposed = true;
    _stopLive?.call();
    _stopLive = null;
    for (final timer in _timers) {
      timer.cancel();
    }
    _timers.clear();
  }
}
