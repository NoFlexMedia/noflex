// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/detail/work_actions.dart';
import 'package:noflex/features/downloads/download_models.dart';
import 'package:noflex/features/downloads/downloads_screen.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/features/music/offline/music_manifest.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/device_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/network_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/toast_service.dart';
import 'package:noflex/widgets/nf_button.dart';
import 'package:signals_flutter/signals_flutter.dart';

const _series = WorkSummary(
  id: 'andor',
  kind: 'SERIES',
  libraryId: 'l',
  title: 'Andor',
);

const _followed = DownloadSeriesSubscription(
  seriesId: 'andor',
  title: 'Andor',
  episodeCount: 3,
  paused: false,
);

class _Downloads extends Fake implements DownloadsService {
  @override
  final music = signal(MusicManifest.empty);

  _Downloads(
    List<OfflineItem> kept, [
    List<DownloadSeriesSubscription> followed = const [],
  ]) : items = signal(kept),
       seriesSubscriptions = signal(followed);

  @override
  final FlutterSignal<List<OfflineItem>> items;

  @override
  final FlutterSignal<List<DownloadSeriesSubscription>> seriesSubscriptions;

  final saved = <(String, int, bool)>[];
  final stopped = <String>[];
  final kept = <OfflineItem>[];

  @override
  Future<void> saveSeriesSubscription(
    String seriesId, {
    required int episodeCount,
    bool paused = false,
  }) async {
    saved.add((seriesId, episodeCount, paused));
    seriesSubscriptions.value = [
      DownloadSeriesSubscription(
        seriesId: seriesId,
        title: _series.title,
        episodeCount: episodeCount,
        paused: paused,
      ),
    ];
  }

  @override
  Future<void> removeSeriesSubscription(String seriesId) async {
    stopped.add(seriesId);
    seriesSubscriptions.value = [];
  }

  @override
  Future<void> keepDownload(OfflineItem item) async {
    kept.add(item);
    items.value = [
      for (final copy in items.value)
        if (copy.work.id == item.work.id)
          copy.copyWith(origin: OfflineOrigin.manual)
        else
          copy,
    ];
  }

  @override
  late final FlutterComputed<int> usedBytes = computed(() => 0);

  @override
  List<OfflineItem> itemsFor(String workId) => [
    for (final item in items.value)
      if (item.work.id == workId) item,
  ];

  @override
  String? localPosterPath(OfflineItem item) => null;
}

class _Toasts extends ToastService {
  @override
  void show(
    String message, {
    ToastKind kind = ToastKind.info,
    String? actionLabel,
    void Function()? action,
  }) {}
}

class _Session extends Fake implements SessionService {
  @override
  final device = signal<GDeviceFields?>(null);
}

class _Network extends Fake implements NetworkService {
  @override
  final unmetered = signal(true);
}

OfflineItem _kept(String id, String kind) => OfflineItem(
  accountId: 'u',
  work: WorkSummary(id: 'work-$id', kind: kind, libraryId: 'l', title: id),
  partIndex: 0,
  origin: OfflineOrigin.manual,
  status: OfflineStatus.complete,
  sizeBytes: 1,
  fileName: '$id.bin',
  addedAt: DateTime(2026),
);

OfflineItem _episode(String id, OfflineStatus status) => OfflineItem(
  accountId: 'u',
  work: WorkSummary(id: id, kind: 'EPISODE', libraryId: 'l', title: id),
  partIndex: 0,
  origin: OfflineOrigin.subscription,
  subscriptionSeriesId: _series.id,
  status: status,
  sizeBytes: 100,
  fileName: '$id.mp4',
  addedAt: DateTime(2026),
);

