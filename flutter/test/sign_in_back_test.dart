// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/auth/connect_screen.dart';
import 'package:noflex/graphql/queries/__generated__/create_device_code.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/create_device_code.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/poll_device_code.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/poll_device_code.req.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/theme.dart';
import 'package:signals_flutter/signals_flutter.dart';

class _Identity extends Fake implements DeviceIdentity {
  @override
  final name = 'Test phone';
  @override
  final clientName = 'NoFlex for Android';
}

class _Session extends Fake implements SessionService {
  @override
  final phase = signal(AppPhase.auth);
  @override
  final serverName = signal<String?>('Test server');
  @override
  final signingInFor = signal<String?>(null);
  @override
  final authError = signal('');

  final approvals = <String>[];
  final entering = Completer<void>();

  @override
  Future<void> signIn({
    required String userId,
    required String name,
    required String access,
    required String refresh,
    bool hasPin = false,
  }) {
    approvals.add(userId);
    return entering.future;
  }
}

class _Graphql extends Fake implements GraphqlService {
  final creates = <Completer<GCreateDeviceCodeData>>[];
  final polls = <(String, Completer<GPollDeviceCodeData>)>[];

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    final Object operation = request;
    if (operation is GCreateDeviceCodeReq) {
      final reply = Completer<GCreateDeviceCodeData>();
      creates.add(reply);
      return await reply.future as TData;
    }
    if (operation is GPollDeviceCodeReq) {
      final reply = Completer<GPollDeviceCodeData>();
      polls.add((operation.vars.code, reply));
      return await reply.future as TData;
    }
    throw StateError('Unexpected request: $request');
  }
}

GCreateDeviceCodeData _created(String code) => GCreateDeviceCodeData(
  (b) => b.createDeviceCode
    ..code = code
    ..expiresAt = DateTime.utc(2026, 7, 1),
);

GPollDeviceCodeData _approved() => GPollDeviceCodeData((b) {
  b.pollDeviceCode
    ..token = 'access'
    ..refreshToken = 'refresh';
  b.pollDeviceCode.user
    ..id = 'viewer'
    ..name = 'Viewer'
    ..hasPin = false;
});

const _pollInterval = Duration(seconds: 3);

Future<void> _pumpSignIn(WidgetTester tester) => tester.pumpWidget(
  MaterialApp(theme: buildNoFlexTheme(), home: const SignInScreen()),
);

Future<void> _startCode(WidgetTester tester) async {
  await tester.tap(find.text('Sign in with a code'));
  await tester.pump();
}

Future<void> _systemBack(WidgetTester tester) async {
  await tester.binding.handlePopRoute();
  await tester.pump();
}

Future<void> _swipeBack(WidgetTester tester) async {
  Future<void> send(String method, [Object? args]) =>
      tester.binding.defaultBinaryMessenger.handlePlatformMessage(
        'flutter/backgesture',
        const StandardMethodCodec().encodeMethodCall(MethodCall(method, args)),
        (_) {},
      );
  await send('startBackGesture', {
    'touchOffset': [0.0, 300.0],
    'progress': 0.0,
    'swipeEdge': 0,
  });
  await tester.pump();
  await send('commitBackGesture');
  await tester.pump();
}

