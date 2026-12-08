// SPDX-License-Identifier: AGPL-3.0-only
//
// An EPUB laid out a screen a page, or two side by side on a wide window.
// Each chapter's blocks are measured with the same painter that draws them,
// and a paragraph that doesn't fit is cut at a line, so no line is ever split
// across pages and the next page starts on the line after. A search's match
// is marked behind its words, never by restyling them, so the page it's on
// is laid out exactly as it was measured.

import 'dart:async';
import 'dart:math' as math;

import 'package:archive/archive.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/toast_service.dart';
import 'epub.dart';
import 'reader_types.dart';

/// One block's share of a page: all of it, or the lines from [start] to [end].
class Slice {
  const Slice(this.block, this.start, this.end, this.spaceBefore);
  final int block;
  final int start;
  final int end;
  final double spaceBefore;
}

class EpubPage {
  EpubPage(this.slices);
  final List<Slice> slices;
}

/// The metrics a chapter is laid out with.
class BookPageMetrics {
  BookPageMetrics(Size size, this.settings)
    : width = math.min(
        size.width - _sideMargin(size.width, settings) * 2,
        680 * settings.scale,
      ),
      height = size.height - top - bottom,
      fontSize = 18 * settings.scale;

  static double _sideMargin(double width, ReaderSettings settings) {
    final base = width < 600 ? 18.0 : 32.0;
    return base + settings.margin * (width < 600 ? 10 : 24);
  }

  static const top = 44.0;
  static const bottom = 44.0;

  final ReaderSettings settings;
  final double width;
  final double height;
  final double fontSize;

  double indentOf(Block block) => block.indent * fontSize * 1.4;
  double spaceBefore(Block block) =>
      block.heading > 0 ? fontSize * 1.1 : fontSize * 0.55;

  TextStyle base(Block block) {
    final heading = switch (block.heading) {
      1 => 1.55,
      2 => 1.35,
      3 => 1.18,
      4 || 5 || 6 => 1.05,
      _ => 1.0,
    };
    return TextStyle(
      fontFamily: block.preformatted ? 'monospace' : settings.fontFamily,
      fontFamilyFallback: settings.fontFallback,
      fontSize: fontSize * heading,
      height: block.heading > 0 ? 1.25 : settings.lineHeight,
      fontWeight: block.heading > 0 ? FontWeight.w700 : FontWeight.w400,
      fontVariations: [FontVariation.weight(block.heading > 0 ? 700 : 400)],
      color: settings.ink,
    );
  }

  TextAlign alignOf(Block block) => switch (block.align) {
    BlockAlign.center => TextAlign.center,
    BlockAlign.end => TextAlign.end,
    BlockAlign.justify => TextAlign.justify,
    BlockAlign.start => TextAlign.start,
  };

  /// The block's text from [start] to [end] as spans; [onLink] makes links
  /// tappable where the page is drawn, and is left out to measure.
  TextSpan span(
    Block block,
    int start,
    int end, {
    GestureRecognizer? Function(String href)? onLink,
  }) {
    final children = <InlineSpan>[];
    var at = 0;
    for (final run in block.runs) {
      final from = math.max(start, at);
      final to = math.min(end, at + run.text.length);
      if (from < to) {
        var text = run.text.substring(from - at, to - at);
        // A cut paragraph's next page doesn't start on the space between.
        if (from == start && start > 0) text = text.trimLeft();
        final weight = run.bold ? 650.0 : (block.heading > 0 ? 700.0 : 400.0);
        children.add(
          TextSpan(
            text: text,
            recognizer: run.href == null ? null : onLink?.call(run.href!),
            style: TextStyle(
              fontStyle: run.italic ? FontStyle.italic : null,
              fontWeight: run.bold ? FontWeight.w600 : null,
              fontVariations: [FontVariation.weight(weight)],
              fontFamily: run.mono ? 'monospace' : null,
              fontSize: run.scale == 1
                  ? null
                  : base(block).fontSize! * run.scale,
              color: run.href == null ? null : settings.link,
              decoration: run.href == null ? null : TextDecoration.underline,
              decorationColor: settings.link.withValues(alpha: 0.4),
              fontFeatures: run.raise > 0
                  ? const [FontFeature.superscripts()]
                  : run.raise < 0
                  ? const [FontFeature.subscripts()]
                  : null,
            ),
          ),
        );
      }
      at += run.text.length;
    }
    return TextSpan(style: base(block), children: children);
  }

