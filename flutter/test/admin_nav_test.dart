// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/admin/admin_controller.dart';
import 'package:noflex/features/admin/admin_screen.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/features/reports/reports.dart';
import 'package:noflex/features/setup/setup_progress.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/user_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

/// A server that never answers: every section stays on its skeleton, which is
/// all the navigation needs.
class _Graphql extends GraphqlService {
  _Graphql(super.tokens);

  final _client = Client(
    link: Link.function((request, [forward]) => const Stream.empty()),
    cache: Cache(),
  );

  @override
  Client get client => _client;

  @override
  Client clientFor(ServerRef? server) => _client;

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) => Completer<TData>().future;
}

class _Reports extends ReportsService {
  @override
  ReadonlySignal<int?> get openCount => signal(3);
}

void main() {
  test('every section sits in one group, in the web’s order', () {
    expect(
      [for (final group in AdminGroup.values) group.label],
      [null, 'Watching', 'Media', 'People', 'Server'],
    );
    expect(
      [
        for (final group in AdminGroup.values)
          [for (final section in group.sections) section.name],
      ],
      [
        ['overview'],
        ['playback', 'activity', 'reports'],
        ['libraries', 'indexing', 'requests', 'plugins'],
        ['users', 'photos'],
        ['transcoding', 'acceleration', 'resources', 'server', 'logs'],
      ],
    );
    final listed = [for (final group in AdminGroup.values) ...group.sections];
    expect(listed, AdminSection.values);
    for (final section in AdminSection.values) {
      expect(section.about, isNotEmpty, reason: section.name);
    }
  });

  group('the screen', () {
    late SessionService session;

    setUp(() {
      FlutterSecureStorage.setMockInitialValues({});
      SharedPreferences.setMockInitialValues({});
      final tokens = TokenStore();
      final graphql = _Graphql(tokens);
      session = SessionService(
        tokens: tokens,
        graphql: graphql,
        identity: DeviceIdentity(tokens),
        decoders: DecoderProbeService(),
        watchState: WatchStateService(),
      );
      getIt
        ..registerSingleton(tokens)
        ..registerSingleton<GraphqlService>(graphql)
        ..registerSingleton(NavService())
        ..registerSingleton(WatchStateService())
        ..registerSingleton(DownloadsService())
        ..registerSingleton(session)
        ..registerLazySingleton<ReportsService>(_Reports.new);
      session.viewer.value = GUserFieldsData(
        (b) => b
          ..id = 'ada'
          ..name = 'Ada'
          ..username = 'ada'
          ..hasPin = false
          ..isAdmin = true
          ..canBrowsePeople = true
          ..role = GUserRole.ADMIN
          ..createdAt = DateTime.utc(2026),
      );
      session.setupProgress.value = const SetupProgress(
        seen: ['hello', 'hardware'],
      );
    });
    tearDown(getIt.reset);

    // A row's count, beside its label.
    Finder badgeOf(String label, {String count = '9'}) => find.descendant(
      of: find.ancestor(of: find.text(label), matching: find.byType(Row)).first,
      matching: find.text(count),
    );

    Future<void> pump(WidgetTester tester, Size size) async {
      tester.view.physicalSize = size;
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(
        MaterialApp(
          navigatorKey: rootNavigatorKey,
          home: const AdminScreen(initial: AdminSection.photos),
        ),
      );
      await tester.pump(const Duration(seconds: 1));
    }

    // Disposed, so the sections' timers stop.
    Future<void> leave(WidgetTester tester) async {
      await tester.pumpWidget(const SizedBox());
      await tester.pump(const Duration(seconds: 1));
    }

    testWidgets('wide: the grouped list beside the section, and the guide', (
      tester,
    ) async {
      await pump(tester, const Size(1400, 1000));
      for (final label in ['WATCHING', 'MEDIA', 'PEOPLE', 'SERVER']) {
        expect(find.text(label), findsOneWidget, reason: label);
      }
      expect(find.text('Setup guide'), findsOneWidget);
      expect(badgeOf('Setup guide'), findsOneWidget);
      expect(badgeOf('Reports', count: '3'), findsOneWidget);
      // The open section's title and what it's for.
      expect(find.text(AdminSection.photos.about), findsOneWidget);

      await tester.tap(find.text('Scans and search'));
      await tester.pump(const Duration(seconds: 1));
      expect(find.text(AdminSection.indexing.about), findsOneWidget);
      expect(find.text(AdminSection.photos.about), findsNothing);
      await leave(tester);
    });

    testWidgets('phone: the picker opens the list in a sheet', (tester) async {
      await pump(tester, const Size(400, 860));
      expect(find.text('WATCHING'), findsNothing);
      expect(find.text(AdminSection.photos.about), findsOneWidget);

      await tester.tap(find.bySemanticsLabel('Administration sections'));
      await tester.pump(const Duration(seconds: 1));
      for (final label in ['WATCHING', 'MEDIA', 'PEOPLE', 'SERVER']) {
        expect(find.text(label), findsOneWidget, reason: label);
      }
      expect(find.text('Setup guide'), findsOneWidget);

      await tester.ensureVisible(find.text('General'));
      await tester.pump(const Duration(seconds: 1));
      await tester.tap(find.text('General'));
      // Frame by frame, as the sheet runs out.
      for (var i = 0; i < 6; i++) {
        await tester.pump(const Duration(milliseconds: 100));
      }
      // The sheet closed on the pick, and the section changed.
      expect(find.text('WATCHING'), findsNothing);
      expect(find.text(AdminSection.server.about), findsOneWidget);
      await leave(tester);
    });

    testWidgets('the overview offers what’s left of the guide', (tester) async {
      tester.view.physicalSize = const Size(1400, 1000);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(
        MaterialApp(navigatorKey: rootNavigatorKey, home: const AdminScreen()),
      );
      await tester.pump(const Duration(seconds: 1));
      expect(find.text('Finish setting up'), findsOneWidget);
      expect(
        find.text('9 steps of the setup guide left, each a minute or two.'),
        findsOneWidget,
      );
      session.setupProgress.value = SetupProgress.all;
      await tester.pump(const Duration(seconds: 1));
      expect(find.text('Finish setting up'), findsNothing);
      await leave(tester);
    });
  });
}
