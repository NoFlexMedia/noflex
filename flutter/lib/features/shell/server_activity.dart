// SPDX-License-Identifier: AGPL-3.0-only
//
// What the sidebar's status row says about the server, a port of the web's
// ServerStatus: followed while the row is on screen, and only for
// administrators, since nobody else may ask.

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/server_activity.req.gql.dart';
import '../../graphql/queries/__generated__/server_activity_updates.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/server_activity_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../admin/admin_controller.dart';
import '../admin/background_tasks.dart';

enum ActivityKind { scan, transcode, playing, optimize, work, warn, bad }

class ActivityEntry {
  const ActivityEntry({
    required this.kind,
    required this.short,
    required this.title,
    required this.detail,
    this.section,
    this.progress = 0,
  });

  final ActivityKind kind;

  /// For the row itself, which has room for very little.
  final String short;
  final String title;
  final String detail;

  /// Where to look into it.
  final AdminSection? section;
  final double progress;
}

String _count(int n, String one, [String? many]) =>
    '$n ${n == 1 ? one : many ?? '${one}s'}';

/// One library being scanned, with its tally when it's that library alone.
typedef ScanRow = ({
  String library,
  ({int added, int updated, int removed})? run,
});
typedef StreamRow = ({String viewer, String? title, bool transcoding});

/// Versions being made, and the mean progress of those running.
typedef OptimizingRow = ({int running, int queued, double progress});

/// What's going on, innermost ring first.
List<ActivityEntry> activityRings({
  required List<ScanRow> scanning,
  required List<StreamRow> streams,
  OptimizingRow optimizing = (running: 0, queued: 0, progress: 0),
  List<TaskRun> tasks = const [],
}) {
  final working = tasks.where(isWorking).toList();
  String step(TaskRun run) =>
      stepLabels[run.step] ?? taskLabels[run.kind] ?? run.kind;
  String taskDetail(TaskRun run) {
    final doing = [
      stepLabels[run.step] ?? '',
      stepProgress(run.stepDone, run.stepTotal),
    ].where((part) => part.isNotEmpty).join(' · ');
    if (run.waitingFor case final wait?) {
      return '${doing.isEmpty ? step(run) : doing} · ${waitingLabels[wait] ?? waitingLabels['HOST']}';
    }
    final work = run.work;
    final detail = [
      doing,
      if (work != null) workLabel(work),
    ].where((part) => part.isNotEmpty).join(' · ');
    return detail.isEmpty ? step(run) : detail;
  }

  String watchers(Iterable<StreamRow> rows) => rows
      .map((row) => '${row.viewer} · ${row.title ?? 'Unknown title'}')
      .join(', ');
  // By the job, not the route: a stream outlives ffmpeg once the output is
  // finished.
  final transcoding = streams.where((row) => row.transcoding);
  final playing = streams.where((row) => !row.transcoding);
  final run = scanning.length == 1 ? scanning.first.run : null;
  return [
    if (scanning.isNotEmpty)
      ActivityEntry(
        kind: ActivityKind.scan,
        short: 'Scanning',
        title: scanning.length == 1
            ? 'Scanning ${scanning.first.library}'
            : 'Scanning ${_count(scanning.length, 'library', 'libraries')}',
        detail: run == null
            ? 'Looking for changes'
            : '${run.added} added · ${run.updated} updated · ${run.removed} removed',
        section: AdminSection.indexing,
      ),
    if (transcoding.isNotEmpty)
      ActivityEntry(
        kind: ActivityKind.transcode,
        short: '${transcoding.length} transcoding',
        title: '${_count(transcoding.length, 'stream')} transcoding',
        detail: watchers(transcoding),
        section: AdminSection.playback,
      ),
    if (playing.isNotEmpty)
      ActivityEntry(
        kind: ActivityKind.playing,
        short: '${playing.length} playing',
        title: '${_count(playing.length, 'stream')} playing',
        detail: watchers(playing),
        section: AdminSection.playback,
      ),
    if (optimizing.running > 0)
      ActivityEntry(
        kind: ActivityKind.optimize,
        short: 'Optimizing',
        title: 'Optimizing ${_count(optimizing.running, 'version')}',
        detail: optimizing.queued > 0
            ? '${optimizing.queued} more queued'
            : 'Nothing else queued',
        progress: optimizing.progress,
        section: AdminSection.transcoding,
      ),
    if (working.isNotEmpty)
      ActivityEntry(
        kind: ActivityKind.work,
        short: 'Working',
        title: working.length == 1
            ? taskLabels[working.single.kind] ?? 'Background work'
            : _count(working.length, 'background task'),
        detail: working.length == 1
            ? taskDetail(working.single)
            : working.map(step).join(', '),
        section: AdminSection.indexing,
      ),
  ];
}

