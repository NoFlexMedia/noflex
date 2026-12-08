// SPDX-License-Identifier: AGPL-3.0-only
//
// A book's or an audiobook's title page. It leads with the cover rather than
// a backdrop, square for an audiobook, and says what a reader looks for: its
// series and place in it, who wrote and who reads it, the printing or the
// recording, its files, an audiobook's chapters, the same book in its other
// format and the rest of its series in order.

import 'dart:async';
import 'dart:ui' show ImageFilter;

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/book_extras.data.gql.dart';
import '../../graphql/queries/__generated__/book_extras.req.gql.dart';
import '../../graphql/queries/__generated__/book_extras.var.gql.dart';
import '../../graphql/queries/__generated__/book_series.data.gql.dart';
import '../../graphql/queries/__generated__/book_series.req.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../services/watch_state.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../utils/images.dart';
import '../../widgets/artwork.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/poster_flight.dart';
import '../../widgets/rail.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import '../detail/attributions.dart';
import '../detail/work_detail_controller.dart';
import '../discover/person_screen.dart';
import '../downloads/downloads_service.dart';
import '../player/playback_service.dart';
import 'audiobook_player.dart';
import 'audiobook_service.dart';
import 'book_files.dart';
import 'books.dart';
import 'reader/reader_screen.dart';
import 'series_screen.dart';

/// What the book page reads beyond any title's.
class BookExtras {
  BookExtras(WorkSummary work)
    : query = Query(
        getIt<GraphqlService>().clientFor(work.server),
        GBookExtrasReq((b) => b.vars.id = work.id),
      ),
      server = work.server {
    _stop = effect(() {
      final place = query.data.value?.work?.bookSeries.firstOrNull;
      if (place != null && _askedSeries != place.series.id) {
        _askedSeries = place.series.id;
        untracked(() => unawaited(_loadSeries(place.series.id)));
      }
    });
  }

  final Query<GBookExtrasData, GBookExtrasVars> query;
  final ServerRef? server;
  late final void Function() _stop;
  String? _askedSeries;

  /// The first series' books in order, with their places.
  final series = signal<List<({WorkSummary work, String? position})>>(const []);

  Future<void> _loadSeries(String id) async {
    try {
      final data = await getIt<GraphqlService>().run(
        GBookSeriesReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.id = id,
        ),
        server: server,
      );
      series.value = seriesOrder(data, id, server: server);
    } on Exception {
      // The page stands without it.
    }
  }

  void dispose() {
    _stop();
    query.dispose();
  }
}

/// A series' books in reading order: by place, then title.
List<({WorkSummary work, String? position})> seriesOrder(
  GBookSeriesData data,
  String seriesId, {
  ServerRef? server,
}) {
  final books = [
    for (final node in [...?data.tag?.works.nodes])
      (
        work: WorkSummary.fromCard(node, server: server),
        position: node.bookSeries
            .where((place) => place.series.id == seriesId)
            .firstOrNull
            ?.position,
      ),
  ];
  books.sort((a, b) {
    final order = positionValue(a.position)
        .compareTo(positionValue(b.position));
    return order != 0 ? order : a.work.title.compareTo(b.work.title);
  });
  return books;
}

