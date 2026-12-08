// SPDX-License-Identifier: AGPL-3.0-only

import 'package:ferry_exec/ferry_exec.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/onboarding/library_setup.dart';
import 'package:noflex/features/onboarding/onboarding_screen.dart';
import 'package:noflex/graphql/queries/__generated__/directory_listing.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/directory_listing.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/folder_places.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/folder_places.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/storage_settings.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/storage_settings.req.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/tokens.dart';

class _Graphql extends GraphqlService {
  _Graphql(super.tokens);

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async => switch (request) {
    GFolderPlacesReq() => GFolderPlacesData() as TData,
    GDirectoryListingReq() => GDirectoryListingData(
      (b) => b.directoryListing
        ..path = '/media'
        ..parent = '/'
        ..truncated = false,
    ) as TData,
    GStorageSettingsReq() => GStorageSettingsData(
      (b) => b.storageSettings
        ..configFile = '/config.toml'
        ..configWritable = true
        ..restartRequired = false,
    ) as TData,
    _ => throw UnsupportedError('Unexpected request: $request'),
  };
}

Future<void> _tap(WidgetTester tester, String label) async {
  final button = find.text(label);
  await tester.ensureVisible(button);
  await tester.tap(button);
  await tester.pumpAndSettle();
}

Future<void> _back(WidgetTester tester) async {
  await tester.binding.handlePopRoute();
  await tester.pumpAndSettle();
}

void main() {
  setUp(() {
    getIt
      ..registerSingleton<GraphqlService>(_Graphql(TokenStore()))
      ..registerSingleton(LibrarySetup(), dispose: (setup) => setup.dispose())
      ..registerSingleton(NavService());
  });
  tearDown(getIt.reset);

  testWidgets('system back returns to intro from first-run storage and kind', (
    tester,
  ) async {
    var done = false;
    await tester.pumpWidget(
      MaterialApp(home: OnboardingScreen(onDone: () => done = true)),
    );

    await _tap(tester, 'Advanced: choose where NoFlex keeps its data');
    expect(find.text('Where NoFlex keeps its data'), findsOneWidget);
    await _back(tester);
    expect(find.text('Let’s bring in your media.'), findsOneWidget);

    await _tap(tester, 'Add a library');
    expect(find.text('What’s in this library?'), findsOneWidget);
    await _back(tester);
    expect(find.text('Let’s bring in your media.'), findsOneWidget);
    expect(done, isFalse);
  });

  testWidgets('system back steps through add-later before closing its route', (
    tester,
  ) async {
    await tester.pumpWidget(
      MaterialApp(navigatorKey: rootNavigatorKey, home: const Text('Settings')),
    );
    openOnboarding().ignore();
    await tester.pumpAndSettle();

    await _tap(tester, 'Movies');
    await _tap(tester, 'Use “media”');
    await _tap(tester, 'Continue');
    expect(find.text('Name your library'), findsOneWidget);
    await tester.enterText(find.byType(EditableText), 'Cinema');

    await _back(tester);
    expect(find.text('Where is it on the server?'), findsOneWidget);
    expect(find.text('ADDED FOLDER'), findsOneWidget);
    await _tap(tester, 'Continue');
    expect(find.text('Cinema'), findsOneWidget);
    await _back(tester);
    await _back(tester);
    expect(find.text('What’s in this library?'), findsOneWidget);
    await _back(tester);
    expect(find.text('Settings'), findsOneWidget);

    openOnboarding().ignore();
    await tester.pumpAndSettle();
    await _tap(tester, 'Movies');
    await tester.tap(find.byTooltip('Close'));
    await tester.pumpAndSettle();
    expect(find.text('Settings'), findsOneWidget);
  });
}
