// SPDX-License-Identifier: AGPL-3.0-only
//
// The problems a viewer reported or is seeing too, under You → Reports, kept
// current by what the server pushes. Each opens with its thread, where they
// can write to the administrators.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/my_problem_reports.req.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rollout.dart';
import '../admin/admin_widgets.dart';
import 'report_view.dart';
import 'reports.dart';

class MyReportsList extends StatefulWidget {
  const MyReportsList({super.key});

  @override
  State<MyReportsList> createState() => _MyReportsListState();
}

class _MyReportsListState extends State<MyReportsList> {
  final _open = signal(true);
  late final Pager<ProblemReport> _pager;
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    _pager = Pager((after) async {
      final data = await getIt<GraphqlService>().run(
        GMyProblemReportsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.status = _open.peek() ? GProblemReportStatus.OPEN : null
            ..vars.after = after,
        ),
      );
      final page = data.myProblemReports;
      return (
        List<ProblemReport>.of(page.nodes),
        page.pageInfo.hasNextPage ? page.pageInfo.endCursor : null,
      );
    });
    // Each push reads the list again: a report made on another device, or
    // one an administrator resolved, shows as it is now.
    _stop = effect(() {
      getIt<ReportsService>().pushed.value;
      _open.value;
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
      final open = _open.value;
      final Widget body;
      if (items.isEmpty &&
          (_pager.loading.value || _pager.refreshes.value == 0)) {
        body = const ReportSkeletons();
      } else if (items.isEmpty && _pager.error.value != null) {
        body = NfState.error(
          title: 'Your reports didn’t load',
          message: _pager.error.value.toString(),
          retry: () => unawaited(_pager.refresh()),
        );
      } else if (items.isEmpty) {
        body = NfPanel(
          child: NfState(
            icon: PhosphorIconsRegular.flag,
            title: open ? 'Nothing open' : 'You haven’t reported anything',
            message: 'If something won’t play, looks or sounds wrong, or has the wrong details, choose Report a problem on its page or in the player’s settings.',
            actionLabel: open ? 'Show all reports' : null,
            onAction: open ? () => _open.value = false : null,
          ),
        );
      } else {
        body = Rollout(
          key: ValueKey(open),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (index, report) in items.indexed)
                Padding(
                  padding: const EdgeInsets.only(bottom: 10),
                  child: RolloutItem(
                    index: index,
                    child: ReportRow(key: ValueKey(report.id), report: report),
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
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Align(
            alignment: Alignment.centerLeft,
            child: AdminSegments<bool>(
              items: const [(true, 'Open'), (false, 'All')],
              value: open,
              onChanged: (value) => _open.value = value,
            ),
          ),
          const SizedBox(height: 16),
          body,
        ],
      );
    },
  );
}
