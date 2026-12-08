// SPDX-License-Identifier: AGPL-3.0-only
//
// Books of fixed pages: PDFs through PDFium (pdfrx), and comic archives,
// whose images go in name order. A place is `page:N`, counting from 1, as on
// the web; a page pinches to zoom, and a wide window shows two. A PDF's text
// is searched as PDFium reads it, and a match boxed where its letters sit.

import 'dart:async';
import 'dart:math' as math;

import 'package:archive/archive.dart';
import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:pdfrx/pdfrx.dart';
import 'package:signals_flutter/signals_flutter.dart';

import 'reader_types.dart';

abstract class _FixedPages implements BookView {
  _FixedPages({required this.onFinished});

  final VoidCallback onFinished;
  final _location = signal<ReaderLocation?>(null);
  final _revision = signal(0);
  final _toc = signal<List<TocItem>>(const []);
  ReaderSettings _settings = const ReaderSettings();

  /// From 1: the first page showing.
  var _page = 1;

  /// Pages shown at once: two side by side on a wide window, the cover
  /// alone, then each even page with the odd one after it, as a printed book
  /// opens.
  var _spread = 1;

  int get pages;

  /// [page] filling what it's given, held to [alignment]: a spread's pages
  /// meet at the spine.
  Widget drawPage(
    BuildContext context,
    int page,
    ReaderSettings settings, {
    Alignment alignment = Alignment.center,
  });

  @override
  ReadonlySignal<ReaderLocation?> get location => _location;
  @override
  ReadonlySignal<List<TocItem>> get toc => _toc;
  @override
  ReadonlySignal<int> get revision => _revision;
  @override
  bool get reflows => false;
  @override
  bool get searchable => false;
  @override
  Stream<SearchHit> search(String query) => const Stream.empty();
  @override
  void clearSearch() {}

  void _measure(Size size, ReaderSettings settings) {
    _settings = settings;
    _spread = settings.spreadFits(size, reflows: false) ? 2 : 1;
  }

  /// The first page of the spread [page] is in.
  int _spreadOf(int page) {
    final at = page.clamp(1, pages < 1 ? 1 : pages);
    return _spread == 2 && at > 1 && at.isOdd ? at - 1 : at;
  }

  /// The pages of the spread starting at [first].
  List<int> _shownFrom(int first) => [
    first,
    if (_spread == 2 && first > 1 && first + 1 <= pages) first + 1,
  ];

  /// The first page of the spread [delta] away, or null when there's none.
  int? _neighbour(int delta) {
    if (delta == 0) return _page;
    if (delta > 0) {
      final next = _page + _shownFrom(_page).length;
      return next <= pages ? next : null;
    }
    return _page > 1 ? _spreadOf(math.max(1, _page - _spread)) : null;
  }

  @override
  Future<void> start(
    Size size,
    ReaderSettings settings, {
    String? locator,
    double? fraction,
  }) async {
    _measure(size, settings);
    final page =
        parsePage(locator) ??
        (fraction != null && fraction > 0 ? (fraction * pages).ceil() : 1);
    _show(page);
  }

  void _show(int page) {
    _page = _spreadOf(page);
    _revision.value++;
    final shown = _shownFrom(_page);
    final last = shown.last >= pages;
    _location.value = ReaderLocation(
      locator: pageLocator(_page),
      fraction: last ? 1 : shown.last / pages,
      section: _sectionOf(_page),
      detail: shown.length == 2
          ? 'Pages ${shown.first}–${shown.last} of $pages'
          : 'Page $_page of $pages',
      atStart: _page == 1,
      atEnd: last,
    );
    if (last) onFinished();
  }

  String _sectionOf(int page) {
    String section = '';
    for (final item in _toc.value) {
      final at = parsePage(item.target) ?? 0;
      if (at <= page) section = item.label;
    }
    return section;
  }

  @override
  bool canTurn(int delta) => _neighbour(delta) != null;

  @override
  Future<void> turn(int delta) async {
    final next = _neighbour(delta);
    if (next != null) _show(next);
  }

