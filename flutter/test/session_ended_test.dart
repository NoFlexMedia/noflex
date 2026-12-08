// SPDX-License-Identifier: AGPL-3.0-only
//
// A session the server ended: who is told, and where the app goes. Nobody is
// taken off the device for it.

import 'dart:async';
import 'dart:convert';

import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/home/home_service.dart';
import 'package:noflex/features/onboarding/library_setup.dart';
import 'package:noflex/features/photos/locked/locked_folder.dart';
import 'package:noflex/features/photos/photos_service.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/graphql/queries/__generated__/mark_played.req.gql.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/indexing_service.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:noflex/services/provider_credits.dart';
import 'package:noflex/features/discover/requests.dart';
import 'package:noflex/features/reports/reports.dart';
import 'package:shared_preferences/shared_preferences.dart';

class _GatedStorage extends FlutterSecureStorage {
  final result = Completer<String?>();

  @override
  Future<String?> read({
    required String key,
    AppleOptions? iOptions,
    AndroidOptions? aOptions,
    LinuxOptions? lOptions,
    WebOptions? webOptions,
    AppleOptions? mOptions,
    WindowsOptions? wOptions,
  }) => result.future;
}

StoredAccount account(String name) =>
    StoredAccount(userId: name, name: name, access: 'a', refresh: 'r-$name');

http.Response _authRefusal() => http.Response(
  jsonEncode({
    'errors': [
      {'message': 'authentication required'},
    ],
  }),
  200,
);

http.Response _refreshed() => http.Response(
  jsonEncode({
    'data': {
      'refreshSession': {'token': 'new', 'refreshToken': 'new-refresh'},
    },
  }),
  200,
);

