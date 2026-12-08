// SPDX-License-Identifier: AGPL-3.0-only

import 'package:ferry_exec/ferry_exec.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_secure_storage/flutter_secure_storage.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/detail/work_menu.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/features/reports/reports.dart';
import 'package:noflex/graphql/queries/__generated__/work_crumb.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/work_crumb.req.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// Answers a card's crumb with where it sits, as the server would; anything
/// else is out of reach.
class _Graphql extends GraphqlService {
  _Graphql(super.tokens);

  final places = <String, ({String kind, String parent, String series})>{};

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    if (request case GWorkCrumbReq(:final vars)) {
      final id = vars.id;
      final place = places[id]!;
      return GWorkCrumbData.fromJson({
        '__typename': 'Query',
        'work': {
          '__typename': 'Work',
          'id': id,
          'kind': place.kind,
          'parentId': place.parent,
          'seriesId': place.series,
          'libraryId': 'l',
          'title': id,
          'externalIds': <Object>[],
          'images': <Object>[],
        },
      }) as TData;
    }
    throw Exception('offline');
  }
}

void main() {
  late _Graphql graphql;

  setUp(() {
    FlutterSecureStorage.setMockInitialValues({});
    SharedPreferences.setMockInitialValues({});
    final tokens = TokenStore();
    graphql = _Graphql(tokens);
    getIt
      ..registerSingleton(tokens)
      ..registerSingleton<GraphqlService>(graphql)
      ..registerSingleton(NavService())
      ..registerSingleton(WatchStateService())
      ..registerSingleton(DownloadsService())
      ..registerLazySingleton(ReportsService.new)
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

  Future<List<String>> goTos(WidgetTester tester, WorkSummary work) async {
    await tester.pumpWidget(
      MaterialApp(navigatorKey: rootNavigatorKey, home: const SizedBox()),
    );
    openWorkMenu(work).ignore();
    await tester.pumpAndSettle();
    expect(find.text('Go to title'), findsOneWidget);
    final shown = [
      for (final label in ['Go to season', 'Go to show'])
        if (find.text(label).evaluate().isNotEmpty) label,
    ];
    rootNavigatorKey.currentState!.pop();
    await tester.pumpAndSettle();
    return shown;
  }

  testWidgets('an episode in a season goes to it and to its show', (
    tester,
  ) async {
    graphql.places['e'] = (kind: 'EPISODE', parent: 's1', series: 'show');
    const card = WorkSummary(
      id: 'e',
      kind: 'EPISODE',
      parentId: 's1',
      libraryId: 'l',
      title: 'e',
    );
    expect(await goTos(tester, card), ['Go to season', 'Go to show']);
  });

  testWidgets('an episode filed under its show has no season to go to', (
    tester,
  ) async {
    graphql.places['e'] = (kind: 'EPISODE', parent: 'show', series: 'show');
    const card = WorkSummary(
      id: 'e',
      kind: 'EPISODE',
      parentId: 'show',
      libraryId: 'l',
      title: 'e',
    );
    expect(await goTos(tester, card), ['Go to show']);
  });

  testWidgets('a season goes only to its show', (tester) async {
    const season = WorkSummary(
      id: 's1',
      kind: 'SEASON',
      parentId: 'show',
      seriesId: 'show',
      libraryId: 'l',
      title: 'Season 1',
    );
    expect(await goTos(tester, season), ['Go to show']);
  });

  testWidgets('a movie goes nowhere above itself', (tester) async {
    const movie = WorkSummary(
      id: 'm',
      kind: 'MOVIE',
      libraryId: 'l',
      title: 'm',
    );
    expect(await goTos(tester, movie), isEmpty);
  });
}