void main() {
  setUp(() {
    getIt
      ..registerSingleton<SessionService>(_Session())
      ..registerSingleton<NetworkService>(_Network())
      ..registerSingleton<NavService>(NavService())
      ..registerSingleton<ToastService>(_Toasts());
  });
  tearDown(getIt.reset);

  Future<void> pump(WidgetTester tester, List<OfflineItem> kept) async {
    getIt.registerSingleton<DownloadsService>(_Downloads(kept));
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: DownloadsScreen(offline: true))),
    );
  }

  Future<void> pumpNarrow(
    WidgetTester tester,
    _Downloads downloads, {
    Widget child = const DownloadsScreen(),
  }) async {
    tester.view.devicePixelRatio = 1;
    tester.view.physicalSize = const Size(360, 740);
    addTearDown(tester.view.resetPhysicalSize);
    addTearDown(tester.view.resetDevicePixelRatio);
    getIt.registerSingleton<DownloadsService>(downloads);
    await tester.pumpWidget(
      MaterialApp(
        navigatorKey: rootNavigatorKey,
        home: Scaffold(body: child),
      ),
    );
  }

  Future<void> tap(WidgetTester tester, Finder finder) async {
    await tester.ensureVisible(finder);
    await tester.tap(finder);
    await tester.pumpAndSettle();
  }

  test('series downloads are only offered for home library series', () {
    getIt.registerSingleton<DownloadsService>(_Downloads([], [_followed]));
    expect(
      seriesDownloadLabel(_series, downloadsAllowed: false),
      'Manage series downloads',
    );
    final linked = _series.withServer(
      const ServerRef(
        id: 'linked',
        name: 'Linked',
        origin: 'https://example.test',
        apiKey: '',
      ),
    );
    expect(seriesDownloadLabel(linked, downloadsAllowed: true), isNull);
    final episode = _episode('Kassa', OfflineStatus.queued).work;
    expect(seriesDownloadLabel(episode, downloadsAllowed: true), isNull);
  });

  testWidgets('series setup defaults to three and limits the count to 1–20', (
    tester,
  ) async {
    final downloads = _Downloads([]);
    await pumpNarrow(
      tester,
      downloads,
      child: Center(
        child: NfButton(
          label: 'Set up',
          onPressed: () => openSeriesDownloadsFor(_series),
        ),
      ),
    );
    final open = find.text('Set up');
    await tap(tester, open);
    expect(find.text('3'), findsOneWidget);
    await tap(tester, find.text('Turn on'));
    expect(downloads.saved.single, ('andor', 3, false));

    await tap(tester, open);
    final fewer = find.byTooltip('Fewer episodes');
    final more = find.byTooltip('More episodes');
    await tap(tester, fewer);
    await tap(tester, fewer);
    expect(find.text('1'), findsOneWidget);
    expect(
      tester
          .widget<NfIconButton>(
            find.ancestor(of: fewer, matching: find.byType(NfIconButton)),
          )
          .onPressed,
      isNull,
    );
    for (var count = 1; count < 20; count++) {
      await tap(tester, more);
    }
    expect(find.text('20'), findsOneWidget);
    expect(
      tester
          .widget<NfIconButton>(
            find.ancestor(of: more, matching: find.byType(NfIconButton)),
          )
          .onPressed,
      isNull,
    );
    await tap(tester, find.text('Save changes'));
    expect(downloads.saved.last, ('andor', 20, false));
  });

  testWidgets('a followed series with no files remains adjustable', (
    tester,
  ) async {
    final downloads = _Downloads([], [_followed]);
    await pumpNarrow(tester, downloads);
    expect(find.text('Followed series'), findsOneWidget);
    expect(
      find.textContaining('No automatic episodes queued or downloaded'),
      findsOneWidget,
    );
    expect(find.text('Ready to watch'), findsNothing);
    expect(find.text('In progress'), findsNothing);
    await tap(tester, find.text('Andor'));
    await tap(tester, find.byTooltip('More episodes'));
    await tap(tester, find.byType(SwitchListTile));
    await tap(tester, find.text('Save changes'));
    expect(downloads.saved.single, ('andor', 4, true));
    expect(
      find.textContaining('Next 4 unwatched episodes · Paused'),
      findsOneWidget,
    );

    await tap(tester, find.text('Andor'));
    await tap(tester, find.byType(SwitchListTile));
    await tap(tester, find.text('Save changes'));
    expect(downloads.saved.last, ('andor', 4, false));
    expect(find.textContaining(' · Paused'), findsNothing);
  });

  testWidgets('stopping a series asks before changing it', (tester) async {
    final downloads = _Downloads([], [_followed]);
    await pumpNarrow(tester, downloads);
    await tap(tester, find.text('Andor'));
    final stop = find.text('Stop following…');
    await tap(tester, stop);
    expect(find.textContaining('automatic copies sooner'), findsOneWidget);
    await tap(tester, find.text('Cancel'));
    expect(downloads.stopped, isEmpty);
    await tap(tester, stop);
    await tap(tester, find.text('Stop following'));
    expect(downloads.stopped.single, 'andor');
    expect(find.text('Followed series'), findsNothing);
  });

  testWidgets('queued and ready episodes reflect actual files; keep is local', (
    tester,
  ) async {
    final ready = _episode('Kassa', OfflineStatus.complete);
    final downloads = _Downloads(
      [
        ready,
        _episode('That Would Be Me', OfflineStatus.queued),
        _kept('Heat', 'MOVIE'),
      ],
      [_followed],
    );
    await pumpNarrow(tester, downloads);
    expect(find.textContaining('1 ready · 1 queued'), findsOneWidget);
    expect(find.text('Ready to watch'), findsOneWidget);
    final options = find.byTooltip('Automatic download options');
    await tap(tester, options);
    await tap(tester, find.text('Keep on this device'));
    expect(downloads.kept.single, ready);
    expect(find.textContaining('1 ready · 1 queued'), findsNothing);
    expect(find.textContaining('1 queued'), findsOneWidget);
    expect(find.text('Kassa'), findsOneWidget);
    expect(options, findsNothing);
  });

  testWidgets('a downloaded book is ready to read, not to watch', (
    tester,
  ) async {
    await pump(tester, [_kept('Dune', 'BOOK')]);
    expect(find.text('Ready to read'), findsOneWidget);
    expect(find.text('Ready to watch'), findsNothing);
  });

  testWidgets('each kind of download is listed under its own words', (
    tester,
  ) async {
    await pump(tester, [
      _kept('Heat', 'MOVIE'),
      _kept('Dune', 'BOOK'),
      _kept('Project Hail Mary', 'AUDIO_BOOK'),
    ]);
    final headings = [
      for (final words in [
        'Ready to watch',
        'Ready to read',
        'Ready to listen',
      ])
        tester.getTopLeft(find.text(words)).dy,
    ];
    expect(headings, orderedEquals([...headings]..sort()));
    // Each under its heading, before the next one starts.
    for (final (title, heading) in [
      ('Heat', 0),
      ('Dune', 1),
      ('Project Hail Mary', 2),
    ]) {
      final y = tester.getTopLeft(find.text(title)).dy;
      expect(y, greaterThan(headings[heading]));
      if (heading < 2) expect(y, lessThan(headings[heading + 1]));
    }
  });
}
