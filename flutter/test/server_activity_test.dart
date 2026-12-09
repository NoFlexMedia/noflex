// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/admin/admin_controller.dart';
import 'package:noflex/features/admin/background_tasks.dart';
import 'package:noflex/features/shell/server_activity.dart';

void main() {
  test('streams divide by the job, and one without a title says so', () {
    final rings = activityRings(
      scanning: const [],
      streams: const [
        (viewer: 'ada', title: 'Heat', transcoding: true),
        (viewer: 'bo', title: null, transcoding: false),
      ],
    );
    expect(rings.map((ring) => ring.kind), [
      ActivityKind.transcode,
      ActivityKind.playing,
    ]);
    expect(rings.first.detail, 'ada · Heat');
    expect(rings.last.detail, 'bo · Unknown title');
    expect(rings.first.section, AdminSection.playback);
  });

  test('optimizing counts what runs and what waits', () {
    final ring = activityRings(
      scanning: const [],
      streams: const [],
      optimizing: (running: 2, queued: 1, progress: 0.4),
    ).single;
    expect(ring.title, 'Optimizing 2 versions');
    expect(ring.progress, 0.4);
    expect(ring.detail, '1 more queued');
    expect(
      activityRings(
        scanning: const [],
        streams: const [],
        optimizing: (running: 0, queued: 3, progress: 0),
      ),
      isEmpty,
    );
  });

  test('a scan names its library only when it’s one, tally included', () {
    ActivityEntry scan(List<ScanRow> rows) =>
        activityRings(scanning: rows, streams: const []).single;

    final one = scan(const [
      (library: 'Films', run: (added: 3, updated: 1, removed: 0)),
    ]);
    expect(one.title, 'Scanning Films');
    expect(one.detail, '3 added · 1 updated · 0 removed');

    final two = scan(const [
      (library: 'Films', run: (added: 3, updated: 1, removed: 0)),
      (library: 'Shows', run: null),
    ]);
    expect(two.title, 'Scanning 2 libraries');
    expect(two.detail, 'Looking for changes');
  });

  test('the row says trouble over activity, and the version when idle', () {
    final busy = activityRings(
      scanning: const [(library: 'Films', run: null)],
      streams: const [(viewer: 'ada', title: 'Heat', transcoding: true)],
    );
    final trouble = activityProblems(
      unreachable: false,
      databaseHealthy: false,
      pluginsPaused: 2,
    );
    expect(
      activitySummary(problems: trouble, rings: busy, idle: 'v1'),
      'Database unhealthy',
    );
    expect(
      activitySummary(problems: const [], rings: busy, idle: 'v1'),
      'Scanning · 1 transcoding',
    );
    expect(
      activitySummary(problems: const [], rings: const [], idle: 'v1'),
      'v1',
    );
  });

  test(
    'background work shows what a sweep has in hand, not one finding nothing',
    () {
      const episode = (
        kind: 'EPISODE',
        title: 'One Year Later',
        year: null,
        seriesTitle: 'Andor',
        indexNumber: 1,
        indexEnd: null,
        parentIndex: 2,
      );
      const matching = (
        kind: 'METADATA',
        step: 'MATCHING_EPISODES',
        stepDone: 412,
        stepTotal: 7930,
        done: 980,
        waitingFor: null,
        work: episode,
      );
      const idle = (
        kind: 'TRICKPLAY',
        step: 'TRICKPLAY',
        stepDone: 0,
        stepTotal: null,
        done: 0,
        waitingFor: null,
        work: null,
      );
      final ring = activityRings(
        scanning: const [],
        streams: const [],
        tasks: const [matching, idle],
      ).single;
      expect(ring.kind, ActivityKind.work);
      expect(ring.title, 'Metadata');
      expect(
        ring.detail,
        'Matching episodes · 412 of 7,930 · Andor · S2 · E1, One Year Later',
      );
      expect(ring.section, AdminSection.indexing);

      final held = activityRings(
        scanning: const [],
        streams: const [],
        tasks: [
          (
            kind: 'SEGMENTS',
            step: 'AUDIO_PRINTS',
            stepDone: 0,
            stepTotal: null,
            done: 0,
            waitingFor: 'HOST',
            work: null,
          ),
        ],
      ).single;
      expect(
        held.detail,
        'Fingerprinting episode audio · waiting for the host to quiet down',
      );
      expect(
        workLabel((
          kind: 'EPISODE',
          title: 'Episode 3',
          year: null,
          seriesTitle: 'Andor',
          indexNumber: 3,
          indexEnd: null,
          parentIndex: 1,
        )),
        'Andor · S1 · E3',
      );
    },
  );
}
