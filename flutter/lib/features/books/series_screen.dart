// SPDX-License-Identifier: AGPL-3.0-only
//
// A book series in its order, ebooks and audiobooks apart, offering to start
// it, carry on with the one in progress, or read the next one.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/book_series.data.gql.dart';
import '../../graphql/queries/__generated__/book_series.req.gql.dart';
import '../../graphql/queries/__generated__/book_series.var.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/watch_state.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import '../../widgets/work_grid.dart';
import '../browse/work_browser.dart';
import '../player/playback_service.dart';
import 'book_page.dart';
import 'books.dart';

void openBookSeries(String id, String name) => unawaited(
  getIt<NavService>().push(BookSeriesScreen(seriesId: id, name: name)),
);

class BookSeriesScreen extends StatefulWidget {
  const BookSeriesScreen({
    super.key,
    required this.seriesId,
    required this.name,
  });

  final String seriesId;
  final String name;

  @override
  State<BookSeriesScreen> createState() => _BookSeriesScreenState();
}

class _BookSeriesScreenState extends State<BookSeriesScreen> {
  late final Query<GBookSeriesData, GBookSeriesVars> _query = Query(
    getIt<GraphqlService>().client,
    GBookSeriesReq((b) => b.vars.id = widget.seriesId),
  );

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: NfPageBar(title: widget.name),
    body: SignalBuilder(
      builder: (context) {
        final data = _query.data.value;
        if (data == null) {
          if (_query.waiting.value) {
            return const Center(
              child: SizedBox.square(
                dimension: 22,
                child: CircularProgressIndicator(strokeWidth: 2),
              ),
            );
          }
          return NfState.error(
            title: 'This series didn’t load',
            message: _query.error.value?.toString(),
            retry: _query.refetch,
          );
        }
        final books = seriesOrder(data, widget.seriesId);
        final ebooks = [
          for (final book in books)
            if (isEbookKind(book.work.kind)) book,
        ];
        final audio = [
          for (final book in books)
            if (isAudiobookKind(book.work.kind)) book,
        ];
        final authors = credited([
          for (final node in [...?data.tag?.works.nodes])
            for (final credit in node.credits)
              (personId: credit.personId, name: credit.name, role: credit.role),
        ], 'Author');
        final gutter = context.gutter;
        return Rollout(
          child: CustomScrollView(
            slivers: [
              SliverPadding(
                padding: EdgeInsets.fromLTRB(gutter, 16, gutter, 4),
                sliver: SliverToBoxAdapter(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('SERIES', style: NfType.eyebrow),
                      const SizedBox(height: 4),
                      Text(widget.name, style: NfType.display),
                      const SizedBox(height: 6),
                      Text(
                        [
                          if (authors.isNotEmpty)
                            'by ${names(authors, max: 3)}',
                          '${books.length} ${books.length == 1 ? 'book' : 'books'}',
                        ].join(' · '),
                        style: nfText(14.5, color: NfColors.text2),
                      ),
                      const SizedBox(height: 16),
                      Wrap(
                        spacing: 10,
                        runSpacing: 10,
                        children: [
                          if (_next(ebooks) case final next?)
                            _Start(next: next),
                          if (_next(audio) case final next?) _Start(next: next),
                        ],
                      ),
                    ],
                  ),
                ),
              ),
              for (final (label, list) in [
                if (ebooks.isNotEmpty) ('Ebooks', ebooks),
                if (audio.isNotEmpty) ('Audiobooks', audio),
              ]) ...[
                if (ebooks.isNotEmpty && audio.isNotEmpty)
                  SliverPadding(
                    padding: EdgeInsets.fromLTRB(gutter, 24, gutter, 0),
                    sliver: SliverToBoxAdapter(child: NfSectionHead(label)),
                  ),
                SliverPadding(
                  padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 24),
                  sliver: SliverLayoutBuilder(
                    builder: (context, constraints) {
                      final columns = posterColumns(
                        constraints.crossAxisExtent,
                      );
                      return SliverGrid.builder(
                        gridDelegate: posterGridDelegate(
                          columns,
                          constraints.crossAxisExtent,
                        ),
                        itemCount: list.length,
                        itemBuilder: (context, index) => RolloutItem(
                          index: index,
                          child: WorkCard(
                            work: list[index].work,
                            meta: bookNumber(list[index].position).isEmpty
                                ? bookKindLabel(list[index].work.kind)
                                : bookNumber(list[index].position),
                          ),
                        ),
                      );
                    },
                  ),
                ),
              ],
            ],
          ),
        );
      },
    ),
  );

  /// The one in progress, else the first not yet finished.
  static ({WorkSummary work, bool started, bool first})? _next(
    List<({WorkSummary work, String? position})> books,
  ) {
    if (books.isEmpty) return null;
    final watch = getIt<WatchStateService>();
    for (final book in books) {
      final data = watch.of(book.work);
      if (!data.played &&
          ((data.positionMs ?? 0) > 0 || (data.bookProgress ?? 0) > 0)) {
        return (work: book.work, started: true, first: false);
      }
    }
    for (final (index, book) in books.indexed) {
      if (!watch.of(book.work).played) {
        return (work: book.work, started: false, first: index == 0);
      }
    }
    return null;
  }
}

class _Start extends StatelessWidget {
  const _Start({required this.next});
  final ({WorkSummary work, bool started, bool first}) next;

  @override
  Widget build(BuildContext context) {
    final audio = isAudiobookKind(next.work.kind);
    final verb = next.started
        ? (audio ? 'Resume' : 'Continue')
        : next.first
        ? (audio ? 'Start listening' : 'Start reading')
        : (audio ? 'Listen next' : 'Read next');
    return NfButton(
      label: '$verb: ${next.work.title}',
      icon: Icon(
        audio ? PhosphorIconsFill.headphones : PhosphorIconsFill.bookOpen,
      ),
      style: NfButtonStyle.light,
      onPressed: () => getIt<PlaybackService>().playWork(next.work),
    );
  }
}