void main() {
  late _Graphql graphql;
  late _Session session;
  late int exits;
  setUp(() {
    graphql = _Graphql();
    session = _Session();
    exits = 0;
    getIt
      ..registerSingleton(TokenStore())
      ..registerSingleton<GraphqlService>(graphql)
      ..registerSingleton<DeviceIdentity>(_Identity())
      ..registerSingleton<SessionService>(session);
  });
  tearDown(getIt.reset);

  void recordExits(WidgetTester tester) {
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'SystemNavigator.pop') exits++;
        return null;
      },
    );
  }

  testWidgets('swiping back closes the invite form before leaving the root', (
    tester,
  ) async {
    recordExits(tester);
    await _pumpSignIn(tester);
    await tester.tap(find.text('I have an invite'));
    await tester.pump();
    expect(find.text('Accept your invite'), findsOneWidget);

    await _swipeBack(tester);
    expect(exits, 0);
    expect(find.text('Accept your invite'), findsNothing);
    expect(find.text('I have an invite'), findsOneWidget);

    await _systemBack(tester);
    expect(exits, 1);
  }, variant: TargetPlatformVariant.only(TargetPlatform.android));

  testWidgets('abandoning a pending create does not start a stale poll', (
    tester,
  ) async {
    recordExits(tester);
    await _pumpSignIn(tester);
    await _startCode(tester);
    expect(graphql.creates, hasLength(1));
    expect(find.byType(CircularProgressIndicator), findsOneWidget);

    await _systemBack(tester);
    expect(exits, 0);
    expect(find.text('Approve this device'), findsNothing);
    expect(find.byType(CircularProgressIndicator), findsNothing);
    await _startCode(tester);
    expect(graphql.creates, hasLength(2));

    graphql.creates.first.complete(_created('FIRST1'));
    await tester.pump();
    await tester.pump(_pollInterval);
    expect(find.text('FIRST1'), findsNothing);
    expect(graphql.polls, isEmpty);

    graphql.creates.last.complete(_created('SECOND'));
    await tester.pump();
    expect(find.text('SECOND'), findsOneWidget);
    await tester.pump(_pollInterval);
    expect(graphql.polls.single.$1, 'SECOND');
    graphql.polls.single.$2.complete(GPollDeviceCodeData());
    await tester.pump();
    await _systemBack(tester);
    await tester.pump(_pollInterval);
    expect(graphql.polls, hasLength(1));
  });

  for (final systemBack in [true, false]) {
    final back = systemBack ? 'system back' : 'Back to sign in';
    testWidgets('$back abandons the previous code even with a poll in flight', (
      tester,
    ) async {
      await _pumpSignIn(tester);
      await _startCode(tester);
      graphql.creates.single.complete(_created('FIRST1'));
      await tester.pump();
      await tester.pump(_pollInterval);
      expect(graphql.polls.single.$1, 'FIRST1');

      if (systemBack) {
        await _systemBack(tester);
      } else {
        await tester.tap(find.text('Back to sign in'));
        await tester.pump();
      }
      expect(find.text('Approve this device'), findsNothing);
      await _startCode(tester);
      expect(find.text('FIRST1'), findsNothing);
      graphql.creates.last.complete(_created('SECOND'));
      await tester.pump();

      final oldPoll = graphql.polls.single.$2;
      if (systemBack) {
        oldPoll.complete(_approved());
      } else {
        oldPoll.completeError(const ApiError('The old code expired.'));
      }
      await tester.pump();
      expect(session.approvals, isEmpty);
      expect(find.text('The old code expired.'), findsNothing);
      expect(find.text('SECOND'), findsOneWidget);
      await tester.pump(_pollInterval);
      expect(graphql.polls.last.$1, 'SECOND');
    });
  }

  testWidgets('polls do not overlap and retry after a connection blip', (
    tester,
  ) async {
    await _pumpSignIn(tester);
    await _startCode(tester);
    graphql.creates.single.complete(_created('FIRST1'));
    await tester.pump();
    await tester.pump(_pollInterval);
    await tester.pump(_pollInterval);
    expect(graphql.polls, hasLength(1));

    graphql.polls.single.$2.completeError(const ServerUnreachable());
    await tester.pump();
    await tester.pump(_pollInterval);
    expect(graphql.polls, hasLength(2));
    graphql.polls.last.$2.complete(_approved());
    await tester.pump();
    expect(session.approvals, ['viewer']);
    await _systemBack(tester);
    expect(find.text('Approve this device'), findsOneWidget);
    await tester.pump(_pollInterval);
    expect(graphql.polls, hasLength(2));
    session.entering.complete();
    await tester.pump();
  });

  testWidgets('approval after the sign-in screen is disposed is ignored', (
    tester,
  ) async {
    await _pumpSignIn(tester);
    await _startCode(tester);
    graphql.creates.single.complete(_created('FIRST1'));
    await tester.pump();
    await tester.pump(_pollInterval);
    await tester.pumpWidget(const SizedBox.shrink());
    graphql.polls.single.$2.complete(_approved());
    await tester.pump(_pollInterval);
    expect(session.approvals, isEmpty);
    expect(graphql.polls, hasLength(1));
  });
}
