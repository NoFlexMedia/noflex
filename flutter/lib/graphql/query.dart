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

/// [request]'s answers, each a batch of entries; a failure is an error.
Stream<List<T>> batches<T, TData, TVars>(
  GraphqlService graphql,
  OperationRequest<TData, TVars> request,
  List<T> Function(TData data) entries,
) => graphql.client.request(request).expand((response) {
  final failure = failureOf(response);
  if (failure != null) throw failure;
  final data = response.data;
  return data == null ? const [] : [entries(data)];
});

/// Follows a GraphQL subscription while running [fallBack] every [every]
/// only when the home server's WebSocket is disconnected or the subscription
/// fails. Returns a stop callback that cancels both the subscription and timer.
void Function() followSubscription<TData, TVars>(
  GraphqlService graphql,
  OperationRequest<TData, TVars> request, {
  required void Function(TData data) onData,
  required void Function() fallBack,
  required Duration every,
}) {
  var closed = false;
  var failed = false;
  StreamSubscription<OperationResponse<TData, TVars>>? subscription;
  Timer? timer;

  String? originOf() {
    try {
      return graphql.tokens.origin.peek();
    } on Object {
      return null;
    }
  }

  late void Function() subscribe;

  void schedule() {
    if (closed) return;
    if (originOf() == null) {
      timer?.cancel();
      timer = null;
      return;
    }
    final polling = !graphql.socketOpen.peek() || failed;
    if (!polling) {
      timer?.cancel();
      timer = null;
      return;
    }
    timer ??= Timer.periodic(every, (_) {
      fallBack();
      if (failed && graphql.socketOpen.peek()) {
        subscribe();
        schedule();
      }
    });
  }

  subscribe = () {
    unawaited(subscription?.cancel());
    subscription = null;
    if (originOf() == null) return;
    failed = false;
    subscription = graphql.client
        .request(request)
        .listen(
          (response) {
            if (closed) return;
            if (failureOf(response) != null) {
              failed = true;
              schedule();
              return;
            }
            final data = response.data;
            if (data != null) {
              failed = false;
              schedule();
              onData(data);
            }
          },
          onError: (Object _) {
            if (closed) return;
            failed = true;
            schedule();
          },
          onDone: () {
            if (closed) return;
            failed = true;
            schedule();
          },
        );
  };

  subscribe();
  var wasOpen = graphql.socketOpen.peek();
  final stopSocket = effect(() {
    final open = graphql.socketOpen.value;
    untracked(() {
      if (open && !wasOpen) {
        if (subscription == null || failed) subscribe();
        fallBack();
      }
      wasOpen = open;
      schedule();
    });
  });

  return () {
    closed = true;
    stopSocket();
    timer?.cancel();
    timer = null;
    unawaited(subscription?.cancel());
    subscription = null;
  };
}

/// The newest end of a server ring (logs, plugin events) as it grows. A list's
/// own query reads a page; [subscribe] asks for what arrives after the newest
/// entry the view has, newest first, so following costs nothing while the ring
/// is quiet. While the socket is down, or the subscription fails, [fallBack] (a
/// refetch of the view's first page) runs every [every] instead.
class Tail<T> {
  Tail(
    this._graphql, {
    required this.subscribe,
    required this.id,
    required this.fallBack,
    required this.every,
  });

  /// Pushed entries kept ahead of the page; a view open all day drops the
  /// oldest.
  static const keep = 1000;

  final GraphqlService _graphql;

  /// Batches from after the entry with this id, or from now on without one.
  final Stream<List<T>> Function(String? after) subscribe;
  final String Function(T entry) id;
  final void Function() fallBack;
  final Duration every;

  /// Pushed since the view started following, newest first.
  final fresh = signal<List<T>>(const []);

  StreamSubscription<void>? _subscription;
  String? Function()? _newest;
  void Function()? _stopSocket;
  Timer? _timer;
  var _failed = false;

  /// Follow from after the entry [newest] names when asked. Stops any earlier
  /// following first.
  void follow(String? Function() newest) {
    stop();
    _newest = newest;
    _subscribe();
    var wasOpen = _graphql.socketOpen.peek();
    _stopSocket = effect(() {
      final open = _graphql.socketOpen.value;
      untracked(() {
        // The link resubscribes by itself, but the server may have restarted
        // with a new ring, so the page is read again.
        if (open && !wasOpen) {
          clear();
          fallBack();
        }
        wasOpen = open;
        _schedule();
      });
    });
  }

  void _subscribe() {
    unawaited(_subscription?.cancel());
    _failed = false;
    final after = fresh.peek().firstOrNull;
    _subscription = subscribe(after == null ? _newest?.call() : id(after))
        .listen(_add, onError: (Object _) => _fail(), onDone: _fail);
  }

  void _fail() {
    if (_newest == null || _failed) return;
    _failed = true;
    _schedule();
  }

  void _schedule() {
    final polling = !_graphql.socketOpen.peek() || _failed;
    if (!polling) {
      _timer?.cancel();
      _timer = null;
      return;
    }
    _timer ??= Timer.periodic(every, (_) {
      fallBack();
      if (_failed && _graphql.socketOpen.peek()) {
        // Taken up again, it's trusted until it fails again.
        _subscribe();
        _schedule();
      }
    });
  }

  void _add(List<T> batch) {
    final known = {for (final entry in fresh.peek()) id(entry)};
    final added = [
      for (final entry in batch)
        if (!known.contains(id(entry))) entry,
    ];
    if (added.isEmpty) return;
    fresh.value = [...added, ...fresh.peek()].take(keep).toList();
  }

  /// The pushed entries ahead of [page], without repeats.
  List<T> merged(List<T> page) {
    final pushed = fresh.value;
    if (pushed.isEmpty) return page;
    final read = {for (final entry in page) id(entry)};
    return [
      for (final entry in pushed)
        if (!read.contains(id(entry))) entry,
      ...page,
    ];
  }

  /// Forget what was pushed, as when the view's filters change.
  void clear() => fresh.value = const [];

  /// Stop following; what was pushed stays.
  void stop() {
    _newest = null;
    _stopSocket?.call();
    _stopSocket = null;
    _timer?.cancel();
    _timer = null;
    unawaited(_subscription?.cancel());
    _subscription = null;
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

  /// Counts refreshes that have landed, so a list can tell new results from
  /// more of the same.
  final refreshes = signal(0);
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
        if (replace) refreshes.value++;
      });
    } on Exception catch (cause) {
      if (generation == _generation) error.value = cause;
    } finally {
      if (generation == _generation) loading.value = false;
    }
  }
}