  TextPainter painter(Block block, int start, int end) => TextPainter(
    text: span(block, start, end),
    textAlign: alignOf(block),
    textDirection: TextDirection.ltr,
    textScaler: TextScaler.noScaling,
  )..layout(maxWidth: width - indentOf(block));

  /// An image's size on the page: as wide as the text at most, as tall as
  /// the page at most, never blown up past twice its own size.
  Size imageSize(Block block) {
    final own = block.imageSize;
    if (own == null || own.isEmpty) return Size.zero;
    final scale = math.min(
      math.min(width / own.width, height / own.height),
      2.0,
    );
    return Size(own.width * scale, own.height * scale);
  }
}

/// Lays [chapter] out into pages.
List<EpubPage> paginate(EpubChapter chapter, BookPageMetrics metrics) {
  final pages = <EpubPage>[];
  var slices = <Slice>[];
  var used = 0.0;
  void newPage() {
    if (slices.isNotEmpty) pages.add(EpubPage(slices));
    slices = [];
    used = 0;
  }

  for (var index = 0; index < chapter.blocks.length; index++) {
    final block = chapter.blocks[index];
    final before = slices.isEmpty ? 0.0 : metrics.spaceBefore(block);
    switch (block.kind) {
      case BlockKind.image:
        final size = metrics.imageSize(block);
        if (size.isEmpty) continue;
        if (slices.isNotEmpty && used + before + size.height > metrics.height) {
          newPage();
        }
        slices.add(Slice(index, 0, 0, slices.isEmpty ? 0 : before));
        used += (slices.length == 1 ? 0 : before) + size.height;
      case BlockKind.rule:
        if (used + before + 24 > metrics.height) newPage();
        slices.add(Slice(index, 0, 0, slices.isEmpty ? 0 : before));
        used += (slices.length == 1 ? 0 : before) + 24;
      case BlockKind.text:
        var start = 0;
        final length = block.length;
        while (start < length) {
          final space = slices.isEmpty ? 0.0 : metrics.spaceBefore(block);
          final painter = metrics.painter(block, start, length);
          final room = metrics.height - used - space;
          if (painter.height <= room) {
            slices.add(Slice(index, start, length, space));
            used += space + painter.height;
            painter.dispose();
            break;
          }
          final lines = painter.computeLineMetrics();
          var fit = 0;
          while (fit < lines.length &&
              lines[fit].baseline + lines[fit].descent <= room) {
            fit++;
          }
          // A heading never ends a page, nor a lone first line of a
          // paragraph; and a page with nothing on it takes a line anyway.
          final keep = block.heading > 0 ? lines.length : 2;
          if (slices.isNotEmpty &&
              (fit == 0 || (fit < keep && fit < lines.length))) {
            painter.dispose();
            newPage();
            continue;
          }
          if (fit == 0) fit = 1;
          if (fit >= lines.length) {
            slices.add(Slice(index, start, length, space));
            painter.dispose();
            newPage();
            break;
          }
          final next = lines[fit];
          final cut = painter
              .getPositionForOffset(Offset(0, next.baseline - next.ascent / 2))
              .offset;
          painter.dispose();
          // Offsets in a cut paragraph count from its cut, less the space
          // the painter trimmed from its start.
          final skipped = _leadingSpace(block, start);
          final at = start + skipped + cut;
          if (at <= start) {
            slices.add(Slice(index, start, length, space));
            newPage();
            break;
          }
          slices.add(Slice(index, start, at, space));
          newPage();
          start = at;
        }
    }
  }
  newPage();
  if (pages.isEmpty) pages.add(EpubPage(const []));
  return pages;
}

int _leadingSpace(Block block, int start) {
  if (start == 0) return 0;
  final text = block.text;
  var i = start;
  while (i < text.length && text[i] == ' ') {
    i++;
  }
  return i - start;
}

