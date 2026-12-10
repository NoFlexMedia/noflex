// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:intl/intl.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/admin_background_tasks_updates.req.gql.dart';
import '../../graphql/queries/__generated__/admin_indexing.req.gql.dart';
import '../../graphql/queries/__generated__/admin_music_analysis.data.gql.dart';
import '../../graphql/queries/__generated__/admin_music_analysis.req.gql.dart';
import '../../graphql/queries/__generated__/admin_scanner_status_updates.req.gql.dart';
import '../../graphql/queries/__generated__/admin_search_index_updates.req.gql.dart';
import '../../graphql/queries/__generated__/cancel_library_scan.req.gql.dart';
import '../../graphql/queries/__generated__/trigger_library_scan.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/background_task_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/library_index_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/search_index_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';
import 'admin_activity.dart';
import 'admin_controller.dart';
import 'admin_format.dart';
import 'admin_libraries.dart';
import 'admin_widgets.dart';
import 'background_tasks.dart';
import 'embedding_settings.dart';

typedef _Entry = GLibraryIndexFields;

/// Each part has its own subscription, so any can arrive first.
typedef _Indexing = ({
  List<_Entry>? libraries,
  GSearchIndexFields? search,
  _Tasks? tasks,
});

typedef _Tasks = ({List<GBackgroundTaskFields> tasks, GPressureLevel pressure});

TaskRun? _taskRun(GBackgroundTaskFields task) {
  final run = task.run;
  if (run == null) return null;
  final work = run.work;
  return (
    kind: task.kind.name,
    step: run.step?.name,
    stepDone: run.stepDone,
    stepTotal: run.stepTotal,
    done: run.done,
    waitingFor: run.waitingSince == null
        ? null
        : run.waitingFor?.name ?? 'HOST',
    work: work == null
        ? null
        : (
            kind: work.kind.name,
            title: work.title,
            year: work.year,
            seriesTitle: work.seriesTitle,
            indexNumber: work.indexNumber,
            indexEnd: work.indexEnd,
            parentIndex: work.parentIndex,
          ),
  );
}

bool _working(GBackgroundTaskFields task) {
  final run = _taskRun(task);
  return run != null && isWorking(run);
}

DateTime? _lastAt(_Entry entry) =>
    entry.lastScan?.finishedAt ??
    entry.lastScan?.startedAt ??
    DateTime.tryParse(entry.scan.finishedAt ?? '');

bool _running(_Entry entry) =>
    entry.activeScan != null || entry.scan.state == GScanState.RUNNING;

class IndexingSection extends StatefulWidget {
  const IndexingSection({super.key, required this.controller});
  final AdminController controller;

  @override
  State<IndexingSection> createState() => _IndexingSectionState();
}

class _IndexingSectionState extends State<IndexingSection> {
  late final LiveQuery<_Indexing> _indexing;
  late final void Function() _stopCadence;
  Poller? _clock;
  bool? _clockBusy;
  final _now = signal(DateTime.now());
  final _starting = signal<String?>(null);
  final _stopping = signal<String?>(null);
  final _expanded = signal<Set<String>>(const {});

  @override
  void initState() {
    super.initState();
    final graphql = getIt<GraphqlService>();
    _indexing = LiveQuery(
      graphql,
      feeds: [
        LiveFeed.of(
          GAdminScannerStatusUpdatesReq(
            (b) => b..fetchPolicy = FetchPolicy.NoCache,
          ),
          (value, data) => (
            libraries: data.scannerStatus.toList(),
            search: value?.search,
            tasks: value?.tasks,
          ),
        ),
        LiveFeed.of(
          GAdminSearchIndexUpdatesReq(
            (b) => b..fetchPolicy = FetchPolicy.NoCache,
          ),
          (value, data) => (
            libraries: value?.libraries,
            search: data.searchIndexStatus,
            tasks: value?.tasks,
          ),
        ),
        LiveFeed.of(
          GAdminBackgroundTasksUpdatesReq(
            (b) => b..fetchPolicy = FetchPolicy.NoCache,
          ),
          (value, data) => (
            libraries: value?.libraries,
            search: value?.search,
            tasks: (
              tasks: data.serverActivity.tasks.toList(),
              pressure: data.serverActivity.pressure,
            ),
          ),
        ),
      ],
      fetch: () async {
        final data = await graphql.run(
          GAdminIndexingReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
        );
        return (
          libraries: data.scannerStatus.toList(),
          search: data.searchIndexStatus,
          tasks: (
            tasks: data.serverActivity.tasks.toList(),
            pressure: data.serverActivity.pressure,
          ),
        );
      },
      // Quick while a scan runs, so its counts move; idly otherwise.
      every: (value) => _cadence(_busy(value)),
    );
    _stopCadence = effect(() {
      final busy = _busy(_indexing.data.value);
      untracked(() => _setClock(busy));
    });
  }

