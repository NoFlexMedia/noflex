// SPDX-License-Identifier: AGPL-3.0-only
//
// Search looks in Photos when it's entered from Photos, and through
// everything otherwise.

import 'dart:async';
import 'dart:convert';

import 'package:ferry_exec/ferry_exec.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/discover/requests.dart';
import 'package:noflex/features/photos/photos_service.dart';
import 'package:noflex/features/player/decoder_probe.dart';
import 'package:noflex/features/player/playback_service.dart';
import 'package:noflex/features/search/search_screen.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/__generated__/discover_search.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/discover_search.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/photo_search.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/photo_search.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/search.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/search.req.gql.dart';
import 'package:noflex/graphql/queries/__generated__/server_libraries.data.gql.dart';
import 'package:noflex/graphql/queries/__generated__/server_libraries.req.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/library_fields.data.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/linked_server_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/device_identity.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/pip_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:noflex/theme.dart';
import 'package:noflex/widgets/work_card.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

class _Requests extends Fake implements RequestsService {
  @override
  final enabled = computed(() => true);

  @override
  bool get canRequestAny => true;

  @override
  bool canRequest(GWorkKind kind) => true;

  @override
  Request? requestFor(Discovered item) => null;

  @override
  bool discoveredSaved(Discovered item) => false;
}

typedef _SearchCall = ({GSearchReq request, String? server});

class _Graphql extends Fake implements GraphqlService {
  final searches = <_SearchCall>[];
  final photos = <String>[];
  final discovery = <({String query, Completer<GDiscoverSearchData> answer})>[];
  final libraries = <String?>[];
  FutureOr<GSearchData> Function(_SearchCall) findWorks = (_) => _results([]);

  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    if (request case final GSearchReq search) {
      final call = (request: search, server: server?.id);
      searches.add(call);
      return (await findWorks(call)) as TData;
    }
    if (request case GDiscoverSearchReq(:final vars)) {
      final answer = Completer<GDiscoverSearchData>();
      discovery.add((query: vars.query, answer: answer));
      return (await answer.future) as TData;
    }
    if (request case GPhotoSearchReq(:final vars)) {
      photos.add(vars.query);
      return GPhotoSearchData.fromJson({
        '__typename': 'Query',
        'photoSearch': [],
      }) as TData;
    }
    if (request is GServerLibrariesReq) {
      libraries.add(server?.id);
      return GServerLibrariesData.fromJson({
        '__typename': 'Query',
        'libraries': [
          _library('shared-id', 'Remote films'),
          _library('photos', 'Private photos', kind: 'PHOTOS'),
        ],
      }) as TData;
    }
    throw Exception('offline');
  }
}

Map<String, Object> _library(
  String id,
  String name, {
  String kind = 'MOVIES',
}) => {
  '__typename': 'Library',
  'id': id,
  'name': name,
  'kind': kind,
  'config': {'__typename': 'LibraryConfig', 'contentCategory': 'GENERAL'},
};

Map<String, Object> _hit(
  String title,
  List<String> reasons, {
  String? providerId,
}) => {
  '__typename': 'SearchHit',
  'id': title,
  'score': 1.0,
  'matchedFields': reasons,
  'work': {
    '__typename': 'Work',
    'id': title,
    'kind': 'MOVIE',
    'libraryId': 'shared-id',
    'title': title,
    'year': 1994,
    'externalIds': [
      if (providerId != null)
        {'__typename': 'ExternalId', 'namespace': 'tmdb', 'value': providerId},
    ],
    'seriesExternalIds': [],
    'images': [],
  },
};

GSearchData _results(List<Map<String, Object>> hits, {String? after}) =>
    GSearchData.fromJson({
      '__typename': 'Query',
      'search': {
        '__typename': 'SearchHitConnection',
        'nodes': hits,
        'pageInfo': {
          '__typename': 'PageInfo',
          'hasNextPage': after != null,
          'endCursor': after,
        },
      },
    })!;