class _LaidOut {
  _LaidOut(this.chapter, this.pages);
  final EpubChapter chapter;
  final List<EpubPage> pages;

  int pageOf(int block, int offset) {
    for (var i = pages.length - 1; i >= 0; i--) {
      final first = pages[i].slices.firstOrNull;
      if (first == null) continue;
      if (first.block < block ||
          (first.block == block && first.start <= offset)) {
        return i;
      }
    }
    return 0;
  }
}

class EpubView implements BookView {
  EpubView(Archive archive, {required this.onFinished})
    : package = EpubPackage.open(archive);

  final EpubPackage package;

  /// The last page was reached, for the reader to report the book read.
  final VoidCallback onFinished;

  final _location = signal<ReaderLocation?>(null);
  final _revision = signal(0);
  late final _toc = signal<List<TocItem>>([
    for (final entry in package.toc)
      TocItem(
        entry.label,
        '${entry.section}#${entry.fragment ?? ''}',
        entry.depth,
      ),
  ]);

  @override
  ReadonlySignal<ReaderLocation?> get location => _location;
  @override
  ReadonlySignal<List<TocItem>> get toc => _toc;
  @override
  ReadonlySignal<int> get revision => _revision;
  @override
  bool get reflows => true;
  @override
  bool get searchable => true;

  late BookPageMetrics _metrics;

  /// Pages shown at once: two side by side on a wide window.
  var _columns = 1;

  /// The search hit marked: [start] to [end] of a block's text.
  ({int section, int block, int start, int end})? _hit;
  final _chapters = <int, EpubChapter>{};
  final _loading = <int, Future<EpubChapter>>{};
  final _laid = <int, _LaidOut>{};
  var _section = 0;
  var _page = 0;
  var _disposed = false;

  Future<EpubChapter> _chapter(int section) async {
    final ready = _chapters[section];
    if (ready != null) return ready;
    final chapter = await (_loading[section] ??= package.chapter(section));
    _chapters[section] = chapter;
    return chapter;
  }

  Future<_LaidOut> _layout(int section) async {
    final done = _laid[section];
    if (done != null) return done;
    final chapter = await _chapter(section);
    return _laid[section] ??= _LaidOut(chapter, paginate(chapter, _metrics));
  }

  /// The chapters either side, so a turn into them is ready.
  void _prefetch() {
    for (final next in [_section + 1, _section - 1]) {
      if (next < 0 || next >= package.sections.length) continue;
      unawaited(
        _layout(next).then((_) {
          if (!_disposed) _revision.value++;
        }),
      );
    }
  }

  @override
  Future<void> start(
    Size size,
    ReaderSettings settings, {
    String? locator,
    double? fraction,
  }) async {
    _measure(size, settings);
    final cfi = locator == null ? null : parseCfi(locator);
    if (cfi != null && await _goToCfi(cfi)) return;
    if (fraction != null && fraction > 0) return goToFraction(fraction);
    await _show(0, 0);
  }

  Future<bool> _goToCfi(ParsedCfi cfi) async {
    var section = cfi.spineId == null
        ? -1
        : package.sections.indexWhere((s) => s.id == cfi.spineId);
    if (section < 0) section = cfi.spine;
    if (section < 0 || section >= package.sections.length) return false;
    final laid = await _layout(section);
    final spot = laid.chapter.resolve(cfi.steps, cfi.offset);
    await _show(
      section,
      spot == null ? 0 : laid.pageOf(spot.block, spot.offset),
    );
    return true;
  }

  /// Metrics for a page of a window of [size]: half of it in a spread.
  void _measure(Size size, ReaderSettings settings) {
    _columns = settings.spreadFits(size, reflows: true) ? 2 : 1;
    _metrics = BookPageMetrics(
      Size(size.width / _columns, size.height),
      settings,
    );
  }

  /// The first page of the spread [page] is in.
  int _spreadOf(int page) => page - page % _columns;

  Future<void> _show(int section, int page) async {
    final laid = await _layout(section);
    if (_disposed) return;
    _section = section;
    _page = _spreadOf(
      page < 0 ? laid.pages.length - 1 : page.clamp(0, laid.pages.length - 1),
    );
    _revision.value++;
    _report();
    _prefetch();
  }