  static bool _busy(_Indexing? value) =>
      (value?.libraries?.any(_running) ?? false) ||
      (value?.tasks?.tasks.any(_working) ?? false);

  static Duration _cadence(bool busy) =>
      Duration(milliseconds: busy ? 2500 : 15000);

  /// Moves the elapsed and next-scan times, at the pace the fallback polls.
  void _setClock(bool busy) {
    if (_clockBusy == busy) return;
    _clockBusy = busy;
    _clock?.cancel();
    _clock = Poller(() => _now.value = DateTime.now(), _cadence(busy));
  }

  @override
  void dispose() {
    _stopCadence();
    _clock?.cancel();
    _indexing.dispose();
    super.dispose();
  }

  Future<void> _scan(_Entry entry) async {
    _starting.value = entry.library.id;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GTriggerLibraryScanReq((b) => b.vars.id = entry.library.id),
      ),
      success: 'Scanning ${entry.library.name}',
    );
    if (!mounted) return;
    _starting.value = null;
    if (done != null) {
      _now.value = DateTime.now();
      _indexing.refetch();
      widget.controller.libraryContentChanged();
    }
  }

  /// Only a scan started by hand or on schedule can be cancelled; a
  /// watcher's rescan shows as active but stops with the watcher.
  Future<void> _cancel(_Entry entry) async {
    _stopping.value = entry.library.id;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GCancelLibraryScanReq((b) => b.vars.id = entry.library.id),
      ),
      success: 'Cancelled scanning ${entry.library.name}',
    );
    if (!mounted) return;
    _stopping.value = null;
    if (done != null) {
      _indexing.refetch();
      widget.controller.libraryContentChanged();
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final data = _indexing.data.value;
      final entries = data?.libraries;
      final error = _indexing.error.value;
      if (entries == null) {
        if (error == null) return const NfSkeletonRows();
        return NfState.error(
          title: 'Couldn’t read indexing state',
          message: error.toString(),
          retry: _indexing.refetch,
        );
      }
      final search = data?.search;
      final tasks = data?.tasks;
      return AdminStack(
        children: [
          if (tasks != null && tasks.tasks.isNotEmpty) _tasksPanel(tasks),
          _MusicAnalysis(tasks: tasks?.tasks ?? const []),
          if (entries.isEmpty)
            const NfState(
              icon: PhosphorIconsRegular.books,
              title: 'No libraries',
              message: 'Create a library on the Libraries tab; its scans, watcher and schedule show up here.',
            ),
          for (final entry in entries) _entryPanel(entry),
          if (search != null) _searchPanel(search),
        ],
      );
    },
  );

  Widget _tasksPanel(_Tasks tasks) {
    final running = tasks.tasks.where(_working).length;
    return AccountPanel(
      icon: PhosphorIconsRegular.gear,
      title: 'Background work',
      detail: 'What the server does with new files after a scan. A title still finding details is waiting on Metadata.',
      child: AdminStack(
        children: [
          Wrap(
            children: [
              running > 0
                  ? NfChip(
                      '$running running',
                      tone: ChipTone.progress,
                      leading: const ChipSpinner(),
                    )
                  : const NfChip('All caught up', tone: ChipTone.success),
            ],
          ),
          for (final task in tasks.tasks)
            _TaskCard(task: task, pressure: tasks.pressure, now: _now.value),
        ],
      ),
    );
  }

  Widget _entryPanel(_Entry entry) {
    final library = entry.library;
    final now = _now.value;
    final running = _running(entry);
    final last = _lastAt(entry);
    final next = nextScan(
      schedule: library.config.scanSchedule.name,
      last: last,
      now: now,
    );
    final startedAt =
        entry.activeScan?.startedAt ??
        DateTime.tryParse(entry.scan.startedAt ?? '');
    final (scanLabel, scanTone) = running
        ? (
            'Scanning ${startedAt == null ? '' : timecode(now.difference(startedAt).inMilliseconds)}',
            ChipTone.progress,
          )
        : entry.scan.state == GScanState.FAILED
        ? ('Last scan failed', ChipTone.danger)
        : entry.scan.state == GScanState.CANCELLED
        ? ('Last scan cancelled', ChipTone.warning)
        : last != null
        ? ('Indexed', ChipTone.success)
        : ('Never scanned', ChipTone.neutral);
    final watcher = entry.watcher;
    final (
      watcherLabel,
      watcherTone,
      watcherDetail,
    ) = !library.config.watchEnabled
        ? (
            'Off',
            ChipTone.neutral,
            'Filesystem watching is disabled for this library.',
          )
        : watcher.state == GWatcherState.ACTIVE
        ? (
            'Watching',
            ChipTone.success,
            watcher.since == null ? '' : 'Since ${stamp(watcher.since)}',
          )
        : watcher.state == GWatcherState.FAILED
        ? (
            'Failed',
            ChipTone.danger,
            watcher.error ?? 'The watcher couldn’t start.',
          )
        : (
            'Not running',
            ChipTone.warning,
            'Watching is enabled but no watcher is running.',
          );
    final failedStarted = _expanded.value.contains(library.id);
    final active = entry.activeScan;
    final done = entry.lastScan;
    return AccountPanel(
      icon: libraryKindIcon(library.kind),
      title: library.name,
      detail:
          '${titleCase(library.kind.name)} · ${plural(library.paths.length, 'folder')}',
      child: AdminStack(
        children: [
          Wrap(
            spacing: 8,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              NfChip(
                scanLabel,
                tone: scanTone,
                leading: running ? const ChipSpinner() : null,
              ),
              if (entry.scan.state == GScanState.RUNNING)
                NfButton(
                  label: 'Cancel scan',
                  size: NfButtonSize.small,
                  busy: _stopping.value == library.id,
                  icon: const Icon(PhosphorIconsRegular.stopCircle),
                  onPressed: _stopping.value == library.id
                      ? null
                      : () => unawaited(_cancel(entry)),
                )
              else
                NfButton(
                  label: 'Scan now',
                  size: NfButtonSize.small,
                  busy: _starting.value == library.id,
                  icon: const Icon(PhosphorIconsRegular.arrowsClockwise),
                  onPressed: running ? null : () => unawaited(_scan(entry)),
                ),
            ],
          ),
          Facts([
            Fact(
              'Schedule',
              scheduleLabels[library.config.scanSchedule.name] ??
                  library.config.scanSchedule.name,
            ),
            Fact(
              'Next scan',
              '',
              child: Tooltip(
                message: next.detail,
                child: Text(next.label, style: nfText(13.5, weight: 550)),
              ),
            ),
            Fact(
              'Last scan',
              last == null ? 'Never' : relative(last, now: now),
            ),
            Fact(
              'Watcher',
              '',
              child: Tooltip(
                message: watcherDetail,
                child: NfChip(watcherLabel, tone: watcherTone),
              ),
            ),
          ]),
          if (watcher.state == GWatcherState.FAILED && watcher.error != null)
            Notice(watcher.error!),
          if (entry.scan.state == GScanState.FAILED && entry.scan.error != null)
            Notice(
              'Scan failed ${relative(DateTime.tryParse(entry.scan.finishedAt ?? ''))}: ${entry.scan.error}',
            ),
          if (active != null)
            _RunCard(
              heading: 'Running now',
              counts:
                  '${active.added} added so far · ${active.failures} failed',
              live: true,
            ),
          if (done != null)
            _RunCard(
              heading: 'Last completed run',
              counts:
                  '${done.added} added · ${done.updated} updated · ${done.removed} removed · ${done.failures} failed',
              when: [
                stamp(done.finishedAt),
                if (done.startedAt != null && done.finishedAt != null)
                  'took ${timecode(done.finishedAt!.difference(done.startedAt!).inMilliseconds)}',
              ].join(' · '),
            ),
          Text('Folders', style: nfText(13.5, weight: 600)),
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final root in entry.roots)
                Padding(
                  padding: const EdgeInsets.symmetric(vertical: 4),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(
                        children: [
                          Expanded(
                            child: SelectableText(
                              root.path,
                              style: NfType.mono,
                            ),
                          ),
                          const SizedBox(width: 8),
                          root.readable
                              ? const NfChip('Readable', tone: ChipTone.success)
                              : NfChip(
                                  root.exists
                                      ? (root.isDir
                                            ? 'Unreadable'
                                            : 'Not a folder')
                                      : 'Missing',
                                  tone: ChipTone.danger,
                                ),
                        ],
                      ),
                      if (root.error != null && !root.readable)
                        Text(
                          root.error!,
                          style: nfText(12, color: NfColors.danger),
                        ),
                    ],
                  ),
                ),
            ],
          ),
          if (entry.failureCount > 0) ...[
            Row(
              children: [
                Expanded(
                  child: Text.rich(
                    TextSpan(
                      children: [
                        TextSpan(
                          text: 'Files that failed  ',
                          style: nfText(13.5, weight: 600),
                        ),
                        TextSpan(
                          text:
                              '${entry.failureCount} since the server started',
                          style: NfType.caption,
                        ),
                      ],
                    ),
                  ),
                ),
                NfButton(
                  label: failedStarted ? 'Hide' : 'Show',
                  style: NfButtonStyle.ghost,
                  size: NfButtonSize.small,
                  onPressed: () => _expanded.value = failedStarted
                      ? ({..._expanded.value}..remove(library.id))
                      : {..._expanded.value, library.id},
                ),
              ],
            ),
            if (failedStarted)
              for (final failed in entry.recentFailures)
                Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SelectableText(
                      failed.path,
                      style: NfType.mono.copyWith(fontSize: 12),
                    ),
                    Text(
                      '${failed.stage.replaceFirst('scan: ', '')}${failed.error == null ? '' : ' — ${failed.error}'} · ${relative(failed.at)}',
                      style: NfType.caption,
                    ),
                  ],
                ),
          ],
        ],
      ),
    );
  }

  Widget _searchPanel(GSearchIndexFields search) {
    final remote = search.remoteHost;
    final namespace = search.namespace;
    return AccountPanel(
      icon: PhosphorIconsRegular.magnifyingGlass,
      title: 'Search index',
      detail: remote != null
          ? 'Vector embeddings for hybrid search, computed by the API at $remote.'
          : 'Vector embeddings for hybrid search, computed on this server while it’s idle.',
      child: AdminStack(
        children: [
          Align(
            alignment: Alignment.centerLeft,
            child: namespace == null
                ? const NfChip('No embedder', tone: ChipTone.warning)
                : search.pendingWorks > 0
                ? const NfChip('Backfilling', tone: ChipTone.progress)
                : const NfChip('Up to date', tone: ChipTone.success),
          ),
          if (namespace != null)
            Facts([
              if (remote != null)
                Fact('Endpoint', remote, mono: true)
              else ...[
                Fact(
                  'Plugin',
                  search.embedderPlugins.isEmpty
                      ? '—'
                      : search.embedderPlugins.first,
                  mono: true,
                ),
                Fact(
                  'Running on',
                  search.inferenceDevice ?? 'Not loaded yet',
                  mono: true,
                ),
              ],
              Fact('Model', search.modelId ?? '—', mono: true),
              Fact('Namespace', namespace, mono: true),
              Fact('Dimensions', '${search.dimensions ?? '—'}'),
              Fact(
                'Waiting for vectors',
                '${search.pendingWorks}${search.pendingIsLowerBound ? '+' : ''} titles',
                color: search.pendingWorks > 0 ? NfColors.warning : null,
              ),
            ])
          else
            Text(
              'Search falls back to lexical matching. Install an embedder plugin or use an embeddings API to enable vector and hybrid search.',
              style: NfType.small,
            ),
          EmbeddingSettings(
            onChanged: _indexing.refetch,
            onOpenAcceleration: () =>
                widget.controller.open(AdminSection.acceleration),
          ),
        ],
      ),
    );
  }
}

