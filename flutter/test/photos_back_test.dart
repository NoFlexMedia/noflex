// SPDX-License-Identifier: AGPL-3.0-only

import 'package:ferry_exec/ferry_exec.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/photos/photo_actions.dart';
import 'package:noflex/features/photos/photo_models.dart';
import 'package:noflex/features/photos/photo_viewer.dart';
import 'package:noflex/features/photos/photos_service.dart';
import 'package:noflex/features/photos/scope_view.dart';
import 'package:noflex/features/photos/scoped_timeline.dart';
import 'package:noflex/features/photos/viewer_info.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/features/shell/app_shell.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:signals_flutter/signals_flutter.dart';

import 'photo_scope_test.dart' show FakeTimelineApi;

class _Offline extends GraphqlService {
  _Offline(super.tokens);

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async => throw const ServerUnreachable();
}

void main() {
  const month = '2026-07';
  final clip = RemotePhoto(
    workId: 'clip',
    takenAt: DateTime.utc(2026, 7, 3, 12),
    takenMonth: month,
    isVideo: true,
  );

  setUp(() {
    final tokens = TokenStore();
    final graphql = _Offline(tokens);
    getIt
      ..registerSingleton<GraphqlService>(graphql)
      ..registerSingleton(NavService()..tab.value = ShellTab.photos)
      ..registerSingleton<TimelineApi>(
        FakeTimelineApi({
          month: [clip],
        }),
      )
      ..registerLazySingleton(PhotosService.new, dispose: (it) => it.dispose())
      ..registerSingleton(
        SessionService(
          tokens: tokens,
          graphql: graphql,
          identity: DeviceIdentity(tokens),
          decoders: DecoderProbeService(),
          watchState: WatchStateService(),
        ),
      );
  });
  tearDown(getIt.reset);

  Future<void> show(
    WidgetTester tester, {
    Widget tabRoot = const Scaffold(body: Text('Photos')),
  }) => tester.pumpWidget(
    MaterialApp(
      navigatorKey: rootNavigatorKey,
      home: ShellContent(tabRoot: tabRoot),
    ),
  );

  Future<void> back(WidgetTester tester) async {
    await tester.binding.handlePopRoute();
    await tester.pumpAndSettle();
  }

  Future<void> pickForAlbum(WidgetTester tester) async {
    await getIt<PhotosService>().main.refresh();
    await show(tester);
    pushPhotosPage(
      const AddToAlbumPage(
        album: AlbumSummary(
          id: 'album',
          title: 'Summer',
          itemCount: 0,
          memberCount: 1,
          access: GAlbumAccess.OWNER,
        ),
      ),
    ).ignore();
    await tester.pumpAndSettle();
    await tester.tap(find.byKey(ValueKey(clip.key)));
    await tester.pumpAndSettle();
    expect(find.text('Add 1'), findsOneWidget);
  }

  testWidgets('Back clears the album picker before leaving it', (tester) async {
    await pickForAlbum(tester);

    await back(tester);
    expect(find.text('Add to Summer'), findsOneWidget);
    expect(find.text('Add 1'), findsNothing);
    expect(find.text('Add'), findsOneWidget);

    await back(tester);
    expect(find.byType(AddToAlbumPage), findsNothing);
    expect(find.text('Photos'), findsOneWidget);
  });

  testWidgets('iOS edge swipe still leaves the album picker', (tester) async {
    await pickForAlbum(tester);

    await tester.dragFrom(const Offset(1, 300), const Offset(600, 0));
    await tester.pumpAndSettle();
    expect(find.byType(AddToAlbumPage), findsNothing);
    expect(find.text('Photos'), findsOneWidget);
  }, variant: TargetPlatformVariant.only(TargetPlatform.iOS));

  testWidgets('Back clears selection only in the visible tab', (tester) async {
    final nav = getIt<NavService>();
    final source = getIt<PhotosService>().main;
    await source.refresh();

    ScopeView scope(ScopeKind kind) {
      final controller = ScopeController(source: source, kind: kind);
      addTearDown(controller.dispose);
      return ScopeView(
        controller: controller,
        header: const SizedBox.shrink(),
        headerExtent: 0,
      );
    }

    final photos = scope(ScopeKind.timeline);
    final search = scope(ScopeKind.found);
    await show(
      tester,
      tabRoot: Scaffold(
        body: SignalBuilder(
          builder: (_) => IndexedStack(
            index: switch (nav.tab.value) {
              ShellTab.photos => 0,
              ShellTab.search => 1,
              _ => 2,
            },
            children: [photos, search, const Text('Home')],
          ),
        ),
      ),
    );

    Future<void> pick() async {
      await tester.pumpAndSettle();
      await tester.longPress(find.byKey(ValueKey(clip.key)));
      await tester.pumpAndSettle();
      expect(find.text('1 selected'), findsOneWidget);
    }

    await pick();
    nav.tab.value = ShellTab.search;
    await pick();

    await back(tester);
    expect(nav.tab.value, ShellTab.search);
    expect(find.text('1 selected'), findsNothing);

    await back(tester);
    expect(nav.tab.value, ShellTab.home);

    nav.tab.value = ShellTab.photos;
    await tester.pumpAndSettle();
    expect(find.text('1 selected'), findsOneWidget);
    await back(tester);
    expect(find.text('1 selected'), findsNothing);
    expect(nav.tab.value, ShellTab.photos);
  });

  testWidgets('Back closes the inline details before leaving the viewer', (
    tester,
  ) async {
    tester.view
      ..physicalSize = const Size(1200, 800)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await show(tester);
    final items = signal<List<PhotoItem>>([clip]);

    Future<void> openDetails() async {
      await tester.tap(find.byTooltip('Details'));
      await tester.pumpAndSettle();
      expect(find.byType(PhotoInfo), findsOneWidget);
    }

    openPhotoViewer(items, clip);
    await tester.pumpAndSettle();
    await openDetails();
    await back(tester);
    expect(find.byType(PhotoViewer), findsOneWidget);
    expect(find.byType(PhotoInfo), findsNothing);

    await back(tester);
    expect(find.byType(PhotoViewer), findsNothing);
    expect(find.text('Photos'), findsOneWidget);

    openPhotoViewer(items, clip);
    await tester.pumpAndSettle();
    await openDetails();
    await tester.tap(find.byTooltip('Back'));
    await tester.pumpAndSettle();
    expect(find.byType(PhotoViewer), findsNothing);
  });
}