class BookPage extends StatefulWidget {
  const BookPage({super.key, required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  State<BookPage> createState() => _BookPageState();
}

class _BookPageState extends State<BookPage> {
  late final _extras = BookExtras(widget.work);

  @override
  void dispose() {
    _extras.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final page = _Page(
        controller: widget.controller,
        extras: _extras,
        work: widget.work,
        wide: constraints.maxWidth >= 760,
      );
      return Stack(
        fit: StackFit.expand,
        children: [
          // The cover, blurred into the page's light.
          Positioned(
            top: 0,
            left: 0,
            right: 0,
            height: 420 + MediaQuery.paddingOf(context).top,
            // Clipped, or the blur's spill past the mask's box shows as a band.
            child: ClipRect(
              child: ShaderMask(
                shaderCallback: (rect) => const LinearGradient(
                  begin: Alignment.topCenter,
                  end: Alignment.bottomCenter,
                  colors: [Color(0x66FFFFFF), Colors.transparent],
                ).createShader(rect),
                blendMode: BlendMode.dstIn,
                child: ImageFiltered(
                  imageFilter: ImageFilter.blur(
                    sigmaX: 50,
                    sigmaY: 50,
                    tileMode: TileMode.decal,
                  ),
                  child: Artwork(work: widget.work, radius: 0),
                ),
              ),
            ),
          ),
          page,
        ],
      );
    },
  );
}

class _Page extends StatelessWidget {
  const _Page({
    required this.controller,
    required this.extras,
    required this.work,
    required this.wide,
  });

  final WorkDetailController controller;
  final BookExtras extras;
  final WorkSummary work;
  final bool wide;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final top = MediaQuery.paddingOf(context).top + 64;
    final audio = isAudiobookKind(work.kind);
    final cover = _Cover(work: work, flight: controller.flight, square: audio);
    final info = _Info(controller: controller, extras: extras, work: work);
    final body = _Body(controller: controller, extras: extras, work: work);
    if (!wide) {
      return ListView(
        padding: EdgeInsets.fromLTRB(gutter, top, gutter, 48),
        children: [
          Center(
            child: SizedBox(width: audio ? 220 : 180, child: cover),
          ),
          const SizedBox(height: 24),
          info,
          body,
        ],
      );
    }
    final coverWidth = (MediaQuery.sizeOf(context).width * 0.22).clamp(
      200.0,
      300.0,
    );
    return ListView(
      padding: EdgeInsets.fromLTRB(gutter, top, gutter, 48),
      children: [
        Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(width: coverWidth, child: cover),
            const SizedBox(width: 40),
            Expanded(
              child: Align(
                alignment: Alignment.topLeft,
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 820),
                  child: info,
                ),
              ),
            ),
          ],
        ),
        body,
      ],
    );
  }
}

class _Cover extends StatelessWidget {
  const _Cover({
    required this.work,
    required this.flight,
    required this.square,
  });

  final WorkSummary work;
  final PosterFlight? flight;
  final bool square;

  @override
  Widget build(BuildContext context) => AspectRatio(
    aspectRatio: square ? 1 : 2 / 3,
    child: DecoratedBox(
      decoration: BoxDecoration(
        borderRadius: BorderRadius.circular(NfRadii.l),
        boxShadow: const [
          BoxShadow(
            color: Color(0xCC000000),
            offset: Offset(0, 22),
            blurRadius: 50,
            spreadRadius: -18,
          ),
        ],
      ),
      child: PosterHero(
        tag: flight?.tag,
        work: work,
        kind: ArtKind.poster,
        radius: NfRadii.l,
        previewWidth: flight?.width,
      ),
    ),
  );
}

List<({String personId, String name, String? role})> _creditsOf(
  WorkDetailController controller,
) => [
  for (final credit in [...?controller.query.data.value?.work?.credits])
    (personId: credit.personId, name: credit.name, role: credit.role),
];

class _Info extends SignalWidget {
  const _Info({
    required this.controller,
    required this.extras,
    required this.work,
  });

