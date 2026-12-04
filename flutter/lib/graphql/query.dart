// SPDX-License-Identifier: AGPL-3.0-only
//
// The one seam between Ferry's streams and the app: a request mirrored into
// signals, or several subscriptions with a query to poll while they can't
// deliver. Screens and services hold these and read them inside SignalBuilder;
// nothing else in the app listens to a GraphQL stream.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../services/graphql.dart';

class Query<TData, TVars> {
  Query(this._client, this._request) {
    _listen();
  }

  final Client _client;
  final OperationRequest<TData, TVars> _request;
  StreamSubscription<OperationResponse<TData, TVars>>? _subscription;

  /// Last good answer; kept through a failed refetch.
  final data = signal<TData?>(null);
  final error = signal<Exception?>(null);
  final loading = signal(true);

  /// Nothing to show yet.
  late final waiting = computed(() => data.value == null && loading.value);

  void _listen() {
    _subscription = _client.request(_request).listen((response) {
      batch(() {
        if (response.data != null) data.value = response.data;
        error.value = failureOf(response);
        // Ferry calls a response with only GraphQL errors still loading.
        loading.value = response.loading && !response.hasErrors;
      });
    });
  }

  /// Ask again. The cache answers first when it can, then the network.
  void refetch() {
    loading.value = true;
    unawaited(_subscription?.cancel());
    _listen();
  }

  void dispose() {
    unawaited(_subscription?.cancel());
  }
}

/// One subscription behind a [LiveQuery], and how its answer changes the value.
abstract class LiveFeed<T extends Object> {
  const LiveFeed._();

  // A static method rather than a constructor, so the subscription's own types
  // are inferred from [request] rather than the list it's in.
  static LiveFeed<T> of<T extends Object, TData, TVars>(
    OperationRequest<TData, TVars> request,
    T Function(T? value, TData data) apply,
  ) => _LiveFeed(request, apply);

  StreamSubscription<void> _listen(
    Client client, {
    required T? Function() value,
    required void Function(T next) onData,
    required void Function() onFailed,
  });
}

class _LiveFeed<T extends Object, TData, TVars> extends LiveFeed<T> {
  const _LiveFeed(this._request, this._apply) : super._();

  final OperationRequest<TData, TVars> _request;
  final T Function(T? value, TData data) _apply;

  @override
  StreamSubscription<void> _listen(
    Client client, {
    required T? Function() value,
    required void Function(T next) onData,
    required void Function() onFailed,
  }) => client
      .request(_request)
      .listen(
        (response) {
          final data = response.data;
          if (failureOf(response) != null) {
            onFailed();
          } else if (data != null) {
            onData(_apply(value(), data));
          }
        },
        onError: (Object _) => onFailed(),
        onDone: onFailed,
      );
}

/// A value the server pushes through subscriptions, which answer with the
/// current value at once. Nothing arrives while the home server's socket is
/// down, behind a proxy without WebSocket upgrades or while it reconnects, so
/// [fetch] runs every [every] until the feeds are live again.
class LiveQuery<T extends Object> {
  LiveQuery(
    this._graphql, {
    required this._feeds,
    required this._fetch,
    required this._every,
  }) {
    for (var i = 0; i < _feeds.length; i++) {
      _subscribe(i);
    }
    _stop = effect(() {
      final period = polling.value ? _period.value : null;
      untracked(() => _schedule(period));
    });
  }

  final GraphqlService _graphql;
  final List<LiveFeed<T>> _feeds;
  final Future<T> Function() _fetch;
  final Duration Function(T? value) _every;
  late final _subscriptions = List<StreamSubscription<void>?>.filled(
    _feeds.length,
    null,
  );
  late final void Function() _stop;
  final _failed = signal<Set<int>>(const {});
  Timer? _timer;
  Duration? _timerPeriod;
  var _pushes = 0;
  var _closed = false;

  final data = signal<T?>(null);

  /// Why the last fetch failed; cleared by any answer since.
  final error = signal<Exception?>(null);
  final loading = signal(true);

  late final waiting = computed(() => data.value == null && loading.value);

  /// Fetching on a schedule, as nothing is being pushed.
  late final polling = computed(
    () => !_graphql.socketOpen.value || _failed.value.isNotEmpty,
  );

  late final _period = computed(() => _every(data.value));

  void _subscribe(int feed) {
    unawaited(_subscriptions[feed]?.cancel());
    _subscriptions[feed] = _feeds[feed]._listen(
      _graphql.client,
      value: data.peek,
      onData: (next) {
        _pushes++;
        batch(() {
          data.value = next;
          error.value = null;
          loading.value = false;
          if (_failed.peek().contains(feed)) {
            _failed.value = {..._failed.peek()}..remove(feed);
          }
        });
      },
      onFailed: () {
        if (!_closed) _failed.value = {..._failed.peek(), feed};
      },
    );
  }

  void _schedule(Duration? period) {
    if (period == _timerPeriod) return;
    final starting = _timerPeriod == null;
    _timer?.cancel();
    _timerPeriod = period;
    if (period == null) return;
    if (starting) unawaited(_poll());
    _timer = Timer.periodic(period, (_) => unawaited(_poll()));
  }

  Future<void> _poll() {
    if (_graphql.socketOpen.peek()) {
      _failed.peek().forEach(_subscribe);
    }
    return _refresh();
  }

  Future<void> _refresh() async {
    final pushes = _pushes;
    loading.value = true;
    try {
      final next = await _fetch();
      if (_closed) return;
      batch(() {
        // A push since asking is newer than this answer.
        if (_pushes == pushes) data.value = next;
        error.value = null;
      });
    } on Exception catch (cause) {
      if (!_closed) error.value = cause;
    } finally {
      if (!_closed) loading.value = false;
    }
  }

  /// Ask now, pushed or not.
  void refetch() => unawaited(_refresh());

  void dispose() {
    _closed = true;
    _stop();
    _timer?.cancel();
    for (final subscription in _subscriptions) {
      unawaited(subscription?.cancel());
    }
  }
}

/// A cursor-paged list. Pages arrive through [fetch], which returns the items
/// and the next cursor (null at the end).
class Pager<T> {
  Pager(this.fetch);

  final Future<(List<T>, String?)> Function(String? after) fetch;

  final items = signal<List<T>>(const []);
  final loading = signal(false);
  final error = signal<Exception?>(null);
  final hasMore = signal(true);
  String? _cursor;
  int _generation = 0;

  late final waiting = computed(() => items.value.isEmpty && loading.value);

  Future<void> refresh() {
    _generation++;
    _cursor = null;
    batch(() {
      hasMore.value = true;
      loading.value = false;
    });
    return _load(replace: true);
  }

  Future<void> loadMore() => _load(replace: false);

  Future<void> _load({required bool replace}) async {
    if (loading.value || !hasMore.value) return;
    final generation = _generation;
    batch(() {
      loading.value = true;
      error.value = null;
    });
    try {
      final (page, next) = await fetch(_cursor);
      if (generation != _generation) return;
      _cursor = next;
      batch(() {
        items.value = replace ? page : [...items.value, ...page];
        hasMore.value = next != null;
      });
    } on Exception catch (cause) {
      if (generation == _generation) error.value = cause;
    } finally {
      if (generation == _generation) loading.value = false;
    }
  }
}