GDiscoverSearchData _outside([String? title]) => GDiscoverSearchData.fromJson({
  '__typename': 'Query',
  'movies': {
    '__typename': 'DiscoverPage',
    'items': [
      if (title != null)
        {
          '__typename': 'DiscoverItem',
          'kind': 'MOVIE',
          'provider': 'tmdb',
          'externalIds': [],
          'title': title,
          'genres': [],
          'onWatchlist': false,
        },
    ],
  },
  'series': {'__typename': 'DiscoverPage', 'items': []},
})!;

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUp(() => SharedPreferences.setMockInitialValues({}));

  test('entered from Photos, Search looks in Photos', () {
    final nav = NavService()..selectTab(ShellTab.photos);
    nav.selectTab(ShellTab.search);
    expect(nav.searchPhotos.value, isTrue);

    // Choosing it again keeps where it looks.
    nav.selectTab(ShellTab.search);
    expect(nav.searchPhotos.value, isTrue);
  });

  test('entered from anywhere else, it looks through everything', () {
    final nav = NavService()
      ..selectTab(ShellTab.photos)
      ..selectTab(ShellTab.search)
      ..selectTab(ShellTab.home)
      ..selectTab(ShellTab.search);
    expect(nav.searchPhotos.value, isFalse);
  });

  test('a search button asks for its box', () {
    final nav = NavService();
    final asked = nav.searchAsked.value;
    nav.openSearch(photos: true);
    expect(nav.tab.value, ShellTab.search);
    expect(nav.searchPhotos.value, isTrue);
    expect(nav.searchAsked.value, asked + 1);
  });

  test(
    'linked search uses the current origin and bearer for the same ID',
    () async {
      final sent = <(String, String?)>[];
      final graphql = GraphqlService(
        TokenStore(),
        httpClient: MockClient((request) async {
          sent.add((request.url.toString(), request.headers['authorization']));
          return http.Response(
            jsonEncode({'data': _results([]).toJson()}),
            200,
          );
        }),
      );
      addTearDown(graphql.reset);

      for (final (origin, apiKey) in [
        ('https://linked.example', 'first'),
        ('https://linked.example', 'second'),
        ('https://moved.example', 'second'),
      ]) {
        await graphql.run(
          GSearchReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.text = 'film'
              ..vars.mode = GSearchMode.HYBRID,
          ),
          server: ServerRef(
            id: 'remote',
            name: 'Cabin',
            origin: origin,
            apiKey: apiKey,
          ),
        );
      }
      expect(sent, [
        ('https://linked.example/graphql', 'Bearer first'),
        ('https://linked.example/graphql', 'Bearer second'),
        ('https://moved.example/graphql', 'Bearer second'),
      ]);
    },
  );

  group('Search screen', () {
    late _Graphql graphql;
    late SessionService session;

    setUp(() {
      graphql = _Graphql();
      final tokens = TokenStore();
      final watch = WatchStateService();
      session = SessionService(
        tokens: tokens,
        graphql: graphql,
        identity: DeviceIdentity(tokens),
        decoders: DecoderProbeService(),
        watchState: watch,
      );
      getIt
        ..registerSingleton<GraphqlService>(graphql)
        ..registerSingleton<RequestsService>(_Requests())
        ..registerSingleton(PhotosService(graphql: graphql))
        ..registerSingleton(NavService())
        ..registerSingleton(session)
        ..registerSingleton(watch)
        ..registerSingleton(PipService())
        ..registerSingleton(PlaybackService());
    });
    tearDown(getIt.reset);

    void linkServer({
      String apiKey = 'key',
      String origin = 'https://linked.example',
    }) {
      session.libraries.value = [
        GLibraryFieldsData.fromJson(_library('shared-id', 'Home films'))!,
      ];
      session.linkedServers.value = [
        GLinkedServerFieldsData.fromJson({
          '__typename': 'LinkedServer',
          'id': 'remote',
          'origin': origin,
          'name': 'Cabin',
          'apiKey': apiKey,
          'syncEnabled': false,
        })!,
      ];
    }

    Future<void> show(WidgetTester tester) => tester.pumpWidget(
      MaterialApp(
        navigatorKey: rootNavigatorKey,
        theme: buildNoFlexTheme(),
        home: const Scaffold(body: SearchScreen()),
      ),
    );

    Future<void> type(WidgetTester tester, String value) async {
      await tester.enterText(find.byType(TextField), value);
      await tester.pump(const Duration(milliseconds: 350));
      await tester.pump();
    }

    testWidgets('Photos keeps its own search scope and controls', (
      tester,
    ) async {
      session.photosShared.value = true;
      getIt<NavService>().searchPhotos.value = true;
      await show(tester);
      await type(tester, 'a beach');
      expect(graphql.photos, ['a beach']);
      expect(graphql.searches, isEmpty);
      expect(graphql.discovery, isEmpty);
      expect(find.text('Filters'), findsNothing);
      expect(find.text('Search outside your library'), findsNothing);

      await tester.tap(find.text('Photos'));
      await tester.pumpAndSettle();
      expect(graphql.searches.single.request.vars.text, 'a beach');
      expect(find.text('Filters'), findsOneWidget);
      expect(graphql.discovery, isEmpty);
    });

    testWidgets(
      'an outside search is opt-in on misses and ignores old answers',
      (tester) async {
        await show(tester);
        final outside = find.text('Search outside your library');
        expect(outside, findsNothing);

        await type(tester, 'old');
        expect(graphql.searches.single.request.vars.text, 'old');
        expect(graphql.discovery, isEmpty);
        expect(find.text('No matches in your library'), findsOneWidget);
        await tester.tap(outside);
        await tester.pump();
        expect(graphql.discovery.single.query, 'old');

        await type(tester, 'new');
        await type(tester, 'old');
        graphql.discovery.first.answer.complete(
          _outside('Stale provider title'),
        );
        await tester.pump();
        expect(graphql.discovery, hasLength(1));
        expect(find.text('Stale provider title'), findsNothing);
        expect(outside, findsOneWidget);

        await tester.tap(outside);
        await tester.pump();
        graphql.discovery.last.answer.completeError(Exception('offline'));
        await tester.pump();
        expect(find.text('Outside search didn’t load.'), findsOneWidget);
        await tester.tap(find.text('Retry outside search'));
        await tester.pump();
        graphql.discovery.last.answer.complete(_outside());
        await tester.pump();
        expect(graphql.discovery.map((call) => call.query), [
          'old',
          'old',
          'old',
        ]);
        expect(
          find.text('No titles found outside your library.'),
          findsOneWidget,
        );

        await tester.tap(find.text('Exact words'));
        await tester.pumpAndSettle();
        expect(graphql.discovery, hasLength(3));
        await tester.tap(outside);
        await tester.pump();
        graphql.discovery.last.answer.complete(_outside('Provider title'));
        await tester.pumpAndSettle();
        expect(find.text('Provider title'), findsOneWidget);
      },
    );

    testWidgets('only meaning-only hits are labeled after the servers merge', (
      tester,
    ) async {
      linkServer();
      graphql.findWorks = (call) => call.server == null
          ? _results([
              _hit('Shared title', ['meaning'], providerId: '42'),
              _hit('Only meaning', ['meaning']),
              _hit('Both on home', ['title', 'meaning']),
            ])
          : _results([
              _hit('Linked duplicate', ['credits'], providerId: '42'),
              _hit('Linked meaning', ['meaning']),
            ]);
      await show(tester);
      await type(tester, 'detective');
      await tester.pumpAndSettle();
      final cards = tester.widgetList<WorkCard>(find.byType(WorkCard));
      expect(
        cards
            .where((card) => card.meta?.startsWith('Meaning match') ?? false)
            .map((card) => card.work.title),
        unorderedEquals(['Only meaning', 'Linked meaning']),
      );
      expect(find.text('Shared title'), findsOneWidget);
      expect(find.text('Linked duplicate'), findsNothing);
    });

    testWidgets('changing and removing a link discards its search results', (
      tester,
    ) async {
      linkServer();
      final latePage = Completer<GSearchData>();
      final home = _results([
        _hit('Home film', ['title']),
      ]);
      final linked = _results([
        _hit('Linked film', ['meaning']),
      ]);
      var searchesOnLink = 0;
      graphql.findWorks = (call) {
        if (call.server == null) return home;
        return searchesOnLink++ == 0 ? linked : latePage.future;
      };
      await show(tester);
      await type(tester, 'film');
      await tester.pumpAndSettle();
      expect(find.text('Linked film'), findsOneWidget);

      linkServer(apiKey: 'new-key');
      await tester.pump();
      expect(searchesOnLink, 2);
      expect(find.text('Linked film'), findsNothing);

      linkServer(apiKey: 'new-key', origin: 'https://moved.example');
      await tester.pump();
      expect(searchesOnLink, 3);

      session.linkedServers.value = const [];
      await tester.pumpAndSettle();
      latePage.complete(
        _results([
          _hit('Late linked film', ['meaning']),
        ]),
      );
      await tester.pumpAndSettle();
      expect(find.text('Home film'), findsOneWidget);
      expect(find.text('Late linked film'), findsNothing);
      expect(graphql.searches.last.server, isNull);
      expect(graphql.discovery, isEmpty);
    });

    testWidgets(
      'filters restart paging and send the library ID to its server only',
      (tester) async {
        tester.view.devicePixelRatio = 1;
        tester.view.physicalSize = const Size(390, 844);
        addTearDown(tester.view.resetDevicePixelRatio);
        addTearDown(tester.view.resetPhysicalSize);
        linkServer();
        final oldPage = Completer<GSearchData>();
        graphql.findWorks = (call) {
          if (call.request.vars.after == 'old-cursor') return oldPage.future;
          if (call.server != null || call.request.vars.filters != null) {
            return _results([]);
          }
          return _results([
            _hit('Home result', ['title']),
          ], after: 'old-cursor');
        };
        await show(tester);
        await type(tester, 'detective');
        await tester.pumpAndSettle();
        expect(
          graphql.searches.map((call) => call.server),
          unorderedEquals([null, 'remote', null]),
        );
        expect(graphql.searches.last.request.vars.after, 'old-cursor');
        graphql.searches.clear();

        await tester.tap(find.text('Filters'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Films'));
        await tester.tap(find.text('Any library'));
        await tester.pumpAndSettle();
        expect(find.text('Private photos'), findsNothing);
        expect(find.text('Home films'), findsOneWidget);
        expect(find.text('Cabin'), findsOneWidget);
        await tester.tap(find.text('Remote films'));
        await tester.pumpAndSettle();
        await tester.enterText(find.byType(TextField).last, '1994');
        await tester.tap(find.text('Apply filters'));
        await tester.pumpAndSettle();

        final scoped = graphql.searches.single;
        expect(scoped.server, 'remote');
        expect(scoped.request.vars.kinds?.map((kind) => kind.name), ['MOVIE']);
        expect(scoped.request.vars.filters?.libraryId, 'shared-id');
        expect(scoped.request.vars.filters?.year, 1994);
        expect(scoped.request.vars.after, isNull);
        expect(graphql.libraries, ['remote']);
        expect(graphql.discovery, isEmpty);
        oldPage.complete(
          _results([
            _hit('Stale page', ['meaning']),
          ]),
        );
        await tester.pumpAndSettle();
        expect(find.text('Stale page'), findsNothing);
        expect(find.text('Search outside your library'), findsOneWidget);

        graphql.searches.clear();
        graphql.findWorks = (_) => _results([]);
        session.linkedServers.value = const [];
        await tester.pumpAndSettle();
        expect(graphql.searches, isEmpty);
        expect(find.text('Remote films · Cabin'), findsOneWidget);
        expect(
          find.textContaining('This library’s server is no longer connected.'),
          findsOneWidget,
        );

        await tester.tap(find.text('Filters'));
        await tester.pumpAndSettle();
        await tester.tap(find.text('Clear filters'));
        await tester.pumpAndSettle();
        expect(graphql.searches.single.server, isNull);
        expect(
          graphql.searches.map((call) => call.request.vars.after),
          everyElement(isNull),
        );
        expect(
          graphql.searches.map((call) => call.request.vars.filters),
          everyElement(isNull),
        );
        expect(graphql.discovery, isEmpty);
      },
    );
  });
}
