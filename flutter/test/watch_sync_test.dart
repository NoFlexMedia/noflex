// SPDX-License-Identifier: AGPL-3.0-only

import 'package:ferry/ferry.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/graphql/queries/__generated__/linked_server_synced.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/linked_server_synced.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/sync_watch_state.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/sync_watch_state.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/watch_sync_items.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/watch_sync_items.req.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/linked_server_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_sync.dart';
import 'package:signals_flutter/signals_flutter.dart';

class _SyncCall {
  _SyncCall(this.target, this.request);
  final String target;
  final Object request;
}

class _FakeGraphql extends Fake implements GraphqlService {
  _FakeGraphql({
    required this.homeItems,
    required this.remoteItems,
    this.failingServers = const {},
  });

  final List<GWatchSyncItemsData_watchSyncItems> homeItems;
  final Map<String, List<GWatchSyncItemsData_watchSyncItems>> remoteItems;
  final Set<String> failingServers;
  final calls = <_SyncCall>[];

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    final target = server?.id ?? 'home';
    calls.add(_SyncCall(target, request));
    if (server != null && failingServers.contains(server.id)) {
      throw const ServerUnreachable('offline');
    }
    if (request is GWatchSyncItemsReq) {
      final items = server == null
          ? homeItems
          : (remoteItems[server.id] ?? const []);
      return GWatchSyncItemsData((b) => b..watchSyncItems.addAll(items))
          as TData;
    }
    if (request is GSyncWatchStateReq) {
      final syncReq = request as GSyncWatchStateReq;
      final count = syncReq.vars.items.length;
      return GSyncWatchStateData((b) => b..syncWatchState = count) as TData;
    }
    if (request is GLinkedServerSyncedReq) {
      final syncedReq = request as GLinkedServerSyncedReq;
      return GLinkedServerSyncedData(
        (b) => b
          ..updateLinkedServer = GLinkedServerSyncedData_updateLinkedServer(
            (u) => u..id = syncedReq.vars.id,
          ).toBuilder(),
      ) as TData;
    }
    throw UnimplementedError('Unexpected request $request');
  }
}

GLinkedServerFields _server(
  String id, {
  bool syncEnabled = true,
  String apiKey = 'secret',
  DateTime? syncedUntil,
}) => GLinkedServerFieldsData(
  (b) => b
    ..id = id
    ..origin = 'https://$id.example'
    ..name = 'Server $id'
    ..apiKey = apiKey
    ..syncEnabled = syncEnabled
    ..syncedUntil = syncedUntil,
);

GWatchSyncItemsData_watchSyncItems _item(
  String imdb, {
  bool played = true,
  int? positionMs,
  required DateTime lastPlayed,
}) => GWatchSyncItemsData_watchSyncItems(
  (b) => b
    ..externalIds.add(
      GWatchSyncItemsData_watchSyncItems_externalIds(
        (e) => e
          ..namespace = 'imdb'
          ..value = imdb,
      ),
    )
    ..played = played
    ..positionMs = positionMs
    ..lastPlayed = lastPlayed,
);

void main() {
  test(
    'syncs two-way, skips disabled or keyless servers, and advances bookmark',
    () async {
      final now = DateTime.utc(2026, 12, 8, 10, 0, 0);
      final homeItem = _item('tt0001', lastPlayed: DateTime.utc(2026, 12, 7));
      final remoteItem = _item(
        'tt0002',
        played: false,
        positionMs: 42000,
        lastPlayed: DateTime.utc(2026, 12, 8, 9),
      );
      final graphql = _FakeGraphql(
        homeItems: [homeItem],
        remoteItems: {
          's1': [remoteItem],
        },
      );
      final servers = signal<List<GLinkedServerFields>>([
        _server('s1'),
        _server('disabled', syncEnabled: false),
        _server('nokey', apiKey: ''),
      ]);
      final service = WatchSyncService(
        graphql: graphql,
        linkedServers: servers,
        clock: () => now,
      );
      addTearDown(service.dispose);

      await service.sync();

      final watchQueries = graphql.calls
          .where((c) => c.request is GWatchSyncItemsReq)
          .toList();
      expect(watchQueries.map((c) => c.target).toSet(), {'home', 's1'});
      final expectedSince = now.subtract(
        const Duration(days: WatchSyncService.firstSyncDays),
      );
      expect(
        (watchQueries.first.request as GWatchSyncItemsReq).vars.since,
        expectedSince,
      );

      final pushed = graphql.calls
          .where((c) => c.request is GSyncWatchStateReq)
          .toList();
      expect(pushed.length, 2);
      expect(
        pushed
            .where((c) => c.target == 's1')
            .map(
              (c) => (c.request as GSyncWatchStateReq)
                  .vars
                  .items
                  .single
                  .externalIds
                  .single
                  .value,
            ),
        ['tt0001'],
      );
      expect(
        pushed
            .where((c) => c.target == 'home')
            .map(
              (c) => (c.request as GSyncWatchStateReq)
                  .vars
                  .items
                  .single
                  .externalIds
                  .single
                  .value,
            ),
        ['tt0002'],
      );

      final bookmark = graphql.calls
          .where((c) => c.request is GLinkedServerSyncedReq)
          .single;
      expect((bookmark.request as GLinkedServerSyncedReq).vars.id, 's1');
      expect((bookmark.request as GLinkedServerSyncedReq).vars.until, now);
      expect(servers.value.first.syncedUntil, now);
    },
  );

  test(
    'uses previous syncedUntil and keeps other peers syncing on failure',
    () async {
      final prev = DateTime.utc(2026, 12, 1);
      final now = DateTime.utc(2026, 12, 8, 12);
      final graphql = _FakeGraphql(
        homeItems: const [],
        remoteItems: const {},
        failingServers: {'down'},
      );
      final servers = signal<List<GLinkedServerFields>>([
        _server('down', syncedUntil: prev),
        _server('up', syncedUntil: prev),
      ]);
      final service = WatchSyncService(
        graphql: graphql,
        linkedServers: servers,
        clock: () => now,
      );
      addTearDown(service.dispose);

      await service.sync();

      expect(servers.value.firstWhere((s) => s.id == 'down').syncedUntil, prev);
      expect(servers.value.firstWhere((s) => s.id == 'up').syncedUntil, now);
      final upQuery =
          graphql.calls
                  .where(
                    (c) => c.target == 'up' && c.request is GWatchSyncItemsReq,
                  )
                  .single
                  .request
              as GWatchSyncItemsReq;
      expect(upQuery.vars.since, prev);
    },
  );

  test('scheduleSync debounces and cancel prevents pending run', () async {
    final graphql = _FakeGraphql(homeItems: const [], remoteItems: const {});
    final servers = signal<List<GLinkedServerFields>>([_server('s1')]);
    final service = WatchSyncService(
      graphql: graphql,
      linkedServers: servers,
      deferDelay: const Duration(milliseconds: 20),
    );
    addTearDown(service.dispose);

    service.scheduleSync();
    service.cancel();
    await Future<void>.delayed(const Duration(milliseconds: 50));
    expect(graphql.calls, isEmpty);

    service.scheduleSync();
    await Future<void>.delayed(const Duration(milliseconds: 50));
    expect(graphql.calls, isNotEmpty);
  });
}
