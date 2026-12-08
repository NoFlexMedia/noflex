// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/downloads/download_models.dart';
import 'package:noflex/features/downloads/downloads_screen.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/device_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/network_service.dart';
import 'package:noflex/services/session.dart';
import 'package:signals_flutter/signals_flutter.dart';

class _Downloads extends Fake implements DownloadsService {
  _Downloads(List<OfflineItem> kept) : items = signal(kept);

  @override
  final FlutterSignal<List<OfflineItem>> items;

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

void main() {
  setUp(() {
    getIt
      ..registerSingleton<SessionService>(_Session())
      ..registerSingleton<NetworkService>(_Network());
  });
  tearDown(getIt.reset);

  Future<void> pump(WidgetTester tester, List<OfflineItem> kept) async {
    getIt.registerSingleton<DownloadsService>(_Downloads(kept));
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: DownloadsScreen(offline: true))),
    );
  }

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
