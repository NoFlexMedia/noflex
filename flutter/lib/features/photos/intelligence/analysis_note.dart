// SPDX-License-Identifier: AGPL-3.0-only
//
// What the server's models can't do yet for what a page shows, as the web's
// `AnalysisNote.svelte`: not set up on this server, downloading its model,
// still going through the
// viewer's photos, or unable to read some. It says nothing once they've all
// been read, so an empty page means there's nothing to find.

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:intl/intl.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/photo_analysis.req.gql.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../widgets/nf_state.dart';

/// What finds people and pets.
const peopleKinds = {'FACES', 'PETS'};

/// What a search reads.
const searchedKinds = {'SEMANTIC', 'TEXT', 'LABELS', 'PLACES'};

/// One kind of analysis, as `photoAnalysis` answers. Kinds are by name, so
/// one this app doesn't know yet passes through rather than failing.
@immutable
class AnalysisRow {
  const AnalysisRow({
    required this.kind,
    required this.available,
    this.analysed = 0,
    this.failed = 0,
    this.pending = 0,
    this.downloading = false,
  });

  final String kind;
  final bool available;

  /// It can't run yet because the server is downloading its model.
  final bool downloading;
  final int analysed;
  final int failed;
  final int pending;
}

/// What the note says for some kinds.
@immutable
class AnalysisSummary {
  const AnalysisSummary({
    this.missing = const [],
    this.fetching = const [],
    this.pending = 0,
    this.total = 0,
    this.failed = 0,
    this.unavailable = false,
  });

  /// Kinds that can't run on this server, to name.
  final List<String> missing;

  /// Kinds whose models the server is downloading, to name.
  final List<String> fetching;

  /// Photos still to read, of [total], by the furthest behind.
  final int pending;
  final int total;

  /// Photos that couldn't be read.
  final int failed;

  /// None of the kinds asked about can run here.
  final bool unavailable;

  bool get says =>
      missing.isNotEmpty || fetching.isNotEmpty || pending > 0 || failed > 0;
}

/// The note for [kinds] from [rows]. With [quiet], the page says itself
/// that none of them can run, and the note leaves that out.
AnalysisSummary summarizeAnalysis(
  List<AnalysisRow>? rows,
  Set<String> kinds, {
  bool quiet = false,
}) {
  final shown = [
    for (final row in rows ?? const <AnalysisRow>[])
      if (kinds.contains(row.kind)) row,
  ];
  final running = [
    for (final row in shown)
      if (row.available) row,
  ];
  // A model on its way isn't "not set up".
  final unavailable =
      shown.isNotEmpty &&
      running.isEmpty &&
      !shown.any((row) => row.downloading);
  int most(int Function(AnalysisRow row) of) =>
      running.fold(0, (most, row) => of(row) > most ? of(row) : most);
  return AnalysisSummary(
    missing: quiet && unavailable
        ? const []
        : [
            for (final row in shown)
              if (!row.available && !row.downloading) row.kind,
          ],
    fetching: [
      for (final row in shown)
        if (!row.available && row.downloading) row.kind,
    ],
    pending: most((row) => row.pending),
    total: most((row) => row.analysed + row.failed + row.pending),
    failed: most((row) => row.failed),
    unavailable: unavailable,
  );
}

const _names = {
  'SEMANTIC': 'Searching by what’s in a photo',
  'FACES': 'Finding faces',
  'PETS': 'Finding pets',
  'TEXT': 'Reading text',
  'LABELS': 'Labelling photos',
  'PLACES': 'Naming places',
  'DUPLICATES': 'Finding duplicates',
};

/// "Finding faces and finding pets", as a sentence starts.
String _list(List<String> kinds) {
  final names = [
    for (final (i, kind) in kinds.indexed)
      i == 0
          ? _names[kind] ?? 'Reading photos'
          : (_names[kind] ?? 'Reading photos').toLowerCase(),
  ];
  if (names.length == 1) return names.single;
  return '${names.sublist(0, names.length - 1).join(', ')} and ${names.last}';
}

/// The note's lines; the one marked [pending] has the meter under it.
List<({String text, bool pending})> analysisLines(AnalysisSummary summary) {
  final count = NumberFormat.decimalPattern();
  final missing = summary.missing;
  final one = missing.length == 1;
  final fetching = summary.fetching;
  final oneFetching = fetching.length == 1;
  return [
    if (fetching.isNotEmpty)
      (
        pending: false,
        text:
            '${_list(fetching)} ${oneFetching ? 'is' : 'are'} getting ready: '
            'the server is downloading '
            '${oneFetching ? 'its model' : 'their models'}. Your photos are '
            'gone through once ${oneFetching ? 'it’s' : 'they’re'} here.',
      ),
    if (missing.isNotEmpty)
      (
        pending: false,
        text:
            '${_list(missing)} ${one ? 'isn’t' : 'aren’t'} set up on this server: '
            '${one ? 'its model isn’t' : 'their models aren’t'} installed. An '
            'administrator can see what’s missing under Administration → '
            'Photos.',
      ),
    if (summary.pending > 0)
      (
        pending: true,
        text:
            'Still going through your photos: '
            '${count.format(summary.total - summary.pending)} of '
            '${count.format(summary.total)} read. More turns up as it goes.',
      ),
    if (summary.failed > 0)
      (
        pending: false,
        text:
            '${count.format(summary.failed)} '
            '${summary.failed == 1 ? 'photo couldn’t' : 'photos couldn’t'} be '
            'read, so ${summary.failed == 1 ? 'it’s' : 'they’re'} left out.',
      ),
  ];
}

/// Every kind's progress; null when the server couldn't say, or said
/// something this app can't read, so the note says nothing rather than
/// break the page.
Future<List<AnalysisRow>?> loadAnalysis() async {
  try {
    final data = await getIt<GraphqlService>().run(
      GPhotoAnalysisReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
    );
    return [
      for (final row in data.photoAnalysis)
        AnalysisRow(
          kind: row.kind.name,
          available: row.available,
          analysed: row.analysed,
          failed: row.failed,
          pending: row.pending,
          downloading: row.downloading,
        ),
    ];
  } on Object {
    return null;
  }
}

class AnalysisNote extends StatelessWidget {
  const AnalysisNote({super.key, required this.summary});

  final AnalysisSummary summary;

  @override
  Widget build(BuildContext context) {
    if (!summary.says) return const SizedBox.shrink();
    final lines = analysisLines(summary);
    return Semantics(
      liveRegion: true,
      child: ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 640),
        child: NfPanel(
          padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 12),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              for (final (i, (:text, :pending)) in lines.indexed) ...[
                if (i > 0) const SizedBox(height: 8),
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Padding(
                      padding: const EdgeInsets.only(top: 2),
                      child: Icon(
                        pending
                            ? PhosphorIconsRegular.hourglassMedium
                            : PhosphorIconsRegular.warning,
                        size: 16,
                        color: NfColors.text3,
                      ),
                    ),
                    const SizedBox(width: 8),
                    Expanded(child: Text(text, style: NfType.small)),
                  ],
                ),
                if (pending) ...[
                  const SizedBox(height: 8),
                  NfProgressBar(
                    value: summary.total == 0
                        ? 0
                        : (summary.total - summary.pending) / summary.total,
                  ),
                ],
              ],
            ],
          ),
        ),
      ),
    );
  }
}
