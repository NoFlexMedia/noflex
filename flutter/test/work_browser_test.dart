// SPDX-License-Identifier: AGPL-3.0-only
//
// Browsing a long list (DESIGN.md): a place opens in the order it remembers
// and saves the one picked; an order with sections is one grid the rail jumps
// through, lighting the section at the top.

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/browse/work_browser.dart';
import 'package:noflex/features/player/playback_service.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/graphql/queries/__generated__/work_sections.data.gql.dart';
import 'package:noflex/graphql/queries/fragments/__generated__/user_fields.data.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/pip_service.dart';
import 'package:noflex/services/session.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:noflex/theme.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

class _Session extends Fake implements SessionService {
  _Session(Map<String, GSortOrder> remembered)
    : browseSorts = signal(remembered);

  @override
  final FlutterSignal<Map<String, GSortOrder>> browseSorts;

  @override
  final viewer = signal<GUserFields?>(null);

  final remembered = <(String, GSortOrder)>[];

  @override
  Future<void> rememberSort(String key, GSortOrder sort) async =>
      remembered.add((key, sort));
}

/// A library of [_letters], each section's titles named by letter and place.
const _letters = [('A', 30), ('B', 30), ('L', 10), ('M', 20), ('Z', 30)];

List<String> get _titles => [
  for (final (letter, count) in _letters)
    for (var i = 0; i < count; i++) '$letter $i',
];

Future<(List<WorkSummary>, String?)> _page(
  String? after,
  GWorkFilterInput? filter,
  GSortOrder sort,
) async {
  final titles = _titles;
  final start = after == null ? 0 : int.parse(after);
  final end = (start + 48).clamp(0, titles.length);
  return (
    [
      for (var i = start; i < end; i++)
        WorkSummary(id: '$i', kind: 'MOVIE', libraryId: 'l', title: titles[i]),
    ],
    end < titles.length ? '$end' : null,
  );
}

void main() {
  late _Session session;
  late List<GSortOrder> divided;

  setUp(() {
    divided = [];
    SharedPreferences.setMockInitialValues({});
    getIt
      ..registerSingleton(WatchStateService())
      ..registerSingleton(PipService())
      ..registerSingleton(PlaybackService())
      ..registerSingleton(NavService());
  });
  tearDown(getIt.reset);

  Future<Iterable<GWorkSectionsData_workSections>> sections(
    GWorkFilterInput? filter,
    GSortOrder sort,
  ) async {
    divided.add(sort);
    final rows = <GWorkSectionsData_workSections>[];
    var start = 0;
    for (final (letter, count) in _letters) {
      final after = start == 0 ? null : '$start';
      rows.add(
        GWorkSectionsData_workSections(
          (b) => b
            ..G__typename = 'WorkSection'
            ..key = letter
            ..label = letter
            ..count = count
            ..after = after,
        ),
      );
      start += count;
    }
    return rows;
  }

  Future<void> pumpBrowser(
    WidgetTester tester, {
    Map<String, GSortOrder> remembered = const {},
  }) async {
    tester.view
      ..physicalSize = const Size(1200, 900)
      ..devicePixelRatio = 1;
    addTearDown(tester.view.reset);
    session = _Session(remembered);
    getIt.registerSingleton<SessionService>(session);
    await tester.pumpWidget(
      MaterialApp(
        navigatorKey: rootNavigatorKey,
        home: Scaffold(
          body: WorkBrowser(page: _page, sections: sections, sortKey: 'k'),
        ),
      ),
    );
    await settle(tester);
  }

  Color? railColor(WidgetTester tester, String label) => tester
      .widget<AnimatedDefaultTextStyle>(
        find
            .ancestor(
              of: find.text(label),
              matching: find.byType(AnimatedDefaultTextStyle),
            )
            .first,
      )
      .style
      .color;

  testWidgets('a jump lands on the section and scrolling up shows the one '
      'before', (tester) async {
    await pumpBrowser(tester, remembered: {'k': GSortOrder.TITLE_ASC});
    expect(divided, [GSortOrder.TITLE_ASC]);
    expect(find.text('Title A–Z'), findsOneWidget);
    expect(railColor(tester, 'A'), NfColors.accent);

    await tester.tap(find.text('M'));
    await settle(tester);
    final first = tester.getRect(find.text('M 0'));
    expect(first.top, inInclusiveRange(0, 400));
    expect(railColor(tester, 'M'), NfColors.accent);
    expect(railColor(tester, 'A'), isNot(NfColors.accent));

    await tester.drag(find.text('M 0'), const Offset(0, 200));
    await settle(tester);
    expect(find.text('L 0'), findsOneWidget);
    expect(railColor(tester, 'L'), NfColors.accent);
  });

  testWidgets('picking an order remembers it for the place', (tester) async {
    await pumpBrowser(tester);
    expect(divided, isEmpty);
    expect(find.text('M'), findsNothing);

    await tester.tap(find.text('Recently added'));
    await settle(tester);
    await tester.tap(find.text('Title Z–A'));
    await settle(tester);
    expect(session.remembered, [('k', GSortOrder.TITLE_DESC)]);
    expect(divided, [GSortOrder.TITLE_DESC]);
    expect(find.text('M'), findsOneWidget);
  });
}

/// Skeletons shimmer for as long as they show, so there's never a settled
/// frame to wait for.
Future<void> settle(WidgetTester tester) async {
  for (var frame = 0; frame < 30; frame++) {
    await tester.pump(const Duration(milliseconds: 50));
  }
}