class _TaskCard extends StatelessWidget {
  const _TaskCard({
    required this.task,
    required this.pressure,
    required this.now,
  });

  final GBackgroundTaskFields task;
  final GPressureLevel pressure;
  final DateTime now;

  @override
  Widget build(BuildContext context) {
    final label = taskLabels[task.kind.name] ?? titleCase(task.kind.name);
    final run = _working(task) ? task.run : null;
    final summary = run == null ? null : _taskRun(task)!;
    final last = task.lastRun;
    final waitingSince = run?.waitingSince;
    final waitingFor = summary?.waitingFor;
    // Waiting on a scan or another sweep is the order things go in, not
    // trouble.
    final (state, tone) = run == null
        ? ('Idle', ChipTone.neutral)
        : waitingFor == 'HOST'
        ? ('Held back', ChipTone.warning)
        : waitingFor != null
        ? ('Queued', ChipTone.neutral)
        : ('Running', ChipTone.progress);
    final progress = summary == null
        ? ''
        : stepProgress(summary.stepDone, summary.stepTotal);
    final total = run?.stepTotal;
    final work = summary?.work;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(NfRadii.m),
        border: Border.all(
          color: run != null ? NfColors.accentSoft : NfColors.line,
        ),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 6,
        children: [
          Wrap(
            alignment: WrapAlignment.spaceBetween,
            crossAxisAlignment: WrapCrossAlignment.center,
            spacing: 8,
            runSpacing: 6,
            children: [
              Text(label, style: nfText(14, weight: 600)),
              NfChip(state, tone: tone),
            ],
          ),
          if (run != null) ...[
            Text(
              [
                stepLabels[run.step?.name] ?? 'Looking for work',
                if (progress.isNotEmpty) progress,
              ].join(' · '),
              style: nfText(13.5, color: NfColors.text2),
            ),
            if (total != null && total > 0)
              Meter(
                pct: ratio(run.stepDone, total),
                warn: 101,
                bad: 101,
                thin: true,
                label: '${stepLabels[run.step?.name] ?? label} progress',
              ),
            if (work != null)
              Text(
                'Now on ${workLabel(work)}',
                style: nfText(13, color: NfColors.text2),
              ),
            if (waitingFor == 'SCAN')
              Text(
                'Waiting for the library scan to finish, so titles are in before the work on them.',
                style: NfType.caption,
              )
            else if (waitingFor == 'TURN')
              Text(
                'Waiting its turn: one task reads media files at a time, episode thumbnails and film art first.',
                style: NfType.caption,
              )
            else if (waitingSince != null)
              Notice(
                'Held back for ${timecode(now.difference(waitingSince).inMilliseconds.clamp(0, 1 << 62))} while the host is busy${pressure == GPressureLevel.NORMAL ? '' : ' (${pressure.name.toLowerCase()} pressure)'}. If it stays busy, one item at a time still goes through.',
                warn: true,
              ),
            Text(
              [
                'Started ${relative(run.startedAt, now: now)}',
                '${run.done} done',
                if (run.failed > 0) '${run.failed} failed',
              ].join(' · '),
              style: NfType.caption,
            ),
          ] else if (last != null)
            Text(
              [
                'Last run ${relative(last.finishedAt, now: now)}',
                '${last.done} done',
                if (last.failed > 0) '${last.failed} failed',
                'took ${timecode(last.finishedAt.difference(last.startedAt).inMilliseconds)}',
              ].join(' · '),
              style: NfType.caption,
            )
          else
            Text(taskAbout[task.kind.name] ?? '', style: NfType.caption),
        ],
      ),
    );
  }
}

