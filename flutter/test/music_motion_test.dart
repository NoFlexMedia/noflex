// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's motion: the heart pops only as it fills and never under reduced
// motion, the playing bars find what's playing, and music's pages load as
// skeletons and hold still for reduced motion.

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/features/music/music_models.dart';
import 'package:noflex/features/music/ui/music_motion.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/widgets/heart_button.dart';

/// Where a spinner still belongs in music's views: something underway, not
/// a page arriving.
const _spinnersAllowed = {
  'lib/features/music/ui/music_bar.dart': 'the bar while the track buffers',
  'lib/features/music/ui/smart_playlist_editor.dart': 'a preview being read',
  'lib/features/music/ui/music_discovery.dart': 'a search under way',
};

PlayQueueState _queue({String kind = 'album', String? id = 'album-1'}) =>
    PlayQueueState(
      id: 'q',
      title: 'Q',
      source: (kind: kind, id: id),
      shuffle: false,
      repeat: GRepeatMode.OFF,
      version: 1,
      length: 1,
    );

const _track = MusicTrack(
  work: WorkSummary(
    id: 'track-1',
    kind: 'TRACK',
    libraryId: 'l',
    title: 'One',
    parentId: 'album-2',
  ),
  artists: [(id: 'artist-1', name: 'A', role: 'MAIN')],
);

void main() {
  group('the heart', () {
    Widget heart(bool on, {bool still = false}) => MaterialApp(
      home: MediaQuery(
        data: MediaQueryData(disableAnimations: still),
        child: Center(
          child: HeartButton(on: on, label: 'Favorite', onPressed: () {}),
        ),
      ),
    );

    double scale(WidgetTester tester) => tester
        .widget<Transform>(
          find
              .descendant(
                of: find.byType(HeartButton),
                matching: find.byType(Transform),
              )
              .last,
        )
        .transform
        .getMaxScaleOnAxis();

    testWidgets('pops as it fills, then settles', (tester) async {
      await tester.pumpWidget(heart(false));
      await tester.pumpWidget(heart(true));
      await tester.pump(const Duration(milliseconds: 150));
      expect(scale(tester), greaterThan(1.1));
      await tester.pumpAndSettle();
      expect(scale(tester), 1);
    });

    testWidgets('empties without a pop', (tester) async {
      await tester.pumpWidget(heart(true));
      await tester.pumpWidget(heart(false));
      await tester.pump(const Duration(milliseconds: 150));
      expect(scale(tester), 1);
    });

    testWidgets('holds still under reduced motion', (tester) async {
      await tester.pumpWidget(heart(false, still: true));
      await tester.pumpWidget(heart(true, still: true));
      await tester.pump(const Duration(milliseconds: 150));
      expect(scale(tester), 1);
    });
  });

  test('the bars mark the source, the track, its album and its artists', () {
    bool plays(String id, {PlayQueueState? queue}) =>
        playsFrom(queue: queue ?? _queue(), track: _track, workId: id);
    expect(plays('album-1'), isTrue, reason: 'the queue’s source');
    expect(plays('track-1'), isTrue);
    expect(plays('album-2'), isTrue, reason: 'the track’s own album');
    expect(plays('artist-1'), isTrue);
    expect(plays('album-3'), isFalse);
    expect(plays(''), isFalse, reason: 'a card standing for nothing');
    expect(
      playsFrom(queue: null, track: _track, workId: 'track-1'),
      isFalse,
      reason: 'nothing plays without a queue',
    );
  });

  test('music pages load as skeletons, not spinners', () {
    final problems = <String>[];
    for (final file in Directory('lib/features/music/ui').listSync()) {
      if (file is! File || !file.path.endsWith('.dart')) continue;
      final path = file.path.replaceAll(r'\', '/');
      if (_spinnersAllowed.containsKey(path)) continue;
      final lines = file.readAsLinesSync();
      for (var i = 0; i < lines.length; i++) {
        if (lines[i].contains('CircularProgressIndicator(')) {
          problems.add(
            '$path:${i + 1}: a spinner; draw a skeleton of the '
            'content from music_motion.dart, or add the file to '
            '_spinnersAllowed with why it is underway, not arriving',
          );
        }
      }
    }
    expect(problems, isEmpty, reason: problems.join('\n'));
  });

  test('music that moves holds still under reduced motion', () {
    final moving = RegExp(
      r'AnimationController\(|AnimatedSwitcher\(|TweenAnimationBuilder|'
      r'AnimatedScale\(|AnimatedOpacity\(|AnimatedContainer\(|AnimatedSize\(',
    );
    final problems = <String>[];
    final files = [
      ...Directory('lib/features/music/ui').listSync().whereType<File>(),
      File('lib/widgets/heart_button.dart'),
    ];
    for (final file in files) {
      if (!file.path.endsWith('.dart')) continue;
      final source = file.readAsStringSync();
      if (moving.hasMatch(source) && !source.contains('disableAnimationsOf')) {
        problems.add(
          '${file.path}: animates without asking '
          'MediaQuery.disableAnimationsOf',
        );
      }
    }
    expect(problems, isEmpty, reason: problems.join('\n'));
  });
}
