// SPDX-License-Identifier: AGPL-3.0-only
//
// A problem report as its followers and administrators read it: a row in a
// list, and the report itself with what was captured, its thread and a box
// to write in. Administrators get Play from here, the fixes its category
// points at, and Resolve or Reopen.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/comment_on_problem_report.req.gql.dart';
import '../../graphql/queries/__generated__/problem_report.req.gql.dart';
import '../../graphql/queries/__generated__/reopen_problem_report.req.gql.dart';
import '../../graphql/queries/__generated__/resolve_problem_report.req.gql.dart';
import '../../graphql/queries/__generated__/trigger_library_scan.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/problem_report_fields.data.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/user_avatar.dart';
import '../admin/admin_widgets.dart';
import '../detail/manage_sheet.dart';
import '../player/playback_service.dart';
import 'reports.dart';

IconData categoryIcon(GProblemCategory category) => switch (category) {
  GProblemCategory.VIDEO => PhosphorIconsRegular.monitorPlay,
  GProblemCategory.AUDIO => PhosphorIconsRegular.speakerHigh,
  GProblemCategory.SUBTITLES => PhosphorIconsRegular.subtitles,
  GProblemCategory.PLAYBACK => PhosphorIconsRegular.prohibit,
  GProblemCategory.METADATA => PhosphorIconsRegular.textAa,
  _ => PhosphorIconsRegular.question,
};

bool _isAdmin() => getIt<SessionService>().viewer.peek()?.isAdmin ?? false;

/// The report's work as the player and the title page take it.
WorkSummary? _workOf(ProblemReport report) => switch (report.work) {
  final work? => WorkSummary.fromCard(
    work,
    seriesId: work.seriesId,
    seriesTitle: work.seriesTitle,
  ),
  null => null,
};

/// One report in a list. [admin] names who reported it.
class ReportRow extends StatelessWidget {
  const ReportRow({
    super.key,
    required this.report,
    this.admin = false,
    this.focused = false,
  });

  final ProblemReport report;
  final bool admin;
  final bool focused;

  @override
  Widget build(BuildContext context) {
    final resolved = report.status == GProblemReportStatus.RESOLVED;
    final others = report.alsoReportedBy;
    final more = others == 1 ? '1 other' : '$others others';
    final who = admin
        ? [
            report.reportedBy?.name ?? 'Someone no longer here',
            if (others > 0) 'and $more',
          ].join(' ')
        : report.mine
        ? (others > 0 ? 'You and $more reported it' : 'You reported it')
        : 'You’re seeing it too';
    return NfPanel(
      onTap: () => unawaited(openReportDetail(report.id, seed: report)),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Container(
            width: 36,
            height: 36,
            decoration: BoxDecoration(
              color: focused ? NfColors.accentSoft : NfColors.surface2,
              borderRadius: BorderRadius.circular(NfRadii.s),
            ),
            child: Icon(
              categoryIcon(report.category),
              size: 18,
              color: resolved ? NfColors.text3 : NfColors.text,
            ),
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  report.title,
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(15, weight: 600),
                ),
                const SizedBox(height: 2),
                Text(
                  [
                    categoryName(report.category),
                    who,
                    ago(report.updatedAt),
                  ].join(' · '),
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: NfType.small,
                ),
                if (report.description case final said?) ...[
                  const SizedBox(height: 4),
                  Text(
                    said,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: NfType.caption,
                  ),
                ],
              ],
            ),
          ),
          const SizedBox(width: 10),
          Column(
            crossAxisAlignment: CrossAxisAlignment.end,
            children: [
              NfStatusChip.report(report.status.name),
              if (report.fileChanged && !resolved) ...[
                const SizedBox(height: 6),
                const NfChip('File changed', tone: ChipTone.neutral),
              ],
            ],
          ),
        ],
      ),
    );
  }
}

/// A list of report rows while they load.
class ReportSkeletons extends StatelessWidget {
  const ReportSkeletons({super.key});

  @override
  Widget build(BuildContext context) =>
      const NfSkeletonRows(count: 3, height: 64);
}

