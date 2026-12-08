// SPDX-License-Identifier: AGPL-3.0-only

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:gql_exec/gql_exec.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/rooms/watch_rooms_screen.dart';
import 'package:noflex/graphql/queries/__generated__/media_files.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/media_files.req.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/user_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/session.dart';
import 'package:signals_flutter/signals_flutter.dart';

class _Graphql extends Fake implements GraphqlService {
  _Graphql(this.client);

  @override
  final Client client;

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    if (request is GMediaFilesReq) {
      return GMediaFilesData((b) => b..mediaFiles.clear()) as TData;
    }
    throw UnimplementedError('Unexpected request $request');
  }
}

class _Session extends Fake implements SessionService {
  @override
  final viewer = signal<GUserFields?>(null);
}

void main() {
  tearDown(getIt.reset);

  Future<void> openRooms(
    WidgetTester tester,
    List<String> ids, {
    String? roomId,
  }) async {
    final client = Client(
      link: Link.function((request, [forward]) async* {
        yield Response(
          response: const {},
          data: {
            '__typename': 'Query',
            'watchRooms': [
              for (final id in ids)
                {
                  '__typename': 'WatchRoom',
                  'id': id,
                  'hostUserId': 'host',
                  'editionId': 'ed',
                  'mediaFileId': 'file',
                  'state': 'PAUSED',
                  'positionMs': 0,
                  'sequence': 0,
                  'createdAt': '2026-01-01T00:00:00Z',
                  'updatedAt': '2026-01-01T00:00:00Z',
                  'edition': null,
                  'work': null,
                  'members': [],
                },
            ],
          },
        );
      }),
    );
    addTearDown(client.dispose);
    getIt
      ..registerSingleton<GraphqlService>(_Graphql(client))
      ..registerSingleton<SessionService>(_Session());

    final navigatorKey = GlobalKey<NavigatorState>();
    await tester.pumpWidget(
      MaterialApp(navigatorKey: navigatorKey, home: const Text('Home')),
    );
    navigatorKey.currentState!
        .push<void>(
          MaterialPageRoute(builder: (_) => WatchRoomsScreen(roomId: roomId)),
        )
        .ignore();
    await tester.pumpAndSettle();
  }

  Future<void> back(WidgetTester tester) async {
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
  }

  testWidgets('Back returns to all rooms before leaving Watch Rooms', (
    tester,
  ) async {
    await openRooms(tester, ['first', 'second']);
    await tester.tap(find.text('Open room').first);
    await tester.pumpAndSettle();
    expect(find.text('All rooms'), findsOneWidget);

    await back(tester);
    expect(find.text('All rooms'), findsNothing);
    expect(find.text('Open rooms'), findsOneWidget);

    await back(tester);
    expect(find.text('Home'), findsOneWidget);
  });

  testWidgets('All rooms shows the list and the app bar Back leaves', (
    tester,
  ) async {
    await openRooms(tester, ['first', 'second'], roomId: 'first');
    await tester.tap(find.text('All rooms'));
    await tester.pumpAndSettle();
    expect(find.text('Open rooms'), findsOneWidget);

    await tester.tap(find.text('Open room').first);
    await tester.pumpAndSettle();
    expect(find.text('All rooms'), findsOneWidget);
    await tester.tap(find.byType(BackButton));
    await tester.pumpAndSettle();
    expect(find.text('Home'), findsOneWidget);
  });

  testWidgets('iOS edge swipe still leaves a focused room', (tester) async {
    await openRooms(tester, ['first', 'second'], roomId: 'first');
    expect(find.text('All rooms'), findsOneWidget);

    await tester.dragFrom(const Offset(1, 300), const Offset(600, 0));
    await tester.pumpAndSettle();
    expect(find.text('Home'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.iOS));

  testWidgets('Back leaves an auto-focused single room', (tester) async {
    await openRooms(tester, ['first']);
    expect(find.text('Watch room'), findsOneWidget);
    expect(find.text('All rooms'), findsNothing);

    await back(tester);
    expect(find.text('Home'), findsOneWidget);
  });

  testWidgets('Back leaves when the requested room is missing', (tester) async {
    await openRooms(tester, ['first', 'second'], roomId: 'missing');
    expect(find.text('Open rooms'), findsOneWidget);

    await back(tester);
    expect(find.text('Home'), findsOneWidget);
  });
}
