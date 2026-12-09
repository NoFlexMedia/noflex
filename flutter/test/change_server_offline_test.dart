// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/app.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/downloads/download_models.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/features/music/offline/music_manifest.dart';
import 'package:noflex/features/home/home_service.dart';
import 'package:noflex/features/setup/library_setup.dart';
import 'package:noflex/features/photos/locked/locked_folder.dart';
import 'package:noflex/features/photos/photos_service.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/features/player/playback_service.dart';
import 'package:noflex/features/player/player_controller.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/indexing_service.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/network_service.dart';
import 'package:noflex/services/pip_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/toast_service.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:noflex/widgets/nf_button.dart';
import 'package:noflex/widgets/nf_state.dart';
import 'package:noflex/services/provider_credits.dart';
import 'package:noflex/features/discover/requests.dart';
import 'package:noflex/features/reports/reports.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

const _account = StoredAccount(
  userId: 'viewer',
  name: 'Viewer',
  access: 'a',
  refresh: 'r',
);

class _Downloads extends Fake implements DownloadsService {
  @override
  final music = signal(MusicManifest.empty);

  @override
  final items = signal([
    OfflineItem(
      accountId: _account.userId,
      work: const WorkSummary(
        id: 'film',
        kind: 'MOVIE',
        libraryId: 'movies',
        title: 'Offline film',
      ),
      partIndex: 0,
      origin: OfflineOrigin.manual,
      status: OfflineStatus.complete,
      sizeBytes: 1024,
      fileName: 'film.mp4',
      addedAt: DateTime(2026),
    ),
  ]);

  @override
  late final usedBytes = computed(
    () => items.value.fold(0, (total, item) => total + item.sizeBytes),
  );

  @override
  String? localPosterPath(OfflineItem item) => null;

  @override
  WorkSummary workOf(OfflineItem item) => item.work;

  @override
  Future<void> removeEveryone() async => items.value = [];
}

class _Network extends Fake implements NetworkService {}

class _Playback extends Fake implements PlaybackService {
  @override
  final player = signal<PlayerController?>(null);
  WorkSummary? played;

  @override
  Future<bool> playWork(
    WorkSummary work, {
    String? editionId,
    String? mediaFileId,
    int? audioStream,
    int? subtitleIndex,
    bool subtitleChosen = false,
    bool fromStart = false,
    int? positionMs,
    RoomRef? room,
  }) async {
    played = work;
    return true;
  }
}

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();

  late TokenStore tokens;
  late SessionService session;
  late _Downloads downloads;
  late _Playback playback;
  setUp(() async {
    FlutterSecureStorage.setMockInitialValues({});
    SharedPreferences.setMockInitialValues({'noflex.origin': 'http://server'});
    tokens = TokenStore();
    await tokens.load();
    await tokens.signIn(_account);
    downloads = _Downloads();
    playback = _Playback();
    session = SessionService(
      tokens: tokens,
      graphql: GraphqlService(tokens),
      identity: DeviceIdentity(tokens),
      decoders: DecoderProbeService(),
      watchState: WatchStateService(),
    );
    getIt
      ..registerSingleton(tokens)
      ..registerSingleton(session)
      ..registerSingleton<DownloadsService>(downloads)
      ..registerSingleton<NetworkService>(_Network())
      ..registerSingleton<PlaybackService>(playback)
      ..registerSingleton(PipService())
      ..registerSingleton(NavService())
      ..registerSingleton(ToastService())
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

  testWidgets('offline actions wrap; cancelling keeps the profile and film', (
    tester,
  ) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(320, 440);
    addTearDown(tester.view.resetDevicePixelRatio);
    addTearDown(tester.view.resetPhysicalSize);
    final dispatcher = tester.binding.platformDispatcher;
    dispatcher.textScaleFactorTestValue = 2;
    addTearDown(dispatcher.clearTextScaleFactorTestValue);
    session.phase.value = AppPhase.offline;
    await tester.pumpWidget(const NoFlexApp());

    final retry = find.text('Retry');
    final change = find.text('Change server');
    expect(
      tester.getTopLeft(change).dy,
      greaterThan(tester.getTopLeft(retry).dy),
    );
    expect(tester.takeException(), isNull);

    await tester.tap(change);
    await tester.pumpAndSettle();
    expect(
      find.text('This removes 1 download from this device.'),
      findsOneWidget,
    );
    final cancel = find.text('Cancel');
    await tester.ensureVisible(cancel);
    await tester.pumpAndSettle();
    await tester.tap(cancel);
    await tester.pumpAndSettle();

    expect(session.phase.value, AppPhase.offline);
    expect(tokens.activeId.value, _account.userId);
    expect(tokens.origin.value, 'http://server');
    expect(downloads.items.value, hasLength(1));
    final film = find.text('Offline film');
    await tester.scrollUntilVisible(film, 80);
    await tester.pumpAndSettle();
    await tester.tap(film);
    expect(playback.played, downloads.items.value.single.work);
  });

  testWidgets('offline profiles show one Change server action beside Retry', (
    tester,
  ) async {
    session.phase.value = AppPhase.profiles;
    session.reachable.value = false;
    await tester.pumpWidget(const NoFlexApp());

    final retry = find.text('Retry');
    final change = find.text('Change server');
    expect(retry, findsOneWidget);
    expect(change, findsOneWidget);
    expect(tester.getCenter(retry).dy, tester.getCenter(change).dy);
    expect(find.bySemanticsLabel(_account.name), findsOneWidget);
    expect(find.text('Add someone'), findsNothing);
  });

  testWidgets('a profile with no downloads still confirms changing server', (
    tester,
  ) async {
    downloads.items.value = [];
    session.phase.value = AppPhase.error;
    await tester.pumpWidget(const NoFlexApp());

    await tester.tap(find.text('Change server'));
    await tester.pumpAndSettle();
    expect(
      find.text('This signs you out on this device and removes any downloads.'),
      findsOneWidget,
    );
    await tester.tap(find.text('Cancel'));
    await tester.pumpAndSettle();

    expect(tokens.activeId.value, _account.userId);
    expect(tokens.origin.value, 'http://server');
  });

  testWidgets('only transport errors offer to change server on a pushed page', (
    tester,
  ) async {
    await tester.pumpWidget(const NoFlexApp());
    final message = signal('The server returned 403.');
    var retries = 0;
    unawaited(
      getIt<NavService>().pushFullWindow<void>(
        Scaffold(
          body: SignalBuilder(
            builder: (_) => NfState.error(
              title: 'Couldn’t load this page',
              message: message.value,
              retry: () => retries++,
            ),
          ),
        ),
      ),
    );
    await tester.pumpAndSettle();
    expect(find.text('Change server'), findsNothing);
    await tester.tap(find.text('Try again'));
    expect(retries, 1);

    message.value = const ServerUnreachable().message;
    await tester.pumpAndSettle();
    await tester.tap(find.text('Change server'));
    await tester.pumpAndSettle();
    await tester.tap(
      find.byWidgetPredicate(
        (widget) => widget is NfButton && widget.style == NfButtonStyle.danger,
      ),
    );
    await tester.pumpAndSettle();

    expect(find.text('Connect to your server'), findsOneWidget);
    expect(find.text('Couldn’t load this page'), findsNothing);
    expect(rootNavigatorKey.currentState!.canPop(), isFalse);
    expect(tokens.accounts.value, isEmpty);
    expect(downloads.items.value, isEmpty);
  });
}
