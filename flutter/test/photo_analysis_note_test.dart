// SPDX-License-Identifier: AGPL-3.0-only
//
// What People and Search say of the server's models.

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/intelligence/analysis_note.dart';

void main() {
  const faces = AnalysisRow(kind: 'FACES', available: true, analysed: 40);
  const pets = AnalysisRow(kind: 'PETS', available: true, analysed: 40);

  List<String> lines(AnalysisSummary summary) => [
    for (final line in analysisLines(summary)) line.text,
  ];

  test('says nothing once everything has been read', () {
    final summary = summarizeAnalysis([faces, pets], peopleKinds);
    expect(summary.says, isFalse);
    expect(summary.unavailable, isFalse);
  });

  test('says nothing when the server couldn’t say', () {
    expect(summarizeAnalysis(null, peopleKinds).says, isFalse);
    expect(summarizeAnalysis(const [], peopleKinds).unavailable, isFalse);
  });

  test('names what isn’t set up on this server', () {
    final summary = summarizeAnalysis([
      faces,
      const AnalysisRow(kind: 'PETS', available: false),
    ], peopleKinds);
    expect(summary.unavailable, isFalse);
    expect(summary.missing, ['PETS']);
    expect(lines(summary).single, startsWith('Finding pets isn’t set up'));
  });

  test('a model on its way is getting ready, not missing', () {
    final summary = summarizeAnalysis(
      [
        const AnalysisRow(kind: 'FACES', available: false, downloading: true),
        const AnalysisRow(kind: 'PETS', available: false),
      ],
      peopleKinds,
      quiet: true,
    );
    expect(summary.unavailable, isFalse, reason: 'People isn’t “not set up”');
    expect(summary.fetching, ['FACES']);
    expect(summary.missing, ['PETS']);
    expect(lines(summary).first, startsWith('Finding faces is getting ready'));
  });

  test('none of them set up: the page says so, unless asked to leave it', () {
    const rows = [
      AnalysisRow(kind: 'FACES', available: false),
      AnalysisRow(kind: 'PETS', available: false),
    ];
    final loud = summarizeAnalysis(rows, peopleKinds);
    expect(loud.unavailable, isTrue);
    expect(
      lines(loud).single,
      startsWith('Finding faces and finding pets aren’t set up'),
    );
    final quiet = summarizeAnalysis(rows, peopleKinds, quiet: true);
    expect(quiet.unavailable, isTrue);
    expect(quiet.says, isFalse);
  });

  test('still reading counts by the furthest behind, with a meter', () {
    final summary = summarizeAnalysis([
      const AnalysisRow(
        kind: 'FACES',
        available: true,
        analysed: 900,
        pending: 300,
      ),
      const AnalysisRow(
        kind: 'PETS',
        available: true,
        analysed: 1100,
        pending: 100,
      ),
    ], peopleKinds);
    expect(summary.pending, 300);
    expect(summary.total, 1200);
    final line = analysisLines(summary).single;
    expect(line.pending, isTrue);
    expect(line.text, contains('900 of 1,200 read'));
  });

  test('says how many couldn’t be read', () {
    final one = summarizeAnalysis([
      const AnalysisRow(kind: 'TEXT', available: true, analysed: 9, failed: 1),
    ], searchedKinds);
    expect(lines(one).single, '1 photo couldn’t be read, so it’s left out.');
    final some = summarizeAnalysis([
      const AnalysisRow(kind: 'LABELS', available: true, failed: 3),
    ], searchedKinds);
    expect(lines(some).single, contains('3 photos couldn’t be read'));
  });

  test(
    'kinds the page doesn’t show, or this app doesn’t know, are left out',
    () {
      final summary = summarizeAnalysis([
        faces,
        const AnalysisRow(kind: 'DUPLICATES', available: false),
        const AnalysisRow(kind: 'SOMETHING_NEW', available: true, pending: 5),
      ], peopleKinds);
      expect(summary.says, isFalse);
      // An unknown kind a page does ask about still reads as a sentence.
      final asked = summarizeAnalysis(
        [const AnalysisRow(kind: 'SOMETHING_NEW', available: false)],
        {'SOMETHING_NEW'},
      );
      expect(lines(asked).single, startsWith('Reading photos isn’t set up'));
    },
  );

  testWidgets('draws its lines, and nothing when there’s nothing to say', (
    tester,
  ) async {
    await tester.pumpWidget(
      const MaterialApp(
        home: Scaffold(body: AnalysisNote(summary: AnalysisSummary())),
      ),
    );
    expect(find.byType(Text), findsNothing);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: AnalysisNote(
            summary: summarizeAnalysis([
              const AnalysisRow(
                kind: 'FACES',
                available: true,
                analysed: 1,
                pending: 1,
                failed: 2,
              ),
            ], peopleKinds),
          ),
        ),
      ),
    );
    expect(find.textContaining('Still going through'), findsOneWidget);
    expect(find.textContaining('2 photos couldn’t'), findsOneWidget);
  });
}