/// Open one report: its captured context, its thread and what can be done
/// with it. [seed] paints it while it's read again.
Future<void> openReportDetail(String id, {ProblemReport? seed}) =>
    getIt<NavService>().openSheet<void>(
      (_) => _ReportSheet(id: id, seed: seed),
      wide: true,
    );

class _ReportSheet extends StatefulWidget {
  const _ReportSheet({required this.id, this.seed});
  final String id;
  final ProblemReport? seed;

  @override
  State<_ReportSheet> createState() => _ReportSheetState();
}

class _ReportSheetState extends State<_ReportSheet> {
  late final _report = signal<ProblemReport?>(widget.seed);
  final _error = signal<String?>(null);
  final _sending = signal(false);
  final _comment = TextEditingController();
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    unawaited(_load());
    // Comments and decisions from anyone else arrive as they happen.
    _stop = effect(() {
      final pushed = getIt<ReportsService>().pushed.value?[widget.id];
      if (pushed != null) untracked(() => _report.value = pushed);
    });
  }

  @override
  void dispose() {
    _stop();
    _comment.dispose();
    super.dispose();
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GProblemReportReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.id = widget.id,
        ),
      );
      if (!mounted) return;
      final report = data.problemReport;
      if (report == null) {
        _error.value = 'This report is gone, or isn’t yours to see.';
      } else {
        _report.value = report;
      }
    } on Exception catch (cause) {
      if (mounted && _report.value == null) _error.value = cause.toString();
    }
  }

  void _took(ProblemReport report) {
    getIt<ReportsService>().note(report);
    if (mounted) _report.value = report;
  }

  Future<void> _send() async {
    final body = _comment.text.trim();
    if (body.isEmpty) return;
    _sending.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GCommentOnProblemReportReq(
          (b) => b.vars
            ..id = widget.id
            ..body = body,
        ),
      ),
    );
    if (!mounted) return;
    _sending.value = false;
    if (data == null) return;
    _comment.clear();
    _took(data.commentOnProblemReport);
  }

  Future<void> _decide(ProblemReport report) async {
    final decided = await getIt<NavService>().openSheet<ProblemReport>(
      (_) => _DecideSheet(report: report),
    );
    if (decided != null) _took(decided);
  }

  Future<void> _playFromHere(ProblemReport report) async {
    final work = _workOf(report);
    if (work == null) return;
    Navigator.of(context).pop();
    await getIt<PlaybackService>().playWork(
      work,
      editionId: report.edition?.id,
      mediaFileId: report.mediaFile?.id,
      positionMs: report.playback?.positionMs,
    );
  }

  Future<void> _scan(ProblemReport report) async {
    final library = report.work?.libraryId;
    if (library == null) return;
    await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GTriggerLibraryScanReq((b) => b.vars.id = library),
      ),
      success: 'Scanning its library again',
    );
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final report = _report.value;
      final admin = _isAdmin();
      if (report == null) {
        return AdminSheet(
          title: 'Problem report',
          footer: [
            NfButton(
              label: 'Close',
              onPressed: () => Navigator.of(context).pop(),
            ),
          ],
          child: _error.value != null
              ? Notice(_error.value!)
              : const NfSkeletonRows(count: 4, height: 28),
        );
      }
      final resolved = report.status == GProblemReportStatus.RESOLVED;
      final canPlay =
          report.work != null &&
          report.playback?.positionMs != null &&
          report.work!.kind != GWorkKind.SERIES;
      final files =
          report.category != GProblemCategory.METADATA &&
          report.category != GProblemCategory.OTHER;
      return AdminSheet(
        title: report.title,
        description:
            '${categoryName(report.category)} · reported ${ago(report.createdAt)}',
        footer: [
          if (canPlay)
            NfButton(
              label: 'Play from here',
              style: NfButtonStyle.surface,
              icon: const Icon(PhosphorIconsFill.play),
              onPressed: () => unawaited(_playFromHere(report)),
            ),
          if (admin && report.work != null) ...[
            if (report.category == GProblemCategory.METADATA)
              NfButton(
                label: 'Fix match',
                style: NfButtonStyle.surface,
                icon: const Icon(PhosphorIconsRegular.magnifyingGlass),
                onPressed: () => unawaited(openManageSheetFor(report.work!.id)),
              )
            else ...[
              if (files)
                NfButton(
                  label: 'Scan its library',
                  style: NfButtonStyle.ghost,
                  icon: const Icon(PhosphorIconsRegular.arrowsClockwise),
                  onPressed: () => unawaited(_scan(report)),
                ),
              NfButton(
                label: 'Manage title',
                style: NfButtonStyle.ghost,
                icon: const Icon(PhosphorIconsRegular.pencilSimple),
                onPressed: () => unawaited(openManageSheetFor(report.work!.id)),
              ),
            ],
          ],
          if (admin)
            NfButton(
              label: resolved ? 'Reopen' : 'Resolve',
              style: resolved ? NfButtonStyle.surface : NfButtonStyle.primary,
              icon: Icon(
                resolved
                    ? PhosphorIconsRegular.arrowCounterClockwise
                    : PhosphorIconsBold.check,
              ),
              onPressed: () => unawaited(_decide(report)),
            )
          else
            NfButton(
              label: 'Done',
              onPressed: () => Navigator.of(context).pop(),
            ),
        ],
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                NfStatusChip.report(
                  report.status.name,
                  size: NfChipSize.regular,
                ),
                if (report.alsoReportedBy > 0)
                  NfChip(
                    '${report.alsoReportedBy + 1} people see this',
                    size: NfChipSize.regular,
                    icon: PhosphorIconsBold.usersThree,
                  ),
              ],
            ),
            if (report.fileChanged) ...[
              const SizedBox(height: 14),
              const Notice(
                'The file has changed since this was reported',
                warn: true,
              ),
            ],
            const SizedBox(height: 16),
            _Captured(report: report, admin: admin),
            const SizedBox(height: 20),
            const FormHeading('Thread'),
            for (final entry in report.thread) _Entry(entry: entry),
            const SizedBox(height: 10),
            NfField(
              controller: _comment,
              hint: admin ? 'Write to whoever reported it' : 'Add a comment',
              maxLines: 3,
              textCapitalization: TextCapitalization.sentences,
            ),
            const SizedBox(height: 8),
            Align(
              alignment: Alignment.centerRight,
              child: NfButton(
                label: 'Send',
                size: NfButtonSize.small,
                icon: const Icon(PhosphorIconsRegular.paperPlaneRight),
                busy: _sending.value,
                onPressed: () => unawaited(_send()),
              ),
            ),
          ],
        ),
      );
    },
  );
}