  final WorkDetailController controller;
  final BookExtras extras;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final edition = controller.edition.value;
    final book = edition?.book;
    final credits = _creditsOf(controller);
    final authors = credited(credits, 'Author');
    final narrators = credited(credits, 'Narrator');
    final places =
        extras.query.data.value?.work?.bookSeries.toList() ?? const [];
    final audio = isAudiobookKind(work.kind);
    final length = edition?.runtimeMs ?? work.runtimeMs;
    final meta = [
      work.year?.toString() ?? '',
      if (audio && length != null && length > 0) bookLength(length),
      if (!audio && book?.pageCount != null) '${book!.pageCount} pages',
      languageName(book?.language),
      formatLabel(book?.format),
    ].where((part) => part.isNotEmpty).join(' · ');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text.rich(
          TextSpan(
            text: bookKindLabel(work.kind).toUpperCase(),
            children: [
              for (final place in places) ...[
                const TextSpan(text: ' · '),
                WidgetSpan(
                  alignment: PlaceholderAlignment.baseline,
                  baseline: TextBaseline.alphabetic,
                  child: InkWell(
                    onTap: work.server != null
                        ? null
                        : () => openBookSeries(
                            place.series.id,
                            place.series.display,
                          ),
                    child: Text(
                      seriesLine(
                        place.position,
                        place.series.display,
                      ).toUpperCase(),
                      style: NfType.eyebrow.copyWith(color: NfColors.accent),
                    ),
                  ),
                ),
              ],
            ],
          ),
          style: NfType.eyebrow,
        ),
        const SizedBox(height: 6),
        Text(work.title, style: NfType.display),
        if ((book?.subtitle ?? '').isNotEmpty) ...[
          const SizedBox(height: 4),
          Text(book!.subtitle!, style: nfText(17, color: NfColors.text2)),
        ],
        const SizedBox(height: 10),
        if (authors.isNotEmpty)
          _People(prefix: 'by ', people: authors, server: work.server),
        if (narrators.isNotEmpty)
          _People(prefix: 'Read by ', people: narrators, server: work.server),
        const SizedBox(height: 8),
        Wrap(
          spacing: 10,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            if (work.communityRating != null)
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const Icon(
                    PhosphorIconsFill.star,
                    size: 14,
                    color: NfColors.warning,
                  ),
                  const SizedBox(width: 4),
                  Text(
                    work.communityRating!.toStringAsFixed(1),
                    style: nfText(14, weight: 600, color: NfColors.warning),
                  ),
                ],
              ),
            if (meta.isNotEmpty)
              Text(meta, style: nfText(14, weight: 550, color: NfColors.text2)),
            if (book?.abridged == true)
              const NfChip(
                'Abridged',
                shape: NfChipShape.square,
                look: NfChipLook.outline,
              ),
            if (book?.dramatized == true)
              const NfChip(
                'Full cast',
                shape: NfChipShape.square,
                look: NfChipLook.outline,
              ),
          ],
        ),
        const SizedBox(height: 18),
        _Actions(controller: controller, work: work),
        _Overview(controller: controller),
      ],
    );
  }
}

class _People extends StatelessWidget {
  const _People({required this.prefix, required this.people, this.server});

  final String prefix;
  final List<BookPerson> people;
  final ServerRef? server;

  @override
  Widget build(BuildContext context) {
    final style = nfText(15, color: NfColors.text2);
    final link = nfText(15, weight: 600, color: NfColors.text);
    return Padding(
      padding: const EdgeInsets.only(bottom: 2),
      child: Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text(prefix, style: style),
          for (var i = 0; i < people.length; i++) ...[
            if (i > 0)
              Text(i == people.length - 1 ? ' and ' : ', ', style: style),
            InkWell(
              // A linked server's people aren't this one's tags.
              onTap: server != null
                  ? null
                  : () => openPerson(tagId: people[i].id, name: people[i].name),
              child: Text(people[i].name, style: link),
            ),
          ],
        ],
      ),
    );
  }
}