  @override
  Widget? page(BuildContext context, int delta) {
    final first = _neighbour(delta);
    if (first == null) return null;
    final shown = _shownFrom(first);
    final Widget pages = shown.length == 1
        ? drawPage(context, first, _settings)
        : Row(
            children: [
              for (final (index, page) in shown.indexed)
                Expanded(
                  child: drawPage(
                    context,
                    page,
                    _settings,
                    alignment: index == 0
                        ? Alignment.centerRight
                        : Alignment.centerLeft,
                  ),
                ),
            ],
          );
    return ColoredBox(
      color: _settings.paper,
      child: delta == 0 ? _Zoomable(key: ValueKey(first), child: pages) : pages,
    );
  }

  @override
  Future<void> goTo(String target) async {
    final page = parsePage(target);
    if (page != null) _show(page);
  }

  @override
  Future<void> goToFraction(double fraction) async =>
      _show((fraction * pages).ceil());

  @override
  Future<void> relayout(Size size, ReaderSettings settings) async {
    _measure(size, settings);
    _show(_page);
  }
}

/// A page that pinches and double-taps to zoom, then pans.
class _Zoomable extends StatefulWidget {
  const _Zoomable({super.key, required this.child});
  final Widget child;

  @override
  State<_Zoomable> createState() => _ZoomableState();
}

class _ZoomableState extends State<_Zoomable> {
  final _controller = TransformationController();

  @override
  void initState() {
    super.initState();
    _controller.addListener(_onZoom);
  }

  // A zoomed page pans rather than turning.
  void _onZoom() =>
      pageZoomed.value = _controller.value.getMaxScaleOnAxis() > 1.01;

  @override
  void dispose() {
    _controller.removeListener(_onZoom);
    _controller.dispose();
    pageZoomed.value = false;
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => InteractiveViewer(
    transformationController: _controller,
    maxScale: 5,
    child: widget.child,
  );
}

class PdfView extends _FixedPages {
  PdfView._(this._document, {required super.onFinished});

  static Future<PdfView> open(
    String path, {
    required VoidCallback onFinished,
  }) async {
    await pdfrxFlutterInitialize();
    final document = await PdfDocument.openFile(path);
    final view = PdfView._(document, onFinished: onFinished);
    unawaited(view._loadOutline());
    return view;
  }

  final PdfDocument _document;

  /// Pages' text as PDFium reads it, kept once searched.
  final _texts = <int, PdfPageText>{};

  /// The search hit marked: [start] to [end] of a page's text.
  ({int page, int start, int end})? _hit;

  Future<PdfPageText> _textOf(int page) async =>
      _texts[page] ??= await _document.pages[page - 1].loadStructuredText();

  @override
  bool get searchable => true;

  @override
  Stream<SearchHit> search(String query) async* {
    final needle = query.trim().toLowerCase();
    if (needle.isEmpty) return;
    for (var page = 1; page <= pages; page++) {
      final PdfPageText text;
      try {
        text = await _textOf(page);
      } on Object {
        // A page PDFium can't read has nothing to find.
        continue;
      }
      for (final at in matchesIn(text.fullText, needle)) {
        yield excerpt(
          text.fullText,
          at,
          needle.length,
          target: 'search:$page:$at:${needle.length}',
          section: 'Page $page',
        );
      }
    }
  }

  @override
  Future<void> goTo(String target) async {
    if (!target.startsWith('search:')) return super.goTo(target);
    final parts = target.split(':').skip(1).map(int.tryParse).toList();
    if (parts.length != 3 || parts.contains(null)) return;
    final [page!, start!, length!] = parts;
    if (page < 1 || page > pages) return;
    _hit = (page: page, start: start, end: start + length);
    _show(page);
  }

  @override
  void clearSearch() {
    if (_hit == null) return;
    _hit = null;
    _revision.value++;
  }

  /// The hit's boxes on [page] drawn at [size]: a box per line it covers.
  List<Rect> _marksOn(int page, PdfPage pdfPage, Size size) {
    final hit = _hit;
    final text = _texts[page];
    if (hit == null || hit.page != page || text == null) return const [];
    final lines = <PdfRect>[];
    final end = math.min(hit.end, text.charRects.length);
    for (var i = hit.start; i < end; i++) {
      final char = text.charRects[i];
      if (char.isEmpty) continue;
      final line = lines.lastOrNull;
      // A letter beside the last one, rather than below it, joins its line.
      if (line != null &&
          char.bottom < line.top &&
          char.top > line.bottom &&
          char.left >= line.left - 1) {
        lines.last = PdfRect(
          math.min(line.left, char.left),
          math.max(line.top, char.top),
          math.max(line.right, char.right),
          math.min(line.bottom, char.bottom),
        );
      } else {
        lines.add(char);
      }
    }
    return [
      for (final line in lines)
        line.toRect(page: pdfPage, scaledPageSize: size),
    ];
  }