http.Response _played() => http.Response(
  jsonEncode({
    'data': {
      'markPlayed': {
        '__typename': 'UserData',
        'played': true,
        'positionMs': 0,
        'playCount': 1,
        'favorite': false,
      },
    },
  }),
  200,
);

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late TokenStore tokens;
  late SessionService session;
  late String code;

  setUp(() async {
    code = 'REFRESH_TOKEN_INVALID';
    FlutterSecureStorage.setMockInitialValues({});
    SharedPreferences.setMockInitialValues({'noflex.origin': 'http://server'});
    // A server that refuses whatever it's asked.
    final server = MockClient(
      (_) async => http.Response(
        jsonEncode({
          'errors': [
            {
              'message': 'refused',
              'extensions': {'code': code},
            },
          ],
        }),
        200,
      ),
    );
    tokens = TokenStore(client: server);
    await tokens.load();
    session = SessionService(
      tokens: tokens,
      graphql: GraphqlService(tokens, httpClient: server),
      identity: DeviceIdentity(tokens),
      decoders: DecoderProbeService(),
      watchState: WatchStateService(),
    );
    getIt
      ..registerSingleton(NavService())
      ..registerLazySingleton(HomeService.new)
      ..registerLazySingleton(ProviderCredits.new)
      ..registerLazySingleton(RequestsService.new)
      ..registerLazySingleton(ReportsService.new)
      ..registerLazySingleton(IndexingService.new)
      ..registerLazySingleton(LibrarySetup.new)
      ..registerLazySingleton(PhotosService.new)
      ..registerLazySingleton(LockedFolderService.new);
  });
  tearDown(getIt.reset);

  Future<GraphqlService> transport(MockClient http) async {
    tokens = TokenStore(client: http);
    await tokens.load();
    await tokens.signIn(account('Kid'));
    await tokens.signIn(account('Vera'));
    final graphql = GraphqlService(tokens, httpClient: http);
    addTearDown(graphql.reset);
    return graphql;
  }

  test(
    'a storage read cannot replace a sign-in that finished during it',
    () async {
      final storage = _GatedStorage();
      final tokens = TokenStore(storage: storage);
      final vera = account('Vera');
      await tokens.signIn(vera);
      final pending = tokens.reloadTokens();
      await tokens.signIn(vera.copyWith(access: 'signed-in-again'));
      storage.result.complete(
        jsonEncode({
          'active': 'Vera',
          'accounts': [vera.toJson()],
        }),
      );

      expect(await pending, isNull);
      expect(tokens.accessToken, 'signed-in-again');
    },
  );

  test('resume loads an expiry found by the headless sync', () async {
    await tokens.signIn(account('Vera'));
    final headless = TokenStore();
    await headless.load();
    await headless.end('Vera');

    await expectLater(tokens.refresh(), throwsA(isA<SessionExpired>()));
    expect(tokens.activeId.value, 'Vera');

    expect(await tokens.reloadTokens(), same(tokens.profile));
    expect(tokens.activeId.value, isNull);
    expect(tokens.account('Vera')?.needsSignIn, isTrue);
  });

  test(
    'a late auth refusal cannot retry after leaving and reselecting a profile',
    () async {
      final started = Completer<void>();
      final answer = Completer<http.Response>();
      final sent = <http.Request>[];
      final graphql = await transport(
        MockClient((request) async {
          sent.add(request);
          if (sent.length == 1) {
            started.complete();
            return answer.future;
          }
          return _refreshed();
        }),
      );
      final operation = graphql.run(
        GMarkPlayedReq(
          (b) => b
            ..context = profileRequest(tokens.profile)
            ..vars.id = 'film',
        ),
      );
      final refused = expectLater(operation, throwsA(isA<SessionExpired>()));
      await started.future;
      await tokens.activate('Kid');
      await tokens.activate('Vera');
      answer.complete(_authRefusal());
      await refused;

      expect(sent, hasLength(1));
      expect(tokens.active?.refresh, 'r-Vera');
    },
  );

  for (final reselect in ['activate', 'sign in']) {
    test('$reselect of the same profile cancels a pending retry', () async {
      final started = Completer<void>();
      final answer = Completer<http.Response>();
      final sent = <http.Request>[];
      final graphql = await transport(
        MockClient((request) async {
          sent.add(request);
          if (sent.length == 1) {
            started.complete();
            return answer.future;
          }
          return _refreshed();
        }),
      );
      final refused = expectLater(
        graphql.run(
          GMarkPlayedReq(
            (b) => b
              ..context = profileRequest(tokens.profile)
              ..vars.id = 'film',
          ),
        ),
        throwsA(isA<SessionExpired>()),
      );
      await started.future;
      if (reselect == 'activate') {
        await tokens.activate('Vera');
      } else {
        await tokens.signIn(account('Vera').copyWith(access: 'new-sign-in'));
      }
      answer.complete(_authRefusal());
      await refused;
      expect(sent, hasLength(1));
    });
  }

  test(
    'a refresh from an old origin cannot retry or replace the new credentials',
    () async {
      final refreshing = Completer<http.Request>();
      final answer = Completer<http.Response>();
      final sent = <http.Request>[];
      final graphql = await transport(
        MockClient((request) async {
          sent.add(request);
          if (request.body.contains('refreshSession')) {
            refreshing.complete(request);
            return answer.future;
          }
          return sent.length == 1 ? _authRefusal() : _played();
        }),
      );
      final operation = graphql.run(
        GMarkPlayedReq(
          (b) => b
            ..context = profileRequest(tokens.profile)
            ..vars.id = 'film',
        ),
      );
      final refused = expectLater(operation, throwsA(isA<SessionExpired>()));
      final refresh = await refreshing.future;
      expect(refresh.url.host, 'server');
      expect((jsonDecode(refresh.body) as Map)['variables'], {
        'token': 'r-Vera',
      });
      await tokens.setOrigin('http://other');
      answer.complete(_refreshed());
      await refused;

      expect(sent, hasLength(2));
      expect(tokens.active?.refresh, 'r-Vera');
    },
  );

  test('concurrent auth refusals share one refresh and both retry for that profile', () async {
    final refreshing = Completer<void>();
    final answer = Completer<http.Response>();
    final bothRefused = Completer<void>();
    final bearers = <String?>[];
    var refreshCount = 0;
    final graphql = await transport(
      MockClient((request) async {
        if (request.body.contains('refreshSession')) {
          if (++refreshCount == 1) refreshing.complete();
          return answer.future;
        }
        final bearer = request.headers['authorization'];
        bearers.add(bearer);
        if (bearer == 'Bearer new') return _played();
        if (bearers.length == 2) bothRefused.complete();
        return _authRefusal();
      }),
    );
    final context = profileRequest(tokens.profile);
    final operations = Future.wait([
      for (final id in ['one', 'two'])
        graphql.run(
          GMarkPlayedReq(
            (b) => b
              ..context = context
              ..vars.id = id,
          ),
        ),
    ]);
    await refreshing.future;
    await bothRefused.future;
    await pumpEventQueue();
    answer.complete(_refreshed());
    await operations;

    expect(refreshCount, 1);
    expect(bearers, ['Bearer a', 'Bearer a', 'Bearer new', 'Bearer new']);
    expect(tokens.account('Kid')?.refresh, 'r-Kid');
  });

  test(
    'with others here, it’s back to the tiles, saying whose ended',
    () async {
      await tokens.signIn(account('Kid'));
      await tokens.signIn(account('Vera'));

      await expectLater(tokens.refresh(), throwsA(isA<SessionExpired>()));
      await pumpEventQueue();

      expect(session.phase.value, AppPhase.profiles);
      expect(
        session.authError.value,
        'Vera’s session expired. Sign in again to continue.',
      );
      expect(tokens.account('Vera')?.needsSignIn, isTrue);
    },
  );

  test(
    'one person goes straight to signing in again, and can back out',
    () async {
      code = 'REFRESH_TOKEN_REUSED';
      await tokens.signIn(account('Vera'));

      await expectLater(tokens.refresh(), throwsA(isA<SessionExpired>()));
      await pumpEventQueue();

      expect(session.phase.value, AppPhase.auth);
      expect(session.signingInFor.value, 'Vera');
      expect(
        session.authError.value,
        'Vera was signed out because their session was used from somewhere '
        'else. Sign in again, and change the password if that wasn’t them.',
      );

      session.cancelAddProfile();
      expect(session.phase.value, AppPhase.profiles);
      expect(tokens.accounts.value.single.needsSignIn, isTrue);

      // Removing them is the deliberate act that takes someone off a device.
      await session.removeProfile('Vera');
      expect(tokens.accounts.value, isEmpty);
      expect(session.phase.value, AppPhase.auth);
      expect(session.signingInFor.value, isNull);
    },
  );
}