  void _report() {
    final laid = _laid[_section];
    if (laid == null) return;
    final section = package.sections[_section];
    // The spread's last page, which is what's been read.
    final shown = math.min(_page + _columns, laid.pages.length);
    final last =
        _section == package.sections.length - 1 && shown == laid.pages.length;
    final total = package.totalSize == 0 ? 1 : package.totalSize;
    final fraction = last
        ? 1.0
        : ((package.sizeBefore[_section] +
                      section.size * shown / laid.pages.length) /
                  total)
              .clamp(0.0, 0.9999);
    final first = laid.pages[_page].slices.firstOrNull;
    final path = first == null
        ? ''
        : laid.chapter.cfiPath(first.block, first.start);
    final left = laid.pages.length - shown;
    _location.value = ReaderLocation(
      locator: 'epubcfi(${spineStep(section)}!/4$path)',
      fraction: fraction,
      section: _sectionTitle(_section),
      detail: left == 0
          ? 'Last page in chapter'
          : '$left ${left == 1 ? 'page' : 'pages'} left in chapter',
      atStart: _section == 0 && _page == 0,
      atEnd: last,
    );
    if (last) onFinished();
  }

  String _sectionTitle(int section) {
    String? best;
    for (final entry in package.toc) {
      if (entry.section == section) return entry.label;
      if (entry.section < section) best = entry.label;
    }
    return best ?? package.title;
  }

  ({int section, int page})? _neighbour(int delta) {
    final laid = _laid[_section];
    if (laid == null) return null;
    final page = _page + delta * _columns;
    if (page >= 0 && page < laid.pages.length) {
      return (section: _section, page: page);
    }
    final section = _section + delta;
    if (section < 0 || section >= package.sections.length) return null;
    final other = _laid[section];
    // Not laid out yet: a page is coming, to be drawn once it has.
    if (other == null) return (section: section, page: -2);
    return (
      section: section,
      page: delta < 0 ? _spreadOf(other.pages.length - 1) : 0,
    );
  }

  @override
  bool canTurn(int delta) => _neighbour(delta) != null;

  @override
  Future<void> turn(int delta) async {
    final next = _neighbour(delta);
    if (next == null) return;
    if (next.page == -2) {
      await _show(next.section, delta < 0 ? -1 : 0);
    } else {
      await _show(next.section, next.page);
    }
  }