class _Actions extends SignalWidget {
  const _Actions({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final watch = getIt<WatchStateService>().of(work);
    final words = markWords(work.kind);
    final audio = isAudiobookKind(work.kind);
    final books = getIt<AudiobookService>();
    final busy = audio
        ? books.preparing.value == work.id
        : readerOpening.value == work.id;
    final edition = controller.edition.value;
    final length = edition?.runtimeMs ?? work.runtimeMs ?? 0;
    final at = watch.played ? 0 : watch.positionMs ?? 0;
    final progress = audio
        ? (length > 0 && at > 0 ? (at / length).clamp(0.0, 1.0) : 0.0)
        : readFraction(
                played: watch.played,
                bookProgress: watch.bookProgress,
              ) ??
              0.0;
    final playing = books.book.value?.work.id == work.id;
    final files = controller.filesByEdition.value[edition?.id] ?? const [];
    final readableHere =
        audio ||
        files.any((file) => readable(fileFormat(file.path, file.container)));
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Wrap(
          spacing: 10,
          runSpacing: 10,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            if (playing)
              NfButton(
                label: books.playing.value ? 'Playing' : 'Paused',
                icon: Icon(
                  books.playing.value
                      ? PhosphorIconsFill.speakerHigh
                      : PhosphorIconsFill.pause,
                ),
                style: NfButtonStyle.light,
                size: NfButtonSize.large,
                onPressed: openAudiobookPlayer,
              )
            else
              NfButton(
                label: bookActionLabel(work, watch),
                icon: Icon(
                  audio
                      ? PhosphorIconsFill.headphones
                      : PhosphorIconsFill.bookOpen,
                ),
                style: NfButtonStyle.light,
                size: NfButtonSize.large,
                busy: busy,
                onPressed: edition == null || !readableHere
                    ? null
                    : () => getIt<PlaybackService>().playWork(
                        work,
                        editionId: edition.id,
                      ),
              ),
            if (audio && !playing && at > 30000)
              NfIconButton.glass(
                icon: PhosphorIconsRegular.clockCounterClockwise,
                label: 'Start from the beginning',
                onPressed: () => getIt<PlaybackService>().playWork(
                  work,
                  editionId: edition?.id,
                  fromStart: true,
                ),
              ),
            NfIconButton.glass(
              icon: watch.favorite
                  ? PhosphorIconsFill.heart
                  : PhosphorIconsRegular.heart,
              label: watch.favorite
                  ? 'Remove from favorites'
                  : 'Add to favorites',
              color: watch.favorite ? NfColors.heart : NfColors.text,
              onPressed: controller.toggleFavorite,
            ),
            NfIconButton.glass(
              icon: watch.played
                  ? PhosphorIconsFill.checkCircle
                  : PhosphorIconsRegular.check,
              label: watch.played ? words.undo : words.done,
              color: watch.played ? NfColors.accent : NfColors.text,
              onPressed: controller.togglePlayed,
            ),
            if (controller.downloadsAllowed.value || _onDevice)
              _DownloadButton(controller: controller, work: work),
          ],
        ),
        if (progress > 0 && !playing)
          Padding(
            padding: const EdgeInsets.only(top: 8),
            child: Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                SizedBox(
                  width: 130,
                  child: NfProgressBar(value: progress, height: 3),
                ),
                const SizedBox(width: 10),
                Text(
                  audio
                      ? timeLeft(length - at)
                      : '${(progress * 100).floor()}% read',
                  style: NfType.caption,
                ),
              ],
            ),
          ),
        if (!readableHere && files.isNotEmpty)
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Text(
              '${formatLabel(fileFormat(files.first.path, files.first.container))} doesn’t open here. Download it to read it in another app.',
              style: NfType.small,
            ),
          ),
      ],
    );
  }

  bool get _onDevice => getIt<DownloadsService>().itemsFor(work.id).isNotEmpty;
}