/// What's wrong, worst first.
List<ActivityEntry> activityProblems({
  required bool unreachable,
  required bool? databaseHealthy,
  required int pluginsPaused,
}) => [
  if (unreachable)
    const ActivityEntry(
      kind: ActivityKind.bad,
      short: 'Can’t reach the server',
      title: 'Can’t reach the server',
      detail: 'Status will return when it answers.',
    ),
  if (databaseHealthy == false)
    const ActivityEntry(
      kind: ActivityKind.bad,
      short: 'Database unhealthy',
      title: 'The database is unhealthy',
      detail: 'See the server section for details.',
      section: AdminSection.server,
    ),
  if (pluginsPaused > 0)
    ActivityEntry(
      kind: ActivityKind.warn,
      short: 'Plugin trouble',
      title: '${_count(pluginsPaused, 'plugin')} paused after failures',
      detail: 'See the plugins section for details.',
      section: AdminSection.plugins,
    ),
];

/// The row's second line: trouble outranks activity, which outranks the version.
String activitySummary({
  required List<ActivityEntry> problems,
  required List<ActivityEntry> rings,
  required String idle,
}) {
  if (problems.isNotEmpty) return problems.first.short;
  if (rings.isNotEmpty) return rings.map((ring) => ring.short).join(' · ');
  return idle;
}

class ServerActivity {
  ServerActivity() {
    final graphql = getIt<GraphqlService>();
    _activity = LiveQuery(
      graphql,
      feeds: [
        LiveFeed.of(
          GServerActivityUpdatesReq(
            (b) => b..fetchPolicy = FetchPolicy.NoCache,
          ),
          (_, data) => data.serverActivity,
        ),
      ],
      fetch: () async => (await graphql.run(
        GServerActivityReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      )).serverActivity,
      every: (_) => const Duration(seconds: 5),
    );
  }

  late final LiveQuery<GServerActivityFields> _activity;

  /// Not a dropped socket alone: the server didn't answer the fallback either.
  late final _unreachable = computed(
    () => _activity.polling.value && _activity.error.value != null,
  );

  late final problems = computed(() {
    final unreachable = _unreachable.value;
    final activity = _activity.data.value;
    return activityProblems(
      unreachable: unreachable,
      databaseHealthy: unreachable ? null : activity?.databaseHealthy,
      pluginsPaused: unreachable ? 0 : activity?.pluginsPaused ?? 0,
    );
  });

  late final rings = computed(() {
    final activity = _activity.data.value;
    if (_unreachable.value || activity == null) return const <ActivityEntry>[];
    final optimizing = activity.optimizing;
    return activityRings(
      scanning: [
        for (final scan in activity.scans)
          (
            library: scan.libraryName,
            run: switch (scan.run) {
              null => null,
              final run => (
                added: run.added,
                updated: run.updated,
                removed: run.removed,
              ),
            },
          ),
      ],
      streams: [
        for (final stream in activity.streams)
          (
            viewer: stream.viewer,
            title: stream.title,
            transcoding: stream.transcoding,
          ),
      ],
      optimizing: (
        running: optimizing.running,
        queued: optimizing.queued,
        progress: optimizing.progress,
      ),
      tasks: [
        for (final task in activity.tasks)
          if (task.run case final run?)
            (
              kind: task.kind.name,
              step: run.step?.name,
              stepDone: run.stepDone,
              stepTotal: run.stepTotal,
              done: run.done,
              waitingFor: run.waitingSince == null
                  ? null
                  : run.waitingFor?.name ?? 'HOST',
              work: switch (run.work) {
                null => null,
                final work => (
                  kind: work.kind.name,
                  title: work.title,
                  year: work.year,
                  seriesTitle: work.seriesTitle,
                  indexNumber: work.indexNumber,
                  indexEnd: work.indexEnd,
                  parentIndex: work.parentIndex,
                ),
              },
            ),
      ],
    );
  });

  late final summary = computed(() {
    final session = getIt<SessionService>();
    return activitySummary(
      problems: problems.value,
      rings: rings.value,
      idle: 'v${session.serverVersion.value} · ${session.serverBackend.value}',
    );
  });

  void dispose() => _activity.dispose();
}