  @override
  Widget? page(BuildContext context, int delta) {
    final at = delta == 0
        ? (section: _section, page: _page)
        : _neighbour(delta);
    if (at == null) return null;
    final laid = _laid[at.section];
    if (laid == null || at.page < 0) {
      return const Center(
        child: SizedBox.square(
          dimension: 22,
          child: CircularProgressIndicator(strokeWidth: 2),
        ),
      );
    }
    Widget one(int index) => _PageWidget(
      view: this,
      laid: laid,
      index: index,
      metrics: _metrics,
      title: _sectionTitle(at.section),
    );
    if (_columns == 1) return one(at.page);
    final second = at.page + 1;
    return Row(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Expanded(child: one(at.page)),
        Expanded(
          child: second < laid.pages.length
              ? one(second)
              : ColoredBox(color: _metrics.settings.paper),
        ),
      ],
    );
  }

  @override
  Future<void> goTo(String target) async {
    if (target.startsWith('search:')) return _goToHit(target);
    final hash = target.indexOf('#');
    final section = int.tryParse(hash < 0 ? target : target.substring(0, hash));
    if (section == null) return;
    final fragment = hash < 0 ? '' : target.substring(hash + 1);
    final laid = await _layout(section);
    final spot = fragment.isEmpty ? null : laid.chapter.ids[fragment];
    await _show(
      section,
      spot == null ? 0 : laid.pageOf(spot.block, spot.offset),
    );
  }

  /// A link inside the book: to its place; one out of it is shown to copy.
  Future<void> _follow(String href) async {
    if (RegExp(r'^[a-z]+:', caseSensitive: false).hasMatch(href)) {
      await Clipboard.setData(ClipboardData(text: href));
      getIt<ToastService>().show('Link copied: $href');
      return;
    }
    final hash = href.indexOf('#');
    final path = hash < 0 ? href : href.substring(0, hash);
    final fragment = hash < 0
        ? ''
        : Uri.decodeComponent(href.substring(hash + 1));
    var section = _section;
    if (path.isNotEmpty) {
      final current = package.sections[_section].href;
      final dir = current.contains('/')
          ? current.substring(0, current.lastIndexOf('/'))
          : '';
      final resolved = Uri.parse('/$dir/')
          .resolve(Uri.decodeFull(path))
          .path
          .substring(1);
      section = package.sections.indexWhere((s) => s.href == resolved);
      if (section < 0) return;
    }
    await goTo('$section#$fragment');
  }

  @override
  Future<void> goToFraction(double fraction) async {
    final target = fraction.clamp(0.0, 1.0) * package.totalSize;
    var section = package.sections.length - 1;
    for (var i = 0; i < package.sections.length; i++) {
      if (package.sizeBefore[i] + package.sections[i].size >= target) {
        section = i;
        break;
      }
    }
    final laid = await _layout(section);
    final size = package.sections[section].size;
    final within = size == 0
        ? 0.0
        : (target - package.sizeBefore[section]) / size;
    final page = (within * laid.pages.length).ceil() - 1;
    await _show(section, page.clamp(0, laid.pages.length - 1));
  }

  /// `search:section:block:offset:length`, as [search] gives it.
  Future<void> _goToHit(String target) async {
    final parts = target.split(':').skip(1).map(int.tryParse).toList();
    if (parts.length != 4 || parts.contains(null)) return;
    final [section!, block!, start!, length!] = parts;
    if (section < 0 || section >= package.sections.length) return;
    final laid = await _layout(section);
    _hit = (section: section, block: block, start: start, end: start + length);
    await _show(section, laid.pageOf(block, start));
  }

  @override
  Stream<SearchHit> search(String query) async* {
    final needle = query.trim().toLowerCase();
    if (needle.isEmpty) return;
    for (var section = 0; section < package.sections.length; section++) {
      if (_disposed) return;
      // Read for the search and let go, so a long book isn't all held at once.
      final chapter = _chapters[section] ?? await package.chapter(section);
      final title = _sectionTitle(section);
      for (var index = 0; index < chapter.blocks.length; index++) {
        final block = chapter.blocks[index];
        if (block.kind != BlockKind.text) continue;
        final text = block.text;
        for (final at in matchesIn(text, needle)) {
          yield excerpt(
            text,
            at,
            needle.length,
            target: 'search:$section:$index:$at:${needle.length}',
            section: title,
          );
        }
      }
      // Hand the frame back now and then, so typing stays smooth.
      await Future<void>.delayed(Duration.zero);
    }
  }

  @override
  void clearSearch() {
    if (_hit == null) return;
    _hit = null;
    _revision.value++;
  }

  @override
  Future<void> relayout(Size size, ReaderSettings settings) async {
    final columns = _columns;
    final metrics = _metrics;
    _measure(size, settings);
    if (_columns == columns &&
        _metrics.width == metrics.width &&
        _metrics.height == metrics.height &&
        _metrics.settings.laysOutLike(metrics.settings)) {
      // The theme only: same pages, new paper.
      _revision.value++;
      return;
    }
    // Keep the place: the first character on the page.
    final laid = _laid[_section];
    final first = laid?.pages[_page].slices.firstOrNull;
    _laid.clear();
    final again = await _layout(_section);
    final page = first == null ? 0 : again.pageOf(first.block, first.start);
    await _show(_section, page);
  }

  @override
  void dispose() => _disposed = true;
}

class _PageWidget extends StatefulWidget {
  const _PageWidget({
    required this.view,
    required this.laid,
    required this.index,
    required this.metrics,
    required this.title,
  });

  final EpubView view;
  final _LaidOut laid;
  final int index;
  final BookPageMetrics metrics;
  final String title;

  @override
  State<_PageWidget> createState() => _PageWidgetState();
}

class _PageWidgetState extends State<_PageWidget> {
  final _recognizers = <GestureRecognizer>[];

