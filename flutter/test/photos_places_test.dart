// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' places: the strip moves between scopes once there's room, each
// asking the server for its own; a phone has Photos and Library instead.

import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/photos/photo_models.dart';
import 'package:noflex/features/photos/photos_places.dart';
import 'package:noflex/features/photos/photos_service.dart';
import 'package:noflex/features/photos/scoped_timeline.dart';
import 'package:noflex/services/graphql.dart';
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
    api = EmptyTimelineApi();
    getIt
      ..registerSingleton(GraphqlService(tokens, httpClient: server))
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

  testWidgets('the strip moves between scopes, each read as itself', (
    tester,
  ) async {
    await show(tester, const Size(1280, 900));
    expect(find.text('the timeline'), findsOneWidget);
    for (final place in [
      'People & pets',
      'Places',
      'Duplicates',
      'Albums',
      'Sharing',
      'Favorites',
      'Archive',
      'Trash',
      'Locked Folder',
    ]) {
      expect(find.text(place), findsOneWidget);
    }

    await tester.tap(find.text('Favorites'));
    await settle(tester);
    expect(getIt<PhotosService>().place.value, PhotosPlace.favorites);
    expect(api.asked.last, PhotoScope.favorites);
    expect(find.text('No favorites yet'), findsOneWidget);
    expect(find.text('the timeline'), findsNothing);

    // The strip scrolls beside the search box.
    await tester.ensureVisible(find.text('Trash'));
    await tester.tap(find.text('Trash'));
    await settle(tester);
    expect(api.asked.last, PhotoScope.trash);
    expect(find.text('The trash is empty'), findsOneWidget);
    expect(find.text('No favorites yet'), findsNothing);

    await tester.ensureVisible(find.text('Photos'));
    await tester.tap(find.text('Photos'));
    await settle(tester);
    expect(find.text('the timeline'), findsOneWidget);
  });

  testWidgets('a phone has Photos and Library, which leads to the rest', (
    tester,
  ) async {
    await show(tester, const Size(400, 860));
    expect(find.text('Favorites'), findsNothing);
    await tester.tap(find.text('Library'));
    await settle(tester);
    expect(find.text('the timeline'), findsNothing);
    for (final place in ['Albums', 'Favorites', 'Trash', 'Locked Folder']) {
      expect(find.text(place), findsOneWidget);
    }
    await tester.tap(find.text('Photos'));
    await settle(tester);
    expect(find.text('the timeline'), findsOneWidget);
  });
}
