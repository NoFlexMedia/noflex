// SPDX-License-Identifier: AGPL-3.0-only
//
// Problem reports: whether the viewer may report, what each category reads
// as, what a report captures, the one report sheet, and reports as the server
// pushes them. The title page, its cards' menu, the player, the bell and
// Administration → Reports all go through here; the web's
// `$lib/reports.svelte.ts`.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/my_problem_reports.req.gql.dart';
import '../../graphql/queries/__generated__/open_problem_report_count.req.gql.dart';
import '../../graphql/queries/__generated__/open_problem_report_count_updates.req.gql.dart';
import '../../graphql/queries/__generated__/problem_report_updates.req.gql.dart';
import '../../graphql/queries/__generated__/request_policy.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/problem_report_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../utils/format.dart';
import 'report_sheet.dart';

typedef ProblemReport = GProblemReportFields;

/// The categories in the order the sheet offers them, with what each reads
/// as.
const problemCategories = [
  (GProblemCategory.VIDEO, 'Video'),
  (GProblemCategory.AUDIO, 'Audio'),
  (GProblemCategory.SUBTITLES, 'Subtitles'),
  (GProblemCategory.PLAYBACK, 'Won’t play'),
  (GProblemCategory.METADATA, 'Wrong title or details'),
  (GProblemCategory.OTHER, 'Other'),
];

String categoryName(GProblemCategory category) =>
    problemCategories.where((c) => c.$1 == category).firstOrNull?.$2 ??
    category.name;

/// How a stream was served, as the player's info panel says it.
String planName(GPlaybackPlanKind plan) => switch (plan) {
  GPlaybackPlanKind.DIRECT_PLAY => 'Direct play',
  GPlaybackPlanKind.REMUX => 'Remuxed',
  GPlaybackPlanKind.TRANSCODE_AUDIO => 'Audio transcoded',
  GPlaybackPlanKind.TRANSCODE_VIDEO => 'Video transcoded',
  GPlaybackPlanKind.TRANSCODE => 'Transcoded',
  _ => plan.name,
};

/// What a report is about and what came with it: the title, the version and
/// file, and from the player where the viewer was and what was playing.
class ReportTarget {
  const ReportTarget({
    required this.work,
    this.editionId,
    this.editionName,
    this.versionName,
    this.mediaFileId,
    this.positionMs,
    this.audio,
    this.subtitles,
    this.plan,
    this.reasons = const [],
  });

  final WorkSummary work;
  final String? editionId;

  /// Named only when it's one of several cuts.
  final String? editionName;

  /// The version as the title page names it ("4K HDR10").
  final String? versionName;
  final String? mediaFileId;
  final int? positionMs;

  /// The chosen tracks as the player names them; subtitles null when off.
  final String? audio;
  final String? subtitles;
  final GPlaybackPlanKind? plan;
  final List<GTranscodeReason> reasons;

  bool get fromPlayer => positionMs != null;

  /// What was captured, in one quiet line: "At 1:02:13 · English 5.1 ·
  /// English subtitles".
  String get captured => [
    if (positionMs case final at?) 'At ${timecode(at)}',
    ?audio,
    if (subtitles case final text?)
      '$text subtitles'
    else if (fromPlayer)
      'No subtitles',
    if (plan case final plan? when plan != GPlaybackPlanKind.DIRECT_PLAY)
      planName(plan),
    if (!fromPlayer) ?editionName,
    if (!fromPlayer) ?versionName,
  ].join(' · ');
}

/// The audio track a player names: its language or its own title, and its
/// channels ("English 5.1").
String audioTrackName({
  String? language,
  String? title,
  int? channels,
  required int index,
}) {
  final name = languageName(language);
  final own = title?.trim() ?? '';
  final base = name.isNotEmpty
      ? name
      : own.isNotEmpty
      ? own
      : 'Track ${index + 1}';
  final layout = channelsName(channels);
  return layout.isEmpty ? base : '$base $layout';
}

class ReportsService {
  ReportsService() {
    _policy = loadPolicy();
  }

  /// Pushed for as long as the viewer is signed in, from when something
  /// first follows reports: their own and those they joined, or every report
  /// for an administrator. While nothing can be pushed, their own open ones
  /// are read instead.
  late final LiveQuery<Map<String, ProblemReport>> _live = () {
    _following = true;
    final graphql = getIt<GraphqlService>();
    return LiveQuery<Map<String, ProblemReport>>(
      graphql,
      feeds: [
        LiveFeed.of(
          GProblemReportUpdatesReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
          (value, data) {
            final report = data.problemReportUpdates;
            return {...?value, report.id: report};
          },
        ),
      ],
      fetch: () async {
        final data = await graphql.run(
          GMyProblemReportsReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.status = GProblemReportStatus.OPEN,
          ),
        );
        return {
          for (final report in data.myProblemReports.nodes) report.id: report,
        };
      },
      every: (_) => const Duration(seconds: 30),
    );
  }();
  var _following = false;
  late final Future<void> _policy;

  /// Whether the viewer may report problems: their request policy says so,
  /// and they aren't a guest. Until it's read, they may not.
  final allowed = signal(false);

  /// Reports as the server last pushed them, by id. Lists of reports read
  /// themselves again whenever it changes.
  ReadonlySignal<Map<String, ProblemReport>?> get pushed => _live.data;

  late final LiveQuery<int> _openCount = LiveQuery(
    getIt<GraphqlService>(),
    feeds: [
      LiveFeed.of(
        GOpenProblemReportCountUpdatesReq(
          (b) => b..fetchPolicy = FetchPolicy.NoCache,
        ),
        (_, data) => data.openProblemReportCount,
      ),
    ],
    fetch: () async => (await getIt<GraphqlService>().run(
      GOpenProblemReportCountReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
    )).openProblemReportCount,
    every: (_) => const Duration(minutes: 1),
  );
  var _counting = false;

  /// How many reports are open, for Administration's list. Administrators
  /// only: asked for the first time something reads it.
  ReadonlySignal<int?> get openCount {
    _counting = true;
    return _openCount.data;
  }

  /// Read it again: at sign-in, and after an administrator changes the
  /// policy.
  Future<void> loadPolicy() async {
    if (getIt<SessionService>().viewer.peek()?.role == GUserRole.GUEST) {
      allowed.value = false;
      return;
    }
    try {
      final data = await getIt<GraphqlService>().run(
        GRequestPolicyReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      allowed.value = data.requestPolicy.reportProblems;
    } on Exception {
      // A server that's away: the action stays as it was, hidden at first.
    }
  }

  /// Whether [work] can be reported here: the home server's films, series
  /// and episodes, by a viewer allowed to. Waits for the policy the first
  /// time, so a menu opened at once still offers it.
  Future<bool> canReport(WorkSummary work) async {
    if (work.server != null ||
        !const {'MOVIE', 'SERIES', 'EPISODE'}.contains(work.kind)) {
      return false;
    }
    await _policy;
    return allowed.peek();
  }

  /// Remember a report the viewer just made or changed.
  void note(ProblemReport report) =>
      _live.data.value = {...?_live.data.peek(), report.id: report};

  /// Report a problem with [target].
  Future<void> openReport(ReportTarget target) =>
      getIt<NavService>().openSheet<void>((_) => ReportSheet(target: target));

  void dispose() {
    if (_following) _live.dispose();
    if (_counting) _openCount.dispose();
  }
}