class _RunCard extends StatelessWidget {
  const _RunCard({
    required this.heading,
    required this.counts,
    this.when,
    this.live = false,
  });

  final String heading;
  final String counts;
  final String? when;
  final bool live;

  @override
  Widget build(BuildContext context) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
    decoration: BoxDecoration(
      color: live ? NfColors.accentSoft : NfColors.surface,
      borderRadius: BorderRadius.circular(NfRadii.m),
      border: Border.all(color: live ? NfColors.accentSoft : NfColors.line),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(heading.toUpperCase(), style: NfType.eyebrow),
        const SizedBox(height: 4),
        Text(counts, style: nfText(13.5, color: NfColors.text2)),
        if (when != null) ...[
          const SizedBox(height: 2),
          Text(when!, style: NfType.caption),
        ],
      ],
    ),
  );
}

/// How far music's sweeps have got, as "N of M": sound per track, loudness
/// and waveforms per file. The counts aren't pushed, so they're read again
/// as [tasks] (the background tasks, which are) move, at most every few
/// seconds; nothing shows without music.
class _MusicAnalysis extends StatefulWidget {
  const _MusicAnalysis({required this.tasks});
  final List<GBackgroundTaskFields> tasks;

  @override
  State<_MusicAnalysis> createState() => _MusicAnalysisState();
}