  void _clear() {
    for (final recognizer in _recognizers) {
      recognizer.dispose();
    }
    _recognizers.clear();
  }

  @override
  void dispose() {
    _clear();
    super.dispose();
  }

  GestureRecognizer _link(String href) {
    final recognizer = TapGestureRecognizer()
      ..onTap = () => unawaited(widget.view._follow(href));
    _recognizers.add(recognizer);
    return recognizer;
  }

  /// The search hit's boxes on [slice], if it's there.
  _Marks? _marks(Block block, Slice slice) {
    final hit = widget.view._hit;
    if (hit == null ||
        hit.section != widget.laid.chapter.section ||
        hit.block != slice.block ||
        hit.end <= slice.start ||
        hit.start >= slice.end) {
      return null;
    }
    // The slice's text starts at its cut, less the space trimmed there.
    final from = slice.start + _leadingSpace(block, slice.start);
    final length = slice.end - from;
    final metrics = widget.metrics;
    final width = metrics.width - metrics.indentOf(block);
    final painter = TextPainter(
      text: metrics.span(block, slice.start, slice.end),
      textAlign: metrics.alignOf(block),
      textDirection: TextDirection.ltr,
      textScaler: TextScaler.noScaling,
    )..layout(minWidth: width, maxWidth: width);
    final boxes = painter.getBoxesForSelection(
      TextSelection(
        baseOffset: (hit.start - from).clamp(0, length),
        extentOffset: (hit.end - from).clamp(0, length),
      ),
    );
    painter.dispose();
    return _Marks([for (final box in boxes) box.toRect()]);
  }

  @override
  Widget build(BuildContext context) {
    _clear();
    final metrics = widget.metrics;
    final settings = metrics.settings;
    final page = widget.laid.pages[widget.index];
    final blocks = widget.laid.chapter.blocks;
    final children = <Widget>[];
    for (final slice in page.slices) {
      final block = blocks[slice.block];
      final indent = metrics.indentOf(block);
      final Widget child = switch (block.kind) {
        BlockKind.image => () {
          final size = metrics.imageSize(block);
          return Center(
            child: Image.memory(
              block.imageBytes!,
              width: size.width,
              height: size.height,
              fit: BoxFit.contain,
              gaplessPlayback: true,
            ),
          );
        }(),
        BlockKind.rule => SizedBox(
          height: 24,
          child: Center(
            child: Container(
              width: metrics.width * 0.3,
              height: 1,
              color: settings.ink.withValues(alpha: 0.25),
            ),
          ),
        ),
        BlockKind.text => CustomPaint(
          painter: _marks(block, slice),
          child: RichText(
            text: metrics.span(block, slice.start, slice.end, onLink: _link),
            textAlign: metrics.alignOf(block),
            textScaler: TextScaler.noScaling,
          ),
        ),
      };
      children.add(
        Padding(
          padding: EdgeInsets.only(top: slice.spaceBefore, left: indent),
          child: SizedBox(width: metrics.width - indent, child: child),
        ),
      );
    }
    final margin = pageMarginText(settings);
    return ColoredBox(
      color: settings.paper,
      child: Stack(
        children: [
          Positioned(
            top: 14,
            left: 0,
            right: 0,
            child: Text(
              widget.title,
              textAlign: TextAlign.center,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: margin,
            ),
          ),
          Positioned(
            top: BookPageMetrics.top,
            left: 0,
            right: 0,
            child: Center(
              child: SizedBox(
                width: metrics.width,
                height: metrics.height,
                child: ClipRect(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: children,
                  ),
                ),
              ),
            ),
          ),
          Positioned(
            bottom: 14,
            left: 0,
            right: 0,
            child: Text(
              '${widget.index + 1} / ${widget.laid.pages.length}',
              textAlign: TextAlign.center,
              style: margin,
            ),
          ),
        ],
      ),
    );
  }
}

/// A search hit's boxes, painted behind the words they cover.
class _Marks extends CustomPainter {
  _Marks(this.boxes);
  final List<Rect> boxes;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()..color = Paper.mark;
    for (final box in boxes) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(box.inflate(1), const Radius.circular(3)),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(_Marks old) => !listEquals(old.boxes, boxes);
}
