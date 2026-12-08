// SPDX-License-Identifier: AGPL-3.0-only
//
// Reporting a problem with a title or an episode: what kind, what the viewer
// sees, and what was captured on its own. When someone already reported the
// same problem, it offers to add to their report instead.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/open_problem_report.data.gql.dart';
import '../../graphql/queries/__generated__/open_problem_report.req.gql.dart';
import '../../graphql/queries/__generated__/report_problem.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../admin/admin_widgets.dart';
import 'reports.dart';

typedef _Open = GOpenProblemReportData_openProblemReport;

class ReportSheet extends StatefulWidget {
  const ReportSheet({super.key, required this.target});
  final ReportTarget target;

  @override
  State<ReportSheet> createState() => _ReportSheetState();
}

class _ReportSheetState extends State<ReportSheet> {
  final _description = TextEditingController();
  final _category = signal<GProblemCategory?>(null);

  /// The open report of the chosen category, which this would join.
  final _open = signal<_Open?>(null);
  final _checking = signal(false);
  final _saving = signal(false);

  /// Only the newest check answers: picking another category meanwhile
  /// outdates the one before.
  var _check = 0;

  @override
  void dispose() {
    _description.dispose();
    super.dispose();
  }

  Future<void> _pick(GProblemCategory category) async {
    final check = ++_check;
    batch(() {
      _category.value = category;
      _open.value = null;
      _checking.value = true;
    });
    try {
      final data = await getIt<GraphqlService>().run(
        GOpenProblemReportReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.work = widget.target.work.id
            ..vars.category = category,
        ),
      );
      if (!mounted || check != _check) return;
      _open.value = data.openProblemReport;
    } on Exception {
      // Without the check it's filed as usual, and the server joins it to an
      // open report all the same.
    } finally {
      if (mounted && check == _check) _checking.value = false;
    }
  }

  Future<void> _submit() async {
    final category = _category.value;
    if (category == null) return;
    final target = widget.target;
    final text = _description.text.trim();
    _saving.value = true;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GReportProblemReq((b) {
          b.vars.input
            ..workId = target.work.id
            ..editionId = target.editionId
            ..mediaFileId = target.mediaFileId
            ..category = category
            ..description = text.isEmpty ? null : text;
          if (target.fromPlayer) {
            b.vars.input.playback
              ..positionMs = target.positionMs
              ..audio = target.audio
              ..subtitles = target.subtitles
              ..plan = target.plan
              ..reasons = ListBuilder(target.reasons);
          }
        }),
      ),
    );
    if (!mounted) return;
    _saving.value = false;
    if (data == null) return;
    final result = data.reportProblem;
    getIt<ReportsService>().note(result.report);
    getIt<ToastService>().show(
      result.joined
          ? 'Added to the report. You’ll hear when it’s resolved.'
          : 'Reported. You’ll hear when it’s resolved.',
      kind: ToastKind.success,
    );
    Navigator.of(context).pop();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final target = widget.target;
      final category = _category.value;
      final open = _open.value;
      final captured = target.captured;
      return AdminSheet(
        title: 'Report a problem',
        description: target.work.title,
        footer: [
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            onPressed: () => Navigator.of(context).pop(),
          ),
          NfButton(
            label: open != null ? 'Add to the report' : 'Report',
            style: NfButtonStyle.primary,
            busy: _saving.value,
            onPressed: category == null || _checking.value
                ? null
                : () => unawaited(_submit()),
          ),
        ],
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text(
              'What’s wrong?',
              style: nfText(13, weight: 600, color: NfColors.text2),
            ),
            const SizedBox(height: 10),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final (value, label) in problemCategories)
                  NfChip(
                    label,
                    selected: value == category,
                    onTap: () => unawaited(_pick(value)),
                    size: NfChipSize.regular,
                  ),
              ],
            ),
            if (open != null) ...[
              const SizedBox(height: 16),
              _AlreadyReported(open: open),
            ],
            const SizedBox(height: 16),
            NfField(
              controller: _description,
              label: open != null ? 'What you’re seeing' : 'Tell us more',
              hint: 'Optional',
              maxLines: 3,
              textCapitalization: TextCapitalization.sentences,
            ),
            if (captured.isNotEmpty) ...[
              const SizedBox(height: 12),
              Row(
                children: [
                  const Icon(
                    PhosphorIconsRegular.info,
                    size: 14,
                    color: NfColors.text3,
                  ),
                  const SizedBox(width: 6),
                  Expanded(
                    child: Text(
                      captured,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: NfType.caption,
                    ),
                  ),
                ],
              ),
            ],
          ],
        ),
      );
    },
  );
}

/// Someone reported this already: joining is what submitting does now.
class _AlreadyReported extends StatelessWidget {
  const _AlreadyReported({required this.open});
  final _Open open;

  @override
  Widget build(BuildContext context) {
    final others = open.alsoReportedBy;
    return Container(
      padding: const EdgeInsets.all(14),
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(NfRadii.m),
        border: Border.all(color: NfColors.line),
      ),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const Padding(
            padding: EdgeInsets.only(top: 1),
            child: Icon(
              PhosphorIconsRegular.usersThree,
              size: 18,
              color: NfColors.accent,
            ),
          ),
          const SizedBox(width: 10),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  open.following
                      ? 'You’ve reported this already. Add what you’re seeing now?'
                      : 'Someone already reported this. Add what you’re seeing?',
                  style: nfText(14, weight: 600),
                ),
                if (open.description case final said?) ...[
                  const SizedBox(height: 4),
                  Text('“$said”', style: NfType.small),
                ],
                if (!open.following) ...[
                  const SizedBox(height: 4),
                  Text(
                    others > 0
                        ? 'You’ll follow it with ${others + 1} others, and hear when it’s resolved.'
                        : 'You’ll follow it too, and hear when it’s resolved.',
                    style: NfType.caption,
                  ),
                ],
              ],
            ),
          ),
        ],
      ),
    );
  }
}