/// What came with the report, as facts.
class _Captured extends StatelessWidget {
  const _Captured({required this.report, required this.admin});
  final ProblemReport report;
  final bool admin;

  @override
  Widget build(BuildContext context) {
    final playback = report.playback;
    final file = report.mediaFile;
    final reasons = playback?.reasons.map((r) => r.description).toList();
    final reporter = report.reportedBy;
    return Facts([
      if (admin)
        Fact(
          'Reported by',
          reporter?.name ?? 'Someone no longer here',
          child: reporter == null
              ? null
              : Row(
                  children: [
                    UserAvatar(
                      name: reporter.name,
                      avatarUrl: reporter.avatarUrl,
                      size: 20,
                    ),
                    const SizedBox(width: 6),
                    Flexible(
                      child: Text(
                        reporter.name,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(13.5, weight: 550),
                      ),
                    ),
                  ],
                ),
        ),
      Fact('When', formatDate(report.createdAt, time: true)),
      if (report.client != null || report.device != null)
        Fact('From', [?report.client, ?report.device].join(' · ')),
      if (playback?.positionMs case final at?) Fact('At', timecode(at)),
      if (playback?.audio case final audio?) Fact('Audio', audio),
      if (playback != null) Fact('Subtitles', playback.subtitles ?? 'Off'),
      if (playback?.plan case final plan?)
        Fact(
          'Played as',
          [
            planName(plan),
            if (reasons != null && reasons.isNotEmpty) reasons.join(', '),
          ].join(' — '),
          full: reasons != null && reasons.isNotEmpty,
        ),
      // A single cut is named Default, which tells nobody anything.
      if (report.edition case final edition? when edition.name != 'Default')
        Fact('Edition', edition.name),
      if (file != null && admin)
        Fact(
          'File',
          '${file.path}  ·  ${bytes(file.sizeBytes)}',
          mono: true,
          full: true,
        ),
    ]);
  }
}