class _MusicAnalysisState extends State<_MusicAnalysis> {
  static const _gap = Duration(seconds: 3);
  static final _count = NumberFormat.decimalPattern();
  final _counts = signal<GAdminMusicAnalysisData_musicAnalysisProgress?>(null);
  String? _beat;
  DateTime _last = DateTime.fromMillisecondsSinceEpoch(0);
  Timer? _timer;

  @override
  void initState() {
    super.initState();
    _follow();
  }

  @override
  void didUpdateWidget(_MusicAnalysis old) {
    super.didUpdateWidget(old);
    _follow();
  }

  @override
  void dispose() {
    _timer?.cancel();
    super.dispose();
  }

  /// Reads again when a music task's run has moved since the last read.
  void _follow() {
    final beat = [
      for (final task in widget.tasks)
        if (task.kind.name.startsWith('MUSIC_'))
          '${task.kind.name}:${task.run?.done}:${task.lastRun?.finishedAt}',
    ].join('|');
    if (beat == _beat) return;
    _beat = beat;
    _timer?.cancel();
    final wait = _last.add(_gap).difference(DateTime.now());
    _timer = Timer(wait.isNegative ? Duration.zero : wait, _read);
  }

  Future<void> _read() async {
    _last = DateTime.now();
    try {
      final data = await getIt<GraphqlService>().run(
        GAdminMusicAnalysisReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      );
      if (mounted) _counts.value = data.musicAnalysisProgress;
    } on Exception {
      // The next move reads again.
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final counts = _counts.value;
      if (counts == null || counts.tracks == 0) return const SizedBox.shrink();
      final rows = [
        (
          'Sound',
          'Heard by the sound model, for radios, Sonic Adventure and moods',
          counts.sonicAnalysed,
          counts.tracks,
          'tracks',
        ),
        (
          'Loudness',
          'Measured for leveling and sweet fades',
          counts.loudnessMeasured,
          counts.trackFiles,
          'files',
        ),
        (
          'Waveforms',
          'Read for the seek bar’s waveform',
          counts.waveformsRead,
          counts.trackFiles,
          'files',
        ),
      ];
      final complete = rows.every((row) => row.$3 >= row.$4);
      // Short of done but idle is a sweep waiting (a model to download, or
      // turned off), not one running.
      final running = widget.tasks.any(
        (task) => task.kind.name.startsWith('MUSIC_') && _working(task),
      );
      return AccountPanel(
        icon: PhosphorIconsRegular.musicNotes,
        title: 'Music analysis',
        detail:
            'What the server has worked out about every track across the '
            'music libraries.',
        child: AdminStack(
          children: [
            if (complete || running)
              Wrap(
                children: [
                  complete
                      ? const NfChip('All caught up', tone: ChipTone.success)
                      : const NfChip('In progress', tone: ChipTone.progress),
                ],
              ),
            for (final (label, about, done, of, noun) in rows)
              Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  Row(
                    children: [
                      Expanded(
                        child: Text(label, style: nfText(14, weight: 600)),
                      ),
                      Text(
                        '${_count.format(done)} of ${_count.format(of)} $noun',
                        style: nfText(13, color: NfColors.text2),
                      ),
                    ],
                  ),
                  const SizedBox(height: 6),
                  Meter(
                    pct: ratio(done, of),
                    warn: 101,
                    bad: 101,
                    thin: true,
                    label: '$label: $done of $of $noun',
                  ),
                  const SizedBox(height: 4),
                  Text(about, style: NfType.caption),
                ],
              ),
          ],
        ),
      );
    },
  );
}
