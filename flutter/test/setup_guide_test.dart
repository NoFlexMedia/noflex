// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:built_value/json_object.dart';
import 'package:ferry/ferry.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/features/photos/photos_service.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/features/setup/guide_screen.dart';
import 'package:noflex/features/setup/library_setup.dart';
import 'package:noflex/features/setup/setup_progress.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/__generated__/set_preference.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/set_preference.req.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/user_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/toast_service.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// A server that keeps every preference it's sent and never answers anything
/// else: each step stays on its skeleton, which is all the guide needs.
class _Graphql extends GraphqlService {
  _Graphql(super.tokens);

  final saved = <Object?>[];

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
  }) {
    if (request case final GSetPreferenceReq set) {
      expect(set.vars.key, setupGuideKey);
      saved.add(set.vars.value.value);
      return Future.value(
        GSetPreferenceData(
          (b) => b.setPreference
            ..key = set.vars.key
            ..value = set.vars.value,
        ) as TData,
      );
    }
    return Completer<TData>().future;
  }
}

void main() {
  test('the steps keep the web’s keys and order', () {
    // `STEPS` in web/src/lib/setup.svelte.ts.
    expect(
      [for (final step in SetupStep.values) step.key],
      [
        'hello',
        'hardware',
        'sources',
        'libraries',
        'smart',
        'photos',
        'priorities',
        'keys',
        'requests',
        'sharing',
        'apps',
        'done',
      ],
    );
    expect(
      [for (final step in SetupStep.values) step.chapter.name],
      [
        'basics',
        'basics',
        'media',
        'media',
        'media',
        'media',
        'running',
        'running',
        'people',
        'people',
        'people',
        'people',
      ],
    );
  });

  group('progress', () {
    test('reads and writes the web’s record', () {
      final fromWeb = SetupProgress.fromJson({
        'seen': ['hello', 'hardware', 'somethingNew'],
        'finished': false,
      });
      expect(fromWeb.saw(SetupStep.hardware), isTrue);
      expect(fromWeb.saw(SetupStep.sources), isFalse);
      // Keys only another client knows survive a round trip.
      expect(fromWeb.toJson(), {
        'seen': ['hello', 'hardware', 'somethingNew'],
        'finished': false,
      });
      expect(SetupProgress.fromJson(fromWeb.toJson()), fromWeb);
      expect(fromWeb.seeing(SetupStep.sources).toJson()['seen'], [
        'hello',
        'hardware',
        'somethingNew',
        'sources',
      ]);
    });

    test('forgives what it can’t read', () {
      expect(SetupProgress.fromJson(null), const SetupProgress());
      expect(SetupProgress.fromJson('nonsense'), const SetupProgress());
      expect(
        SetupProgress.fromJson({
          'seen': ['hello', 3, null],
          'finished': 'yes',
        }),
        const SetupProgress(seen: ['hello']),
      );
    });

    test('counts what’s left and where to resume', () {
      expect(const SetupProgress().remaining, 11);
      expect(const SetupProgress().landing, SetupStep.hello);
      const partway = SetupProgress(seen: ['hello', 'hardware', 'libraries']);
      expect(partway.remaining, 8);
      expect(partway.landing, SetupStep.sources);
      expect(SetupProgress.all.remaining, 0);
      // A finished guide opens at the start again.
      expect(SetupProgress.all.landing, SetupStep.hello);
    });
  });

  group('the guide', () {
    late SessionService session;
    late _Graphql graphql;

    setUp(() {
      FlutterSecureStorage.setMockInitialValues({});
      SharedPreferences.setMockInitialValues({});
      final tokens = TokenStore();
      graphql = _Graphql(tokens);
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
        ..registerSingleton(ToastService())
        ..registerSingleton(WatchStateService())
        ..registerSingleton(DownloadsService())
        ..registerSingleton(PhotosService())
        ..registerSingleton(session)
        ..registerSingleton(
          LibrarySetup(),
          dispose: (setup) => setup.dispose(),
        );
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
    });
    tearDown(getIt.reset);

    Future<void> open(WidgetTester tester, {VoidCallback? onDone}) async {
      tester.view.physicalSize = const Size(1400, 1000);
      tester.view.devicePixelRatio = 1;
      addTearDown(tester.view.reset);
      await tester.pumpWidget(
        MaterialApp(
          navigatorKey: rootNavigatorKey,
          // Still, so the drifting wall and the diagrams' dots don't keep
          // every frame busy.
          builder: (context, child) => MediaQuery(
            data: MediaQuery.of(context).copyWith(disableAnimations: true),
            child: child!,
          ),
          home: SetupGuideScreen(onDone: onDone ?? () {}),
        ),
      );
      await tester.pump(const Duration(seconds: 1));
    }

    Future<void> tap(WidgetTester tester, String label) async {
      await tester.tap(find.bySemanticsLabel(label).last);
      await tester.pump(const Duration(seconds: 1));
      await tester.pump(const Duration(seconds: 1));
    }

    // Disposed, so the steps' timers stop.
    Future<void> leave(WidgetTester tester) async {
      await tester.pumpWidget(const SizedBox());
      await tester.pump(const Duration(seconds: 1));
    }

    String where(WidgetTester tester) {
      final count = find.textContaining(RegExp(r'^\d+ of 12$'));
      return tester.widget<Text>(count).data!;
    }

    testWidgets('walks the steps in order, saving each one seen', (
      tester,
    ) async {
      await open(tester);
      expect(where(tester), '1 of 12');
      expect(find.text('THE BASICS'), findsOneWidget);
      // Nothing to skip on the welcome.
      expect(find.bySemanticsLabel('Skip for now'), findsNothing);

      await tap(tester, 'Begin');
      expect(where(tester), '2 of 12');
      expect(graphql.saved.last, {
        'seen': ['hello'],
        'finished': false,
      });

      // Every step after can be put off.
      for (final step in SetupStep.values.skip(2)) {
        await tap(tester, 'Skip for now');
        expect(where(tester), '${step.index + 1} of 12', reason: step.key);
      }
      expect(find.text('You’re all set.'), findsOneWidget);
      expect(session.setupProgress.value.toJson(), {
        'seen': [
          for (final step in SetupStep.values)
            if (step != SetupStep.done) step.key,
        ],
        'finished': false,
      });
      expect(graphql.saved.last, session.setupProgress.value.toJson());

      // Back goes back without marking anything.
      final saves = graphql.saved.length;
      await tester.binding.handlePopRoute();
      await tester.pump(const Duration(seconds: 1));
      expect(where(tester), '11 of 12');
      expect(graphql.saved.length, saves);
      await leave(tester);
    });

    testWidgets('a guide begun elsewhere picks up where it was left', (
      tester,
    ) async {
      session.setupProgress.value = SetupProgress.fromJson({
        'seen': ['hello', 'hardware', 'sources'],
        'finished': false,
      });
      await open(tester);
      // It opens on the first step not seen.
      expect(where(tester), '4 of 12');
      expect(find.text('YOUR MEDIA'), findsWidgets);

      await tap(tester, 'Welcome');
      expect(where(tester), '1 of 12');
      await tap(tester, 'Pick up where you left off');
      expect(where(tester), '4 of 12');
      await leave(tester);
    });

    testWidgets('finishing records it and leaves', (tester) async {
      session.setupProgress.value = const SetupProgress(seen: ['hello']);
      var left = false;
      await open(tester, onDone: () => left = true);
      await tap(tester, 'All set');
      expect(find.text('You’re all set.'), findsOneWidget);
      await tap(tester, 'Start watching');
      expect(left, isTrue);
      expect(graphql.saved.last, {
        'seen': [for (final step in SetupStep.values) step.key],
        'finished': true,
      });
      expect(JsonObject(graphql.saved.last).value, SetupProgress.all.toJson());
      await leave(tester);
    });
  });
}
