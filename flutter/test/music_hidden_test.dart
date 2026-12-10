// SPDX-License-Identifier: AGPL-3.0-only
//
// Don't play this (DESIGN.md's Music): a hidden track's row is dimmed by the
// shared track row's pieces, in a list and in the queue alike, never by a
// screen's own.

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/features/music/ui/track_row.dart';

/// Files that draw a track's row, each of which must dim a hidden one with
/// the shared pieces.
const _rows = [
  'lib/features/music/ui/track_row.dart',
  'lib/features/music/ui/queue_view.dart',
];

void main() {
  test('only the track row draws the hidden mark', () {
    final drawers = [
      for (final file in Directory('lib').listSync(recursive: true))
        if (file is File &&
            file.path.endsWith('.dart') &&
            !file.path.contains('__generated__') &&
            file.readAsStringSync().contains('Hidden from autoplay'))
          file.path,
    ];
    expect(drawers, ['lib/features/music/ui/track_row.dart']);
  });

  test('each track row dims a hidden track with the shared pieces', () {
    for (final path in _rows) {
      final source = File(path).readAsStringSync();
      expect(source, contains('HiddenMark()'), reason: path);
      expect(source, contains('hiddenArtOpacity'), reason: path);
    }
  });

  testWidgets('the mark names itself for assistive tech', (tester) async {
    await tester.pumpWidget(
      const MaterialApp(home: Scaffold(body: HiddenMark())),
    );
    expect(find.bySemanticsLabel('Hidden from autoplay'), findsWidgets);
  });
}
