// SPDX-License-Identifier: AGPL-3.0-only
//
// Quoted text's credit (DESIGN.md's Music): one quiet line drawn only by
// widgets/source_credit.dart, wherever a quoted overview or lyrics found
// online show.

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/widgets/source_credit.dart';

void main() {
  test('only SourceCredit draws a credit for quoted text', () {
    final readers = [
      for (final file in Directory('lib').listSync(recursive: true))
        if (file is File &&
            file.path.endsWith('.dart') &&
            !file.path.contains('__generated__') &&
            file.readAsStringSync().contains('.licenseUrl'))
          file.path,
    ];
    expect(readers, isNotEmpty);
    for (final path in readers) {
      if (path == 'lib/widgets/source_credit.dart') continue;
      expect(
        File(path).readAsStringSync(),
        contains('QuotedSource('),
        reason: '$path reads a source; hand it to SourceCredit',
      );
    }
  });

  testWidgets('names the source and its license', (tester) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: SourceCredit(
            source: QuotedSource(
              name: 'Wikipedia',
              url: 'https://en.wikipedia.org/wiki/Nevermind',
              license: 'CC BY-SA 4.0',
              licenseUrl: 'https://creativecommons.org/licenses/by-sa/4.0/',
            ),
          ),
        ),
      ),
    );
    expect(find.text('From '), findsOneWidget);
    expect(find.text('Wikipedia'), findsOneWidget);
    expect(find.text('CC BY-SA 4.0'), findsOneWidget);
    expect(find.byType(InkWell), findsNWidgets(2));
  });

  testWidgets('lyrics read "Lyrics from", with no license', (tester) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(
          body: SourceCredit(
            lead: 'Lyrics from',
            source: QuotedSource(name: 'LRCLIB'),
          ),
        ),
      ),
    );
    expect(find.text('Lyrics from '), findsOneWidget);
    expect(find.text('LRCLIB'), findsOneWidget);
    expect(find.text(' · '), findsNothing);
    expect(find.byType(InkWell), findsNothing);
  });
}
