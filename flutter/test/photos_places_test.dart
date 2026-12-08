// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' places: beside the sidebar they open in place, each asking the
// server for its own; without it, a switch goes to the Collections hub.

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/photos/photo_models.dart';
import 'package:noflex/features/photos/photos_places.dart';
import 'package:noflex/features/photos/photos_service.dart';
import 'package:noflex/features/photos/scoped_timeline.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/tokens.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// A server with nothing in any scope, noting which it was asked about.
class EmptyTimelineApi implements TimelineApi {
  final asked = <PhotoScope>[];

  @override
  Future<List<(String, int)>> months(PhotoScope scope) async {
    asked.add(scope);
    return const [];
  }

  @override
  Future<List<RemotePhoto>> month(PhotoScope scope, String month) async =>
      const [];
}

/// Long enough for a page to read its scope and fade in. Not
/// `pumpAndSettle`: a page still loading sweeps its skeleton for ever.
Future<void> settle(WidgetTester tester) async {
  for (var i = 0; i < 5; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

void main() {
  late EmptyTimelineApi api;

  setUp(() async {
    SharedPreferences.setMockInitialValues({'noflex.origin': 'http://server'});
    final server = MockClient((_) async => http.Response('{}', 500));
    final tokens = TokenStore(client: server);
    await tokens.load();
    api = EmptyTimelineApi();
    getIt
      ..registerSingleton(GraphqlService(tokens, httpClient: server))
      ..registerSingleton(NavService())
      ..registerSingleton<TimelineApi>(api)
      ..registerLazySingleton(PhotosService.new);
  });
  tearDown(getIt.reset);

  Future<void> show(WidgetTester tester, Size size) async {
    tester.view
      ..physicalSize = size
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(body: PhotosHome(timeline: Text('the timeline'))),
      ),
    );
  }

  testWidgets('beside the sidebar, places open in place, each read as '
      'itself', (tester) async {
    await show(tester, const Size(1280, 900));
    expect(find.text('the timeline'), findsOneWidget);
    // The sidebar lists them, so there's no switch over the page.
    expect(find.text('Collections'), findsNothing);

    getIt<PhotosService>().place.value = PhotosPlace.favorites;
    await settle(tester);
    expect(api.asked.last, PhotoScope.favorites);
    expect(find.text('No favorites yet'), findsOneWidget);
    expect(find.text('the timeline'), findsNothing);
    // Its bar has Photos' own actions, and no way back from a place.
    expect(find.byTooltip('Photos settings'), findsOneWidget);
    expect(find.byTooltip('Search your photos'), findsOneWidget);
    expect(find.byType(BackButton), findsNothing);

    getIt<PhotosService>().place.value = PhotosPlace.trash;
    await settle(tester);
    expect(api.asked.last, PhotoScope.trash);
    expect(find.text('The trash is empty'), findsOneWidget);
  });

  testWidgets('with the sidebar collapsed, Photos switches to Collections', (
    tester,
  ) async {
    getIt<NavService>().sidebarCollapsed.value = true;
    await show(tester, const Size(1280, 900));
    expect(find.text('Collections'), findsOneWidget);
  });

  testWidgets('a phone has Photos and Collections, which leads to the rest', (
    tester,
  ) async {
    await show(tester, const Size(400, 860));
    expect(find.text('Favorites'), findsNothing);
    await tester.tap(find.text('Collections'));
    await settle(tester);
    expect(find.text('the timeline'), findsNothing);
    for (final place in [
      'People & pets',
      'Places',
      'Albums',
      'Favorites',
      'Sharing',
      'UTILITIES',
      'Archive',
      'Locked Folder',
      'Trash',
      'Duplicates',
    ]) {
      await tester.scrollUntilVisible(find.text(place), 80);
      expect(find.text(place), findsOneWidget);
    }
    // No search box of its own: Search is the app's.
    expect(find.byType(TextField), findsNothing);
    await tester.tap(find.text('Photos').first);
    await settle(tester);
    expect(find.text('the timeline'), findsOneWidget);
  });
}