class _DownloadButton extends SignalWidget {
  const _DownloadButton({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final items = getIt<DownloadsService>().itemsFor(work.id);
    if (items.isEmpty) {
      return NfIconButton.glass(
        icon: PhosphorIconsRegular.downloadSimple,
        label: 'Download',
        onPressed: controller.edition.value == null
            ? null
            : () => downloadBook(
                work,
                editionId: controller.edition.value!.id,
                chapters: [
                  for (final chapter in [
                    ...?controller.edition.value?.chapters,
                  ])
                    BookChapter(chapter.positionMs, chapter.title),
                ],
              ),
      );
    }
    final done = items.every((item) => item.isFinished);
    if (done) {
      return NfIconButton.glass(
        icon: PhosphorIconsFill.checkCircle,
        color: NfColors.success,
        label: 'Downloaded. Tap to remove.',
        onPressed: () async {
          final confirmed = await confirmAction(
            title: 'Remove this download?',
            message: isAudiobookKind(work.kind)
                ? 'It’ll need downloading again to listen offline.'
                : 'It’ll need downloading again to read offline.',
            confirmLabel: 'Remove',
            danger: true,
          );
          if (!confirmed) return;
          for (final item in items) {
            await getIt<DownloadsService>().remove(item);
          }
        },
      );
    }
    final progress =
        items.fold(
          0.0,
          (sum, item) => sum + (item.isFinished ? 1 : item.progress),
        ) /
        items.length;
    return SizedBox.square(
      dimension: 50,
      child: Stack(
        alignment: Alignment.center,
        children: [
          CircularProgressIndicator(
            value: progress > 0 ? progress : null,
            strokeWidth: 2.5,
            color: NfColors.accent,
            backgroundColor: NfColors.surface3,
          ),
          const Icon(
            PhosphorIconsRegular.downloadSimple,
            size: 18,
            color: NfColors.text2,
          ),
        ],
      ),
    );
  }
}

class _Overview extends SignalWidget {
  const _Overview({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final overview = controller.query.data.value?.work?.overview;
    if (overview == null || overview.isEmpty) return const SizedBox.shrink();
    final expanded = controller.overviewExpanded.value;
    return Padding(
      padding: const EdgeInsets.only(top: 18),
      child: InkWell(
        onTap: () => controller.overviewExpanded.value = !expanded,
        child: AnimatedSize(
          duration: NfMotion.base,
          alignment: Alignment.topCenter,
          child: Text(
            overview,
            maxLines: expanded ? null : 6,
            overflow: expanded ? TextOverflow.visible : TextOverflow.ellipsis,
            style: NfType.bodyMuted,
          ),
        ),
      ),
    );
  }
}

class _Body extends StatelessWidget {
  const _Body({
    required this.controller,
    required this.extras,
    required this.work,
  });

  final WorkDetailController controller;
  final BookExtras extras;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      _Editions(controller: controller, work: work),
      if (isAudiobookKind(work.kind))
        _Chapters(controller: controller, work: work),
      _Files(controller: controller, work: work),
      _Details(controller: controller, extras: extras, work: work),
      _OtherFormats(extras: extras, work: work),
      _Series(extras: extras, work: work),
      SignalBuilder(
        builder: (_) => WorkAttributions(
          credits:
              controller.query.data.value?.work?.attributions.toList() ??
              const [],
          server: controller.server?.origin,
        ),
      ),
    ],
  );
}

/// An ebook's printings, or an audiobook's recordings by who reads them.
class _Editions extends SignalWidget {
  const _Editions({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final editions = controller.editions.value;
    if (editions.length < 2) return const SizedBox.shrink();
    final audio = isAudiobookKind(work.kind);
    return _Section(
      title: audio ? 'Recordings' : 'Editions',
      child: Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          for (final edition in editions)
            NfChip(
              edition.book?.editionTitle ?? edition.name,
              detail: audio
                  ? (edition.runtimeMs == null
                        ? null
                        : bookLength(edition.runtimeMs!))
                  : [
                      if (edition.book?.publisher != null)
                        edition.book!.publisher!,
                      if (edition.book?.releaseDate != null)
                        bookDate(edition.book!.releaseDate).split(' ').last,
                    ].join(' · '),
              selected: controller.edition.value?.id == edition.id,
              onTap: () => controller.chooseEdition(edition.id),
              size: NfChipSize.regular,
            ),
        ],
      ),
    );
  }
}

