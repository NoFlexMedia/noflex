// SPDX-License-Identifier: AGPL-3.0-only
//
// Administration → Reports: what viewers say is wrong, open or resolved, by
// category and library. Each opens with what was captured, its thread, and
// the fixes its category points at.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/admin_problem_reports.req.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rollout.dart';
import '../reports/report_view.dart';
import '../reports/reports.dart';
import 'admin_controller.dart';
import 'admin_widgets.dart';

class ReportsSection extends StatefulWidget {
  const ReportsSection({super.key, required this.controller});
  final AdminController controller;

  @override
  State<ReportsSection> createState() => _ReportsSectionState();
}

class _ReportsSectionState extends State<ReportsSection> {
  final _status = signal<GProblemReportStatus?>(GProblemReportStatus.OPEN);
  final _category = signal<GProblemCategory?>(null);
  final _library = signal<String?>(null);
  late final Pager<ProblemReport> _pager;
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    _pager = Pager((after) async {
      final data = await getIt<GraphqlService>().run(
        GAdminProblemReportsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.status = _status.peek()
            ..vars.category = _category.peek()
            ..vars.library = _library.peek()
            ..vars.after = after,
        ),
      );
      final page = data.problemReports;
      return (
        List<ProblemReport>.of(page.nodes),
        page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null,
      );
    });
    // Every report is pushed to administrators; the list reads itself again
    // on each, so a new one joins it and a resolved one leaves Open.
    _stop = effect(() {
      getIt<ReportsService>().pushed.value;
      _status.value;
      _category.value;
      _library.value;
      untracked(() => unawaited(_pager.refresh()));
    });
  }

  @override
  void dispose() {
    _stop();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final items = _pager.items.value;
      final libraries =
          widget.controller.admin.data.value?.libraries.toList() ?? const [];
      final open = getIt<ReportsService>().openCount.value;
      final filters = Wrap(
        spacing: 10,
        runSpacing: 10,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          AdminSegments<String>(
            items: [
              (
                GProblemReportStatus.OPEN.name,
                open != null && open > 0 ? 'Open · $open' : 'Open',
              ),
              (GProblemReportStatus.RESOLVED.name, 'Resolved'),
              ('', 'All'),
            ],
            value: _status.value?.name ?? '',
            onChanged: (value) => _status.value = value.isEmpty
                ? null
                : GProblemReportStatus.valueOf(value),
          ),
          SizedBox(
            width: 210,
            child: AdminSelect<String>(
              options: [
                const NfOption('', 'Any problem'),
                for (final (category, label) in problemCategories)
                  NfOption(category.name, label),
              ],
              value: _category.value?.name ?? '',
              onChanged: (value) => _category.value = value.isEmpty
                  ? null
                  : GProblemCategory.valueOf(value),
            ),
          ),
          if (libraries.length > 1)
            SizedBox(
              width: 200,
              child: AdminSelect<String>(
                options: [
                  const NfOption('', 'Every library'),
                  for (final library in libraries)
                    NfOption(library.id, library.name),
                ],
                value: _library.value ?? '',
                onChanged: (value) =>
                    _library.value = value.isEmpty ? null : value,
              ),
            ),
        ],
      );
      final Widget body;
      if (items.isEmpty &&
          (_pager.loading.value || _pager.refreshes.value == 0)) {
        body = const ReportSkeletons();
      } else if (items.isEmpty && _pager.error.value != null) {
        body = NfState.error(
          title: 'Reports didn’t load',
          message: _pager.error.value.toString(),
          retry: () => unawaited(_pager.refresh()),
        );
      } else if (items.isEmpty) {
        final filtered = _category.value != null || _library.value != null;
        body = NfPanel(
          child: NfState(
            icon: PhosphorIconsRegular.flag,
            title: filtered
                ? 'No reports match'
                : _status.value == GProblemReportStatus.OPEN
                ? 'Nothing to look at'
                : 'No reports yet',
            message: filtered ? 'Try another problem or library.' : 'When viewers report a problem with a title or an episode, it lands here with what their player was doing.',
          ),
        );
      } else {
        body = Rollout(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (index, report) in items.indexed)
                Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: RolloutItem(
                    index: index,
                    child: ReportRow(
                      key: ValueKey(report.id),
                      report: report,
                      admin: true,
                    ),
                  ),
                ),
              if (_pager.hasMore.value)
                Center(
                  child: NfButton(
                    label: 'Show older',
                    size: NfButtonSize.small,
                    busy: _pager.loading.value,
                    onPressed: () => unawaited(_pager.loadMore()),
                  ),
                ),
            ],
          ),
        );
      }
      return AdminStack(children: [filters, body]);
    },
  );
}
