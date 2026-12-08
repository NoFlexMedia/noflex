// SPDX-License-Identifier: AGPL-3.0-only
//
// The one quiet line a problem report shows of what it captured, which
// viewers read before they send it.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/reports/reports.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/models/work.dart';

void main() {
  const work = WorkSummary(
    id: 'w',
    kind: 'MOVIE',
    libraryId: 'l',
    title: 'Sintel',
  );

  test('from the player it says where, what was heard and what was read', () {
    const target = ReportTarget(
      work: work,
      positionMs: 3733000,
      audio: 'English 5.1',
      subtitles: 'English',
      plan: GPlaybackPlanKind.DIRECT_PLAY,
    );
    expect(target.captured, 'At 1:02:13 · English 5.1 · English subtitles');
  });

  test('it says when subtitles were off and the server transcoded', () {
    const target = ReportTarget(
      work: work,
      positionMs: 62000,
      audio: 'Track 1',
      plan: GPlaybackPlanKind.TRANSCODE_AUDIO,
    );
    expect(
      target.captured,
      'At 1:02 · Track 1 · No subtitles · Audio transcoded',
    );
  });

  test('from a title page it names only a cut of several', () {
    expect(const ReportTarget(work: work).captured, '');
    expect(
      const ReportTarget(work: work, editionName: 'Director’s Cut').captured,
      'Director’s Cut',
    );
  });

  test('an audio track reads as its language and channels', () {
    expect(
      audioTrackName(language: 'eng', channels: 6, index: 0),
      'English 5.1',
    );
    expect(
      audioTrackName(title: 'Commentary', channels: 2, index: 1),
      'Commentary Stereo',
    );
    expect(audioTrackName(index: 2), 'Track 3');
  });
}