class _Chapters extends SignalWidget {
  const _Chapters({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final edition = controller.edition.value;
    final chapters = [
      for (final chapter in [...?edition?.chapters])
        BookChapter(chapter.positionMs, chapter.title),
    ]..sort((a, b) => a.positionMs.compareTo(b.positionMs));
    if (chapters.isEmpty) return const SizedBox.shrink();
    final books = getIt<AudiobookService>();
    final here = books.book.value?.work.id == work.id;
    final current = here ? books.chapterIndex.value : -1;
    final total = edition?.runtimeMs ?? work.runtimeMs ?? 0;
    return _Section(
      title: 'Chapters',
      detail: '${chapters.length}',
      child: _Expandable(
        count: chapters.length,
        builder: (shown) => Column(
          children: [
            for (var index = 0; index < shown; index++)
              _ChapterRow(
                index: index,
                chapter: chapters[index],
                span: chapterSpan(chapters, index, total),
                playing: index == current,
                onTap: () => getIt<PlaybackService>().playWork(
                  work,
                  editionId: edition?.id,
                  positionMs: chapters[index].positionMs,
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _ChapterRow extends StatelessWidget {
  const _ChapterRow({
    required this.index,
    required this.chapter,
    required this.span,
    required this.playing,
    required this.onTap,
  });

  final int index;
  final BookChapter chapter;
  final ({int start, int end}) span;
  final bool playing;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => InkWell(
    onTap: onTap,
    borderRadius: BorderRadius.circular(NfRadii.s),
    child: Container(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 11),
      decoration: BoxDecoration(
        color: playing ? NfColors.accentSoft : null,
        borderRadius: BorderRadius.circular(NfRadii.s),
      ),
      child: Row(
        children: [
          SizedBox(
            width: 30,
            child: playing
                ? const Icon(
                    PhosphorIconsFill.speakerHigh,
                    size: 15,
                    color: NfColors.accent,
                  )
                : Text(
                    '${index + 1}',
                    style: NfType.caption.copyWith(
                      fontFeatures: NfType.tabular,
                    ),
                  ),
          ),
          Expanded(
            child: Text(
              chapterTitle(chapter, index),
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: nfText(
                14,
                weight: playing ? 650 : 500,
                color: playing ? NfColors.accent : NfColors.text,
              ),
            ),
          ),
          Text(
            timecode(span.start),
            style: NfType.caption.copyWith(fontFeatures: NfType.tabular),
          ),
        ],
      ),
    ),
  );
}

/// The first few, then all of them on asking.
class _Expandable extends StatefulWidget {
  const _Expandable({required this.count, required this.builder});
  final int count;
  final Widget Function(int shown) builder;

  @override
  State<_Expandable> createState() => _ExpandableState();
}

class _ExpandableState extends State<_Expandable> {
  static const _first = 8;
  final _all = signal(false);

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (_) {
      final all = _all.value || widget.count <= _first + 2;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          widget.builder(all ? widget.count : _first),
          if (!all)
            Padding(
              padding: const EdgeInsets.only(top: 6),
              child: NfButton(
                label: 'Show all ${widget.count}',
                style: NfButtonStyle.ghost,
                size: NfButtonSize.small,
                onPressed: () => _all.value = true,
              ),
            ),
        ],
      );
    },
  );
}

/// The edition's files: what each is, with Read and Download.
class _Files extends SignalWidget {
  const _Files({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final edition = controller.edition.value;
    final files = controller.filesByEdition.value[edition?.id] ?? const [];
    if (files.isEmpty) return const SizedBox.shrink();
    final audio = isAudiobookKind(work.kind);
    if (audio) {
      final size = files.fold(0, (sum, file) => sum + file.sizeBytes);
      final parts = files.map((file) => file.partIndex).toSet().length;
      return _Section(
        title: 'Files',
        child: Text(
          [
            formatLabel(fileFormat(files.first.path, files.first.container)),
            parts == 1 ? 'One file' : '$parts parts',
            bytes(size),
          ].where((part) => part.isNotEmpty).join(' · '),
          style: NfType.small,
        ),
      );
    }
    final ordered = readingOrder(
      files.toList(),
      (file) => fileFormat(file.path, file.container),
    );
    return _Section(
      title: files.length == 1 ? 'File' : 'Formats',
      child: Column(
        children: [
          for (final file in ordered)
            Padding(
              padding: const EdgeInsets.only(bottom: 8),
              child: Container(
                padding: const EdgeInsets.fromLTRB(14, 10, 8, 10),
                decoration: BoxDecoration(
                  color: NfColors.surface,
                  borderRadius: BorderRadius.circular(NfRadii.m),
                  border: Border.all(color: NfColors.line),
                ),
                child: Row(
                  children: [
                    const Icon(
                      PhosphorIconsRegular.fileText,
                      size: 20,
                      color: NfColors.text2,
                    ),
                    const SizedBox(width: 12),
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        children: [
                          Text(
                            formatLabel(fileFormat(file.path, file.container)),
                            style: nfText(14, weight: 650),
                          ),
                          Text(
                            '${bytes(file.sizeBytes)} · ${file.path.split('/').last}',
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: NfType.caption,
                          ),
                        ],
                      ),
                    ),
                    if (readable(fileFormat(file.path, file.container)))
                      NfButton(
                        label: 'Read',
                        size: NfButtonSize.small,
                        onPressed: () => openReader(
                          work,
                          editionId: edition?.id,
                          fileId: file.id,
                        ),
                      ),
                    if (controller.downloadsAllowed.value) ...[
                      const SizedBox(width: 6),
                      NfIconButton(
                        icon: PhosphorIconsRegular.downloadSimple,
                        iconSize: 18,
                        label:
                            'Download ${formatLabel(fileFormat(file.path, file.container))}',
                        onPressed: () => downloadBook(
                          work,
                          editionId: edition?.id,
                          fileId: file.id,
                        ),
                      ),
                    ],
                  ],
                ),
              ),
            ),
        ],
      ),
    );
  }
}

class _Details extends SignalWidget {
  const _Details({
    required this.controller,
    required this.extras,
    required this.work,
  });

  final WorkDetailController controller;
  final BookExtras extras;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final detail = controller.query.data.value?.work;
    final book = controller.edition.value?.book;
    final credits = _creditsOf(controller);
    final publisher =
        book?.publisher ??
        extras.query.data.value?.work?.tags
            .where((tag) => tag.namespace == 'publisher')
            .firstOrNull
            ?.display;
    final genres = [
      for (final tag in [...?detail?.tags])
        if (tag.namespace == 'genre') tag.display,
    ];
    final length = controller.edition.value?.runtimeMs ?? work.runtimeMs;
    final rows = <(String, String)>[
      for (final role in const ['Translator', 'Editor', 'Illustrator'])
        if (credited(credits, role).isNotEmpty)
          (
            '${role}s'.replaceFirst('ss', 's'),
            names(credited(credits, role), max: 4),
          ),
      if (publisher != null) ('Publisher', publisher),
      if (book?.imprint != null) ('Imprint', book!.imprint!),
      if (detail?.releaseDate != null)
        ('First published', bookDate(detail!.releaseDate)),
      if (book?.releaseDate != null && book!.releaseDate != detail?.releaseDate)
        (
          isAudiobookKind(work.kind) ? 'This recording' : 'This edition',
          bookDate(book.releaseDate),
        ),
      if (languageName(book?.language).isNotEmpty)
        ('Language', languageName(book?.language)),
      if (book?.pageCount != null) ('Pages', '${book!.pageCount}'),
      if (isAudiobookKind(work.kind) && length != null && length > 0)
        ('Length', bookLength(length)),
      if (book?.isbn != null) ('ISBN', isbnLabel(book!.isbn!)),
      if (book?.asin != null) ('ASIN', book!.asin!),
      if (genres.isNotEmpty) ('Genres', genres.join(', ')),
    ];
    if (rows.isEmpty) return const SizedBox.shrink();
    return _Section(
      title: 'Details',
      child: LayoutBuilder(
        builder: (context, constraints) {
          final columns = constraints.maxWidth >= 640 ? 2 : 1;
          final width = (constraints.maxWidth - (columns - 1) * 24) / columns;
          return Wrap(
            spacing: 24,
            runSpacing: 12,
            children: [
              for (final (label, value) in rows)
                SizedBox(
                  width: width,
                  child: Row(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      SizedBox(
                        width: 132,
                        child: Text(
                          label,
                          style: nfText(13.5, color: NfColors.text3),
                        ),
                      ),
                      Expanded(
                        child: GestureDetector(
                          // Identifiers are for copying into a shop or a library.
                          onLongPress: label == 'ISBN' || label == 'ASIN'
                              ? () {
                                  unawaited(
                                    Clipboard.setData(
                                      ClipboardData(
                                        text: value.replaceAll('-', ''),
                                      ),
                                    ),
                                  );
                                  getIt<ToastService>().show('$label copied');
                                }
                              : null,
                          child: Text(
                            value,
                            style: nfText(13.5, color: NfColors.text),
                          ),
                        ),
                      ),
                    ],
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

class _OtherFormats extends SignalWidget {
  const _OtherFormats({required this.extras, required this.work});

  final BookExtras extras;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final others = [
      for (final other in [...?extras.query.data.value?.work?.otherFormats])
        WorkSummary.fromCard(other, server: work.server),
    ];
    if (others.isEmpty) return const SizedBox.shrink();
    final audio = others.every((other) => isAudiobookKind(other.kind));
    final ebook = others.every((other) => isEbookKind(other.kind));
    return _CardRow(
      title: audio
          ? 'Also as an audiobook'
          : ebook
          ? 'Also as an ebook'
          : 'In other formats',
      items: [
        for (final other in others)
          (work: other, meta: bookKindLabel(other.kind)),
      ],
    );
  }
}

class _Series extends SignalWidget {
  const _Series({required this.extras, required this.work});

  final BookExtras extras;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final place = extras.query.data.value?.work?.bookSeries.firstOrNull;
    final books = extras.series.value;
    if (place == null || books.length < 2) return const SizedBox.shrink();
    return _CardRow(
      title: place.series.display,
      eyebrow: 'The series',
      onHeader: work.server != null
          ? null
          : () => openBookSeries(place.series.id, place.series.display),
      items: [
        for (final book in books)
          (
            work: book.work,
            meta: [
              bookNumber(book.position),
              if (book.work.id == work.id)
                'This book'
              else
                bookKindLabel(book.work.kind),
            ].where((part) => part.isNotEmpty).join(' · '),
          ),
      ],
    );
  }
}

/// A rail of covers, each with its own line beneath.
class _CardRow extends StatelessWidget {
  const _CardRow({
    required this.title,
    required this.items,
    this.eyebrow,
    this.onHeader,
  });

  final String title;
  final String? eyebrow;
  final List<({WorkSummary work, String meta})> items;
  final VoidCallback? onHeader;

  @override
  Widget build(BuildContext context) {
    final (cardWidth, height) = railCardSize(context, wide: false);
    return RailFrame(
      inset: false,
      head: NfSectionHead(title, eyebrow: eyebrow, onTap: onHeader),
      height: height,
      list: Rollout(
        child: ListView.separated(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.only(top: 6),
          itemCount: items.length,
          separatorBuilder: (_, _) => const SizedBox(width: 12),
          itemBuilder: (_, index) => SizedBox(
            width: cardWidth,
            child: RolloutItem(
              index: index,
              child: WorkCard(work: items[index].work, meta: items[index].meta),
            ),
          ),
        ),
      ),
    );
  }
}

class _Section extends StatelessWidget {
  const _Section({required this.title, required this.child, this.detail});

  final String title;
  final String? detail;
  final Widget child;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: 30),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        NfSectionHead(
          title,
          trailing: detail == null
              ? null
              : Text(detail!, style: NfType.caption),
        ),
        const SizedBox(height: 10),
        child,
      ],
    ),
  );
}