/// One entry in the thread: a comment with who wrote it, or a step in the
/// report's life.
class _Entry extends StatelessWidget {
  const _Entry({required this.entry});
  final GProblemReportFields_thread entry;

  @override
  Widget build(BuildContext context) {
    final who = entry.mine ? 'You' : entry.author ?? 'Someone no longer here';
    final (verb, icon) = switch (entry.action) {
      GProblemReportAction.CREATED => (
        'reported it',
        PhosphorIconsRegular.flag,
      ),
      GProblemReportAction.JOINED => (
        entry.mine ? 'are seeing it too' : 'is seeing it too',
        PhosphorIconsRegular.usersThree,
      ),
      GProblemReportAction.RESOLVED => (
        'resolved it',
        PhosphorIconsRegular.checkCircle,
      ),
      GProblemReportAction.REOPENED => (
        'reopened it',
        PhosphorIconsRegular.arrowCounterClockwise,
      ),
      _ => (null, PhosphorIconsRegular.chatCircle),
    };
    final step = verb != null;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 7),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: const EdgeInsets.only(top: 2),
            child: Icon(
              icon,
              size: 16,
              color: entry.action == GProblemReportAction.RESOLVED
                  ? NfColors.success
                  : NfColors.text3,
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text.rich(
                  TextSpan(
                    children: [
                      TextSpan(text: who, style: nfText(13.5, weight: 650)),
                      if (entry.fromAdmin && !entry.mine)
                        TextSpan(
                          text: '  Administrator',
                          style: nfText(
                            11.5,
                            weight: 600,
                            color: NfColors.accent,
                          ),
                        ),
                      if (step) TextSpan(text: ' $verb', style: NfType.small),
                      TextSpan(
                        text: '  ${ago(entry.at)}',
                        style: NfType.caption,
                      ),
                    ],
                  ),
                ),
                if (entry.body case final body?) ...[
                  const SizedBox(height: 3),
                  SelectableText(body, style: nfText(14, height: 1.45)),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}

/// Resolving with a note its followers see, or reopening.
class _DecideSheet extends StatefulWidget {
  const _DecideSheet({required this.report});
  final ProblemReport report;

  @override
  State<_DecideSheet> createState() => _DecideSheetState();
}

class _DecideSheetState extends State<_DecideSheet> {
  final _note = TextEditingController();
  final _saving = signal(false);

  bool get _resolving => widget.report.status != GProblemReportStatus.RESOLVED;

  @override
  void dispose() {
    _note.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    final note = _note.text.trim();
    final id = widget.report.id;
    final graphql = getIt<GraphqlService>();
    _saving.value = true;
    final decided = await getIt<ToastService>().attempt(
      () async => _resolving
          ? (await graphql.run(
              GResolveProblemReportReq(
                (b) => b.vars
                  ..id = id
                  ..note = note.isEmpty ? null : note,
              ),
            )).resolveProblemReport
          : (await graphql.run(
              GReopenProblemReportReq(
                (b) => b.vars
                  ..id = id
                  ..note = note.isEmpty ? null : note,
              ),
            )).reopenProblemReport,
      success: _resolving ? 'Resolved' : 'Reopened',
    );
    if (!mounted) return;
    _saving.value = false;
    if (decided != null) Navigator.of(context).pop(decided);
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) => AdminSheet(
      title: _resolving ? 'Resolve this report' : 'Reopen this report',
      description: _resolving
          ? 'Whoever reported it and everyone seeing it too are told, with your note if you leave one.'
          : 'It goes back on the open list, and they’re told.',
      footer: [
        NfButton(
          label: 'Cancel',
          style: NfButtonStyle.ghost,
          onPressed: () => Navigator.of(context).pop(),
        ),
        NfButton(
          label: _resolving ? 'Resolve' : 'Reopen',
          style: NfButtonStyle.primary,
          busy: _saving.value,
          onPressed: () => unawaited(_submit()),
        ),
      ],
      child: NfField(
        controller: _note,
        label: _resolving ? 'What was done' : 'Why',
        hint: 'Optional — they see this',
        maxLines: 3,
        textCapitalization: TextCapitalization.sentences,
      ),
    ),
  );
}