  Future<void> _loadOutline() async {
    try {
      final outline = await _document.loadOutline();
      final items = <TocItem>[];
      void walk(List<PdfOutlineNode> nodes, int depth) {
        for (final node in nodes) {
          final page = node.dest?.pageNumber;
          if (page != null && node.title.trim().isNotEmpty) {
            items.add(TocItem(node.title.trim(), pageLocator(page), depth));
          }
          walk(node.children, depth + 1);
        }
      }

      walk(outline, 0);
      _toc.value = items;
    } on Object {
      // A PDF without an outline has only its pages.
    }
  }

  @override
  int get pages => _document.pages.length;

  @override
  Widget drawPage(
    BuildContext context,
    int page,
    ReaderSettings settings, {
    Alignment alignment = Alignment.center,
  }) => Padding(
    // A spread's pages sit a hairline apart.
    padding: EdgeInsets.fromLTRB(
      alignment == Alignment.centerLeft ? 1 : 8,
      36,
      alignment == Alignment.centerRight ? 1 : 8,
      36,
    ),
    child: PdfPageView(
      document: _document,
      pageNumber: page,
      alignment: alignment,
      decorationBuilder: (context, size, pdfPage, image) => Align(
        alignment: alignment,
        child: AspectRatio(
          aspectRatio: size.width / size.height,
          child: ColoredBox(
            color: Colors.white,
            child: LayoutBuilder(
              builder: (context, box) => CustomPaint(
                foregroundPainter: _PdfMarks(
                  _marksOn(page, pdfPage, box.biggest),
                ),
                child: SizedBox.expand(child: image),
              ),
            ),
          ),
        ),
      ),
    ),
  );

  @override
  void dispose() => unawaited(_document.dispose());
}

class ComicView extends _FixedPages {
  ComicView(Archive archive, {required super.onFinished})
    : _images = _pagesOf(archive) {
    // Folders inside the archive are its chapters.
    final folders = <String, int>{};
    for (var i = 0; i < _images.length; i++) {
      final name = _images[i].name;
      final slash = name.lastIndexOf('/');
      if (slash > 0) folders.putIfAbsent(name.substring(0, slash), () => i + 1);
    }
    if (folders.length > 1) {
      _toc.value = [
        for (final entry in folders.entries)
          TocItem(entry.key.split('/').last, pageLocator(entry.value), 0),
      ];
    }
  }

  static List<ArchiveFile> _pagesOf(Archive archive) {
    final images = [
      for (final file in archive.files)
        if (file.isFile &&
            !file.name.split('/').last.startsWith('.') &&
            RegExp(
              r'\.(jpe?g|png|gif|webp|bmp|avif)$',
              caseSensitive: false,
            ).hasMatch(file.name))
          file,
    ]..sort((a, b) => naturally(a.name, b.name));
    return images;
  }

  final List<ArchiveFile> _images;
  final _bytes = <int, Uint8List>{};

  @override
  int get pages => _images.length;

  @override
  Widget drawPage(
    BuildContext context,
    int page,
    ReaderSettings settings, {
    Alignment alignment = Alignment.center,
  }) {
    final bytes = _bytes[page] ??= _images[page - 1].content;
    // Only the pages either side are kept decompressed.
    _bytes.removeWhere((key, _) => (key - _page).abs() > 2);
    return Image.memory(
      bytes,
      fit: BoxFit.contain,
      alignment: alignment,
      gaplessPlayback: true,
      width: double.infinity,
      height: double.infinity,
    );
  }

  @override
  void dispose() => _bytes.clear();
}

/// A search hit's boxes over a PDF page, as a highlighter would mark it.
class _PdfMarks extends CustomPainter {
  _PdfMarks(this.boxes);
  final List<Rect> boxes;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()
      ..color = Paper.mark
      ..blendMode = BlendMode.multiply;
    for (final box in boxes) {
      canvas.drawRRect(
        RRect.fromRectAndRadius(box.inflate(1.5), const Radius.circular(2)),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(_PdfMarks old) => !listEquals(old.boxes, boxes);
}
