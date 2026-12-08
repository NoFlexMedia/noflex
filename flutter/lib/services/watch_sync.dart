// SPDX-License-Identifier: AGPL-3.0-only
//
// Carries watch state two-way between the home server and linked servers,
// mirroring web/src/lib/sync.ts so finishing a title or toggling watched status
// stays in sync across servers.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../graphql/__generated__/schema.schema.gql.dart';
import '../graphql/queries/__generated__/linked_server_synced.req.gql.dart';
import '../graphql/queries/__generated__/sync_watch_state.req.gql.dart';
import '../graphql/queries/__generated__/watch_sync_items.data.gql.dart';
import '../graphql/queries/__generated__/watch_sync_items.req.gql.dart';
import '../graphql/queries/fragments/__generated__/linked_server_fields.data.gql.dart';
import '../models/work.dart';
import 'graphql.dart';

class WatchSyncService {
  WatchSyncService({
    required this.graphql,
    required this.linkedServers,
    DateTime Function()? clock,
    this.deferDelay = const Duration(seconds: 2),
  }) : _clock = clock ?? DateTime.now;

  static const firstSyncDays = 90;
  static const syncTimeout = Duration(seconds: 30);

  final GraphqlService graphql;
  final Signal<List<GLinkedServerFields>> linkedServers;
  final DateTime Function() _clock;
  final Duration deferDelay;

  Future<void>? _running;
  Timer? _deferred;

  /// Sync watch state two-way with every linked server that allows it and has
  /// an API key. Concurrent calls share the active pass, and unreachable peers
  /// are logged so other servers still sync.
  Future<void> sync() =>
      _running ??= _run().whenComplete(() => _running = null);

  Future<void> _run() async {
    final targets = [
      for (final server in linkedServers.peek())
        if (server.syncEnabled && server.apiKey.isNotEmpty) server,
    ];
    if (targets.isEmpty) return;
    await Future.wait([
      for (final server in targets)
        _syncWith(server).catchError((Object error) {
          debugPrint(
            "Couldn't sync watch state with ${server.name}; will retry. $error",
          );
        }),
    ]);
  }

  Future<void> _syncWith(GLinkedServerFields server) async {
    final startedAt = _clock().toUtc();
    final since =
        server.syncedUntil ??
        startedAt.subtract(const Duration(days: firstSyncDays));
    final remote = ServerRef(
      id: server.id,
      name: server.name,
      origin: server.origin,
      apiKey: server.apiKey,
    );
    final results = await Future.wait([
      graphql.run(
        GWatchSyncItemsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.since = since,
        ),
        timeout: syncTimeout,
      ),
      graphql.run(
        GWatchSyncItemsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.since = since,
        ),
        server: remote,
        timeout: syncTimeout,
      ),
    ]);
    final ours = results[0].watchSyncItems;
    final theirs = results[1].watchSyncItems;

    Future<void> apply(
      Iterable<GWatchSyncItemsData_watchSyncItems> items, {
      ServerRef? target,
    }) {
      final list = items.toList();
      if (list.isEmpty) return Future.value();
      return graphql.run(
        GSyncWatchStateReq(
          (b) => b
            ..vars.items.addAll([
              for (final item in list)
                GWatchSyncItemInput(
                  (i) => i
                    ..externalIds.addAll([
                      for (final ext in item.externalIds)
                        GExternalIdInput(
                          (e) => e
                            ..namespace = ext.namespace
                            ..value = ext.value,
                        ),
                    ])
                    ..season = item.season
                    ..episode = item.episode
                    ..played = item.played
                    ..positionMs = item.positionMs
                    ..lastPlayed = item.lastPlayed,
                ),
            ]),
        ),
        server: target,
        timeout: syncTimeout,
      );
    }

    await Future.wait([apply(ours, target: remote), apply(theirs)]);

    await graphql.run(
      GLinkedServerSyncedReq(
        (b) => b
          ..vars.id = server.id
          ..vars.until = startedAt,
      ),
      timeout: syncTimeout,
    );

    linkedServers.value = [
      for (final item in linkedServers.peek())
        if (item.id == server.id)
          GLinkedServerFieldsData(
            (b) => b
              ..id = item.id
              ..origin = item.origin
              ..name = item.name
              ..apiKey = item.apiKey
              ..syncEnabled = item.syncEnabled
              ..syncedUntil = startedAt,
          )
        else
          item,
    ];
  }

  /// Wait briefly after progress or play state settles so home commits finish
  /// first, then sync linked servers.
  void scheduleSync() {
    final hasTarget = linkedServers.peek().any(
      (server) => server.syncEnabled && server.apiKey.isNotEmpty,
    );
    if (!hasTarget) return;
    _deferred?.cancel();
    _deferred = Timer(deferDelay, () {
      _deferred = null;
      unawaited(sync());
    });
  }

  void cancel() {
    _deferred?.cancel();
    _deferred = null;
  }

  void dispose() => cancel();
}
