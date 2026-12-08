// SPDX-License-Identifier: AGPL-3.0-only
//
// The reader: a book's file full screen, a page at a time, or two on a wide
// window. The chrome hides while reading and comes back with a tap in the
// middle; taps at either side, swipes, the arrow keys and the wheel turn
// pages. A search lists its matches beside the book and steps through them
// from a bar that stays while the chrome is away, as the web's reader does. The place goes to the
// server a moment after each turn and when the reader closes, so the book
// opens where it was left on any device, the web's reader included.

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:math' as math;

import 'package:archive/archive_io.dart';
import 'package:ferry/ferry.dart';
import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:http/http.dart' as http;
import 'package:path/path.dart' as p;
import 'package:path_provider/path_provider.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/reading_place.req.gql.dart';
import '../../../graphql/queries/__generated__/report_reading_progress.req.gql.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/tokens.dart';
import '../../../services/toast_service.dart';
import '../../../services/watch_state.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../downloads/downloads_service.dart';
import '../book_files.dart';
import '../books.dart';
import 'epub_view.dart';
import 'paged_views.dart';
import 'reader_insets.dart';
import 'reader_types.dart';

/// Which work the reader is opening, for its button to show it's busy.
final readerOpening = signal<String?>(null);

/// Opens [work]'s file in the reader: its download, else the file in the
/// reader's best format (or [fileId]) fetched from the server.
Future<void> openReader(
  WorkSummary work, {
  String? editionId,
  String? fileId,
}) async {
  if (readerOpening.value != null) return;
  readerOpening.value = work.id;
  final toasts = getIt<ToastService>();
  try {
    await ReaderPrefs.load();
    final source = await _source(work, editionId: editionId, fileId: fileId);
    if (source == null) return;
    final place = await _place(work);
    await getIt<NavService>().pushFullWindow<void>(
      ReaderScreen(
        work: work,
        path: source.path,
        format: source.format,
        place: place,
      ),
    );
  } on SessionExpired {
    return;
  } on Exception catch (error) {
    toasts.show(error.toString(), kind: ToastKind.error);
  } finally {
    readerOpening.value = null;
  }
}

Future<({String path, String format})?> _source(
  WorkSummary work, {
  String? editionId,
  String? fileId,
}) async {
  if (fileId == null) {
    final downloaded = getIt<DownloadsService>().completedFor(work.id);
    if (downloaded != null) {
      final path = await getIt<DownloadsService>().localPathOf(downloaded);
      final format = p.extension(downloaded.fileName).replaceFirst('.', '');
      if (path != null && readable(format)) return (path: path, format: format);
    }
  }
  final edition = editionId ?? await firstEditionOf(work);
  if (edition == null) throw ApiError('“${work.title}” has no file to read.');
  final files = await fetchBookFiles(edition, server: work.server);
  final chosen = fileId != null
      ? files.where((file) => file.id == fileId).firstOrNull
      : readingOrder(files, (file) => file.format).firstOrNull;
  if (chosen == null || chosen.url == null) {
    throw ApiError('“${work.title}” has no file to read.');
  }
  if (!readable(chosen.format)) {
    throw ApiError(
      '${formatLabel(chosen.format)} doesn’t open here. Download it to read it in another app.',
    );
  }
  final cache = Directory(
    p.join((await getTemporaryDirectory()).path, 'noflex-books'),
  );
  await cache.create(recursive: true);
  final path = p.join(cache.path, '${chosen.id}.${chosen.format}');
  final file = File(path);
  if (!file.existsSync() || file.lengthSync() != chosen.sizeBytes) {
    final response = await http.get(Uri.parse(chosen.url!));
    if (response.statusCode != 200) {
      throw ApiError(
        'The server didn’t send the book (${response.statusCode}).',
      );
    }
    await file.writeAsBytes(response.bodyBytes, flush: true);
  }
  return (path: path, format: chosen.format);
}

/// Where the reader left [work]: the server's, or this device's when it's
/// newer (read offline, or the server was away).
Future<({String? locator, double? fraction})> _place(WorkSummary work) async {
  final local = await _localPlace(work.id);
  try {
    final data = await getIt<GraphqlService>().run(
      GReadingPlaceReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.id = work.id,
      ),
      server: work.server,
      timeout: const Duration(seconds: 6),
    );
    final user = data.work?.userData;
    final server = (
      locator: user?.played ?? false ? null : user?.bookLocator,
      fraction: user?.played ?? false ? null : user?.bookProgress,
      at: user?.lastPlayed,
    );
    if (local != null &&
        (server.at == null || local.at.isAfter(server.at!)) &&
        !(user?.played ?? false)) {
      return (locator: local.locator, fraction: local.fraction);
    }
    return (locator: server.locator, fraction: server.fraction);
  } on Exception {
    if (local != null) {
      return (locator: local.locator, fraction: local.fraction);
    }
    // Never read on this device and the server is away: where the server
    // last had it, as the download (or this session) remembers.
    final synced = getIt<WatchStateService>().of(work);
    return (
      locator: null,
      fraction: synced.played ? null : synced.bookProgress,
    );
  }
}

String _placeKey(String workId) => 'noflex.readingPlace.$workId';

Future<({String locator, double fraction, DateTime at})?> _localPlace(
  String workId,
) async {
  try {
    final prefs = await SharedPreferences.getInstance();
    final raw = prefs.getString(_placeKey(workId));
    if (raw == null) return null;
    final json = (jsonDecode(raw) as Map).cast<String, dynamic>();
    return (
      locator: json['locator'] as String,
      fraction: (json['fraction'] as num).toDouble(),
      at: DateTime.parse(json['at'] as String),
    );
  } on Exception {
    return null;
  }
}

class ReaderScreen extends StatefulWidget {
  const ReaderScreen({
    super.key,
    required this.work,
    required this.path,
    required this.format,
    required this.place,
  });

  final WorkSummary work;
  final String path;
  final String format;
  final ({String? locator, double? fraction}) place;

  @override
  State<ReaderScreen> createState() => _ReaderScreenState();
}

class _ReaderScreenState extends State<ReaderScreen>
    with SingleTickerProviderStateMixin {
  BookView? _view;
  final _failure = signal<String?>(null);
  final _ready = signal(false);
  final _chrome = signal(true);

  /// What the book is laid out in: the window, less a reflowing page's
  /// insets.
  Size? _size;

  /// The whole window, which taps and drags are measured across.
  var _area = Size.zero;
  Timer? _report;
  Timer? _hideChrome;
  late final List<void Function()> _stops;
  ReaderLocation? _lastSent;

  /// Pages turned by a drag or a tap: 1 is a whole page forward.
  late final _offset = AnimationController.unbounded(vsync: this);
  var _turning = false;

  // ---- search: the query, what it's found so far, and the match showing ----
  final _query = signal('');
  final _hits = signal<List<SearchHit>>(const []);
  final _searching = signal(false);
  final _shownHit = signal<int?>(null);
  StreamSubscription<SearchHit>? _searchRun;
  Timer? _searchSoon;

  /// More than this many matches says "500+" rather than reading on.
  static const _hitCap = 500;

  bool get _mobile => Platform.isAndroid || Platform.isIOS;

  /// A page of text keeps clear of the cutout; a fixed page (a PDF's, a
  /// comic's) is a picture, and fills the screen.
  bool get _reflowing => widget.format != 'pdf' && widget.format != 'cbz';

  @override
  void initState() {
    super.initState();
    _stops = [
      // New settings lay the book out again, keeping the place.
      effect(() {
        final settings = ReaderPrefs.settings.value;
        untracked(() {
          final view = _view;
          final size = _size;
          if (view != null && size != null && _ready.peek()) {
            unawaited(view.relayout(size, settings));
          }
        });
      }),
      effect(() {
        final hidden = !_chrome.value;
        untracked(() => _immersive(hidden));
      }),
    ];
    _hideChrome = Timer(
      const Duration(seconds: 3),
      () => _chrome.value = false,
    );
  }

  Future<void> _immersive(bool on) async {
    if (!_mobile) return;
    await SystemChrome.setEnabledSystemUIMode(
      on ? SystemUiMode.immersiveSticky : SystemUiMode.edgeToEdge,
    );
  }

  Future<void> _open(Size size) async {
    _size = size;
    try {
      final view = await _build();
      if (!mounted) return view.dispose();
      _view = view;
      _stops.add(
        effect(() {
          final at = view.location.value;
          if (at != null) untracked(() => _placed(at));
        }),
      );
      final place = widget.place;
      await view.start(
        size,
        ReaderPrefs.settings.peek(),
        locator: place.locator,
        fraction: place.fraction,
      );
      _ready.value = true;
    } on Object catch (error) {
      _failure.value = error is FormatException
          ? 'This book couldn’t be read: ${error.message}'
          : 'This book couldn’t be read: $error';
    }
  }

  Future<BookView> _build() async {
    void finished() {}
    switch (widget.format) {
      case 'pdf':
        return PdfView.open(widget.path, onFinished: finished);
      case 'cbz':
        final archive = ZipDecoder().decodeStream(InputFileStream(widget.path));
        return ComicView(archive, onFinished: finished);
      default:
        final archive = ZipDecoder().decodeStream(InputFileStream(widget.path));
        return EpubView(archive, onFinished: finished);
    }
  }

  void _placed(ReaderLocation at) {
    unawaited(_saveLocal(at));
    final watch = getIt<WatchStateService>();
    final work = widget.work;
    watch.set(
      work.id,
      watch
          .of(work)
          .copyWith(bookProgress: at.fraction, played: at.atEnd ? true : null),
    );
    _report?.cancel();
    _report = Timer(const Duration(milliseconds: 1500), () => _send(at));
  }

  Future<void> _saveLocal(ReaderLocation at) async {
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setString(
        _placeKey(widget.work.id),
        jsonEncode({
          'locator': at.locator,
          'fraction': at.fraction,
          'at': DateTime.now().toUtc().toIso8601String(),
        }),
      );
    } on Exception {
      // The server has it.
    }
  }

  Future<void> _send(ReaderLocation at) async {
    if (identical(at, _lastSent)) return;
    _lastSent = at;
    var locator = at.locator;
    // The server keeps 1 KB of place; a deeper CFI falls back to its chapter.
    if (utf8.encode(locator).length > 1024) {
      locator = '${locator.substring(0, locator.indexOf('!'))}!/4)';
    }
    if (locator.isEmpty) return;
    try {
      await getIt<GraphqlService>().run(
        GReportReadingProgressReq(
          (b) => b.vars
            ..id = widget.work.id
            ..locator = locator
            ..progress = at.fraction.clamp(0.0, 1.0),
        ),
        server: widget.work.server,
      );
    } on Exception {
      // Kept here; the next turn or the next open sends it.
    }
  }

  @override
  void dispose() {
    for (final stop in _stops) {
      stop();
    }
    _report?.cancel();
    _hideChrome?.cancel();
    _searchSoon?.cancel();
    unawaited(_searchRun?.cancel());
    final last = _view?.location.peek();
    if (last != null) unawaited(_send(last));
    _view?.dispose();
    _offset.dispose();
    unawaited(_immersive(false));
    super.dispose();
  }

  // ---- turning -----------------------------------------------------------------

  bool get _still => MediaQuery.disableAnimationsOf(context);

  Future<void> _turn(int delta) async {
    final view = _view;
    if (view == null || _turning || !view.canTurn(delta)) return;
    _chrome.value = false;
    if (_still) {
      await view.turn(delta);
      return;
    }
    _turning = true;
    try {
      await _offset.animateTo(
        delta.toDouble(),
        duration: const Duration(milliseconds: 280),
        curve: NfMotion.easeOut,
      );
      await view.turn(delta);
      _offset.value = 0;
    } finally {
      _turning = false;
    }
  }

  void _dragUpdate(DragUpdateDetails details) {
    final view = _view;
    final width = _area.width;
    if (view == null || _turning || width == 0) return;
    var next = _offset.value - details.delta.dx / width;
    final way = next.sign.toInt();
    // Nothing that way: it gives a little, then holds.
    if (way != 0 && !view.canTurn(way)) next = next.clamp(-0.12, 0.12);
    _offset.value = next.clamp(-1.0, 1.0);
  }

  Future<void> _dragEnd(DragEndDetails details) async {
    final view = _view;
    if (view == null || _turning) return;
    final velocity =
        -(details.primaryVelocity ?? 0) / math.max(1.0, _area.width);
    final at = _offset.value;
    var delta = 0;
    if (at.abs() > 0.22 || velocity.abs() > 0.6) {
      delta = (velocity.abs() > 0.6 ? velocity : at).sign.toInt();
    }
    if (delta != 0 && !view.canTurn(delta)) delta = 0;
    _turning = true;
    try {
      await _offset.animateTo(
        delta.toDouble(),
        duration: Duration(milliseconds: _still ? 0 : 220),
        curve: NfMotion.easeOut,
      );
      if (delta != 0) {
        _chrome.value = false;
        await view.turn(delta);
      }
      _offset.value = 0;
    } finally {
      _turning = false;
    }
  }

  void _tap(TapUpDetails details) {
    final x = details.localPosition.dx / math.max(1.0, _area.width);
    if (x < 0.28) {
      unawaited(_turn(-1));
    } else if (x > 0.72) {
      unawaited(_turn(1));
    } else {
      _hideChrome?.cancel();
      _chrome.value = !_chrome.value;
    }
  }

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.arrowRight ||
        key == LogicalKeyboardKey.arrowDown ||
        key == LogicalKeyboardKey.pageDown ||
        key == LogicalKeyboardKey.space) {
      unawaited(_turn(1));
    } else if (key == LogicalKeyboardKey.arrowLeft ||
        key == LogicalKeyboardKey.arrowUp ||
        key == LogicalKeyboardKey.pageUp) {
      unawaited(_turn(-1));
    } else if (key == LogicalKeyboardKey.slash &&
        (_view?.searchable ?? false)) {
      unawaited(_openSearch());
    } else if (key == LogicalKeyboardKey.escape) {
      if (_shownHit.value != null) {
        _endSearch();
      } else {
        Navigator.of(context).maybePop();
      }
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  // ---- search ------------------------------------------------------------------

  /// Searches for [query] a moment after the typing stops.
  void _searchFor(String query) {
    _query.value = query;
    _searchSoon?.cancel();
    _searchSoon = Timer(const Duration(milliseconds: 220), _runSearch);
  }

  void _runSearch() {
    final view = _view;
    unawaited(_searchRun?.cancel());
    _searchRun = null;
    _shownHit.value = null;
    _hits.value = const [];
    final query = _query.peek().trim();
    if (view == null || query.length < 2) {
      _searching.value = false;
      view?.clearSearch();
      return;
    }
    _searching.value = true;
    final found = <SearchHit>[];
    late final StreamSubscription<SearchHit> run;
    void done() {
      if (!identical(_searchRun, run)) return;
      _hits.value = List.unmodifiable(found);
      _searching.value = false;
    }

    run = view
        .search(query)
        .listen(
          (hit) {
            found.add(hit);
            // A long book fills the list as it goes rather than all at the end.
            if (found.length % 20 == 0) _hits.value = List.unmodifiable(found);
            if (found.length >= _hitCap) {
              unawaited(run.cancel());
              done();
            }
          },
          onError: (Object _) => done(),
          onDone: done,
        );
    _searchRun = run;
  }

  /// Shows the [index]th match, marked on its page.
  Future<void> _showHit(int index) async {
    final hits = _hits.peek();
    if (index < 0 || index >= hits.length) return;
    _shownHit.value = index;
    await _view?.goTo(hits[index].target);
  }

  void _endSearch() {
    _searchSoon?.cancel();
    unawaited(_searchRun?.cancel());
    _searchRun = null;
    batch(() {
      _query.value = '';
      _hits.value = const [];
      _searching.value = false;
      _shownHit.value = null;
    });
    _view?.clearSearch();
  }

  /// The search beside the book on a wide window, a sheet on a phone.
  Future<void> _openSearch() async {
    _hideChrome?.cancel();
    final picked = await getIt<NavService>().openSideSheet<int>(
      (context) => _SearchPanel(state: this),
      width: 400,
    );
    if (picked != null) {
      _chrome.value = false;
      await _showHit(picked);
    }
  }

  // ---- drawing -----------------------------------------------------------------

  @override
  Widget build(BuildContext context) =>
      SignalBuilder(builder: (context) => _frame(context));

  Widget _frame(BuildContext context) {
    final settings = ReaderPrefs.settings.value;
    final insets = _reflowing ? readerPageInsets(context) : EdgeInsets.zero;
    return Focus(
      autofocus: true,
      onKeyEvent: _key,
      child: Scaffold(
        backgroundColor: settings.paper,
        // The search's keyboard goes over the book; laying it out again
        // under the keyboard would only move the words.
        resizeToAvoidBottomInset: false,
        body: LayoutBuilder(
          builder: (context, constraints) {
            _area = constraints.biggest;
            final size = insets.deflateSize(_area);
            if (_size == null) {
              unawaited(_open(size));
            } else if (_size != size && _ready.peek()) {
              _size = size;
              unawaited(_view?.relayout(size, ReaderPrefs.settings.peek()));
            }
            return Stack(
              fit: StackFit.expand,
              children: [
                SignalBuilder(
                  builder: (context) => _pages(context, settings, insets),
                ),
                _Chrome(state: this, settings: settings),
                _SearchBar(state: this, settings: settings),
              ],
            );
          },
        ),
      ),
    );
  }

  Widget _pages(
    BuildContext context,
    ReaderSettings settings,
    EdgeInsets insets,
  ) {
    final failure = _failure.value;
    if (failure != null) {
      return Center(
        child: Padding(
          padding: const EdgeInsets.all(32),
          child: Text(
            failure,
            textAlign: TextAlign.center,
            style: nfText(15, color: settings.ink),
          ),
        ),
      );
    }
    final view = _view;
    if (!_ready.value || view == null) {
      return Center(
        child: SizedBox.square(
          dimension: 24,
          child: CircularProgressIndicator(strokeWidth: 2, color: settings.ink),
        ),
      );
    }
    view.revision.value;
    final zoomed = pageZoomed.value;
    final width = _area.width;
    return Listener(
      onPointerSignal: (event) {
        if (event is PointerScrollEvent && !zoomed) {
          final dy = event.scrollDelta.dy;
          if (dy.abs() > 4) unawaited(_turn(dy > 0 ? 1 : -1));
        }
      },
      child: GestureDetector(
        behavior: HitTestBehavior.opaque,
        onTapUp: _tap,
        onHorizontalDragUpdate: zoomed ? null : _dragUpdate,
        onHorizontalDragEnd: zoomed ? null : _dragEnd,
        child: AnimatedBuilder(
          animation: _offset,
          builder: (context, _) {
            final offset = _offset.value;
            return ClipRect(
              child: Stack(
                fit: StackFit.expand,
                children: [
                  for (final delta in const [-1, 1, 0])
                    if (delta == 0 || (offset * delta) > 0)
                      if (view.page(context, delta) case final page?)
                        Transform.translate(
                          offset: Offset((delta - offset) * width, 0),
                          child: DecoratedBox(
                            decoration: BoxDecoration(
                              color: settings.paper,
                              boxShadow: [
                                if (offset != 0)
                                  const BoxShadow(
                                    color: Color(0x40000000),
                                    blurRadius: 24,
                                  ),
                              ],
                            ),
                            // The paper runs under the cutout; the words don't.
                            child: Padding(padding: insets, child: page),
                          ),
                        ),
                ],
              ),
            );
          },
        ),
      ),
    );
  }
}

class _Chrome extends SignalWidget {
  const _Chrome({required this.state, required this.settings});

  final _ReaderScreenState state;
  final ReaderSettings settings;

  @override
  Widget build(BuildContext context) {
    // Both read every time: a short-circuit would leave the bar deaf to the
    // book becoming ready, and without its contents, search and place.
    final chrome = state._chrome.value;
    final ready = state._ready.value;
    final shown = chrome || !ready;
    final at = state._view?.location.value;
    final still = MediaQuery.disableAnimationsOf(context);
    final bar = Color.alphaBlend(
      settings.ink.withValues(alpha: 0.06),
      settings.paper,
    ).withValues(alpha: 0.97);
    final ink = settings.ink;
    final insets = readerChromeInsets(context);
    return IgnorePointer(
      ignoring: !shown,
      child: AnimatedOpacity(
        opacity: shown ? 1 : 0,
        duration: still ? Duration.zero : NfMotion.fast,
        child: Column(
          children: [
            Container(
              color: bar,
              padding: EdgeInsets.fromLTRB(
                4 + insets.left,
                insets.top + 4,
                4 + insets.right,
                4,
              ),
              child: Row(
                children: [
                  NfIconButton(
                    icon: PhosphorIconsRegular.arrowLeft,
                    label: 'Close the book',
                    color: ink,
                    onPressed: () => Navigator.of(context).maybePop(),
                  ),
                  const SizedBox(width: 4),
                  Expanded(
                    child: Column(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        Text(
                          state.widget.work.title,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: nfText(15, weight: 650, color: ink),
                        ),
                        if (at != null && at.section.isNotEmpty)
                          Text(
                            at.section,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            style: nfText(
                              12,
                              color: ink.withValues(alpha: 0.6),
                            ),
                          ),
                      ],
                    ),
                  ),
                  if (state._view?.toc.value.isNotEmpty ?? false)
                    NfIconButton(
                      icon: PhosphorIconsRegular.listBullets,
                      label: 'Contents',
                      color: ink,
                      onPressed: () => _openToc(state),
                    ),
                  if (state._view?.searchable ?? false)
                    NfIconButton(
                      icon: PhosphorIconsRegular.magnifyingGlass,
                      label: 'Search in book',
                      color: ink,
                      onPressed: state._openSearch,
                    ),
                  NfIconButton(
                    icon: PhosphorIconsRegular.textAa,
                    label: 'Reading settings',
                    color: ink,
                    onPressed: () =>
                        _openSettings(state._view?.reflows ?? true),
                  ),
                ],
              ),
            ),
            const Spacer(),
            if (at != null)
              Container(
                color: bar,
                padding: EdgeInsets.fromLTRB(
                  16 + insets.left,
                  6,
                  16 + insets.right,
                  insets.bottom + 10,
                ),
                child: Column(
                  mainAxisSize: MainAxisSize.min,
                  children: [
                    SliderTheme(
                      data: SliderTheme.of(context).copyWith(
                        trackHeight: 3,
                        activeTrackColor: ink,
                        inactiveTrackColor: ink.withValues(alpha: 0.18),
                        thumbColor: ink,
                        overlayColor: ink.withValues(alpha: 0.1),
                        thumbShape: const RoundSliderThumbShape(
                          enabledThumbRadius: 6,
                        ),
                      ),
                      child: _FractionSlider(state: state, at: at),
                    ),
                    Text(
                      '${(at.fraction * 100).floor()}% · ${at.detail}',
                      style: nfText(12, color: ink.withValues(alpha: 0.7)),
                    ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }

  Future<void> _openToc(_ReaderScreenState state) async {
    final view = state._view;
    if (view == null) return;
    final current = view.location.peek()?.section;
    final target = await getIt<NavService>().openSheet<String>(
      (context) => Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          Padding(
            padding: const EdgeInsets.fromLTRB(22, 20, 22, 8),
            child: Text('Contents', style: NfType.sectionTitle),
          ),
          Flexible(
            child: ListView(
              shrinkWrap: true,
              padding: const EdgeInsets.only(bottom: 16),
              children: [
                for (final item in view.toc.peek())
                  InkWell(
                    onTap: () => Navigator.of(context).pop(item.target),
                    child: Padding(
                      padding: EdgeInsets.fromLTRB(
                        22.0 + math.min(item.depth, 4) * 16,
                        12,
                        22,
                        12,
                      ),
                      child: Text(
                        item.label,
                        style: nfText(
                          14.5,
                          weight: item.label == current ? 650 : 450,
                          color: item.label == current
                              ? NfColors.accent
                              : item.depth > 0
                              ? NfColors.text2
                              : NfColors.text,
                        ),
                      ),
                    ),
                  ),
              ],
            ),
          ),
        ],
      ),
    );
    if (target != null) {
      state._chrome.value = false;
      await view.goTo(target);
    }
  }
}

class _FractionSlider extends StatefulWidget {
  const _FractionSlider({required this.state, required this.at});
  final _ReaderScreenState state;
  final ReaderLocation at;

  @override
  State<_FractionSlider> createState() => _FractionSliderState();
}

class _FractionSliderState extends State<_FractionSlider> {
  final _dragging = signal<double?>(null);

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) => Slider(
      value: (_dragging.value ?? widget.at.fraction).clamp(0.0, 1.0),
      semanticFormatterCallback: (value) => '${(value * 100).round()}%',
      onChanged: (value) => _dragging.value = value,
      onChangeEnd: (value) {
        _dragging.value = null;
        unawaited(widget.state._view?.goToFraction(value));
      },
    ),
  );
}

Future<void> _openSettings(bool reflows) => getIt<NavService>().openSheet<void>(
  (context) => SignalBuilder(
    builder: (context) {
      final settings = ReaderPrefs.settings.value;
      void set(ReaderSettings next) => ReaderPrefs.set(next);
      Widget row(String label, Widget child) => Padding(
        padding: const EdgeInsets.only(top: 18),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(label.toUpperCase(), style: NfType.eyebrow),
            const SizedBox(height: 8),
            child,
          ],
        ),
      );
      return SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(22, 20, 22, 24),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          mainAxisSize: MainAxisSize.min,
          children: [
            Text('Reading', style: NfType.sectionTitle),
            row(
              'Theme',
              Row(
                children: [
                  for (final (theme, label) in const [
                    (ReaderTheme.dark, 'Dark'),
                    (ReaderTheme.sepia, 'Sepia'),
                    (ReaderTheme.light, 'Light'),
                  ])
                    Padding(
                      padding: const EdgeInsets.only(right: 12),
                      child: _Swatch(
                        theme: theme,
                        label: label,
                        selected: settings.theme == theme,
                        onTap: () => set(settings.copyWith(theme: theme)),
                      ),
                    ),
                ],
              ),
            ),
            if (reflows) ...[
              row(
                'Text size',
                Row(
                  children: [
                    NfIconButton(
                      icon: PhosphorIconsRegular.minus,
                      label: 'Smaller text',
                      onPressed: settings.scale <= 0.7
                          ? null
                          : () => set(
                              settings.copyWith(
                                scale:
                                    ((settings.scale - 0.1) * 10).round() / 10,
                              ),
                            ),
                    ),
                    SizedBox(
                      width: 64,
                      child: Text(
                        '${(settings.scale * 100).round()}%',
                        textAlign: TextAlign.center,
                        style: nfText(15, weight: 600),
                      ),
                    ),
                    NfIconButton(
                      icon: PhosphorIconsRegular.plus,
                      label: 'Larger text',
                      onPressed: settings.scale >= 2.0
                          ? null
                          : () => set(
                              settings.copyWith(
                                scale:
                                    ((settings.scale + 0.1) * 10).round() / 10,
                              ),
                            ),
                    ),
                  ],
                ),
              ),
              row(
                'Font',
                Wrap(
                  spacing: 8,
                  children: [
                    for (final (font, label) in const [
                      (ReaderFont.serif, 'Serif'),
                      (ReaderFont.sans, 'Sans'),
                    ])
                      NfChip(
                        label,
                        selected: settings.font == font,
                        onTap: () => set(settings.copyWith(font: font)),
                        size: NfChipSize.regular,
                      ),
                  ],
                ),
              ),
              row(
                'Line spacing',
                Wrap(
                  spacing: 8,
                  children: [
                    for (final (value, label) in const [
                      (1.3, 'Tight'),
                      (1.6, 'Normal'),
                      (1.9, 'Loose'),
                    ])
                      NfChip(
                        label,
                        selected: settings.lineHeight == value,
                        onTap: () => set(settings.copyWith(lineHeight: value)),
                        size: NfChipSize.regular,
                      ),
                  ],
                ),
              ),
              row(
                'Margins',
                Wrap(
                  spacing: 8,
                  children: [
                    for (final (value, label) in const [
                      (0.0, 'Narrow'),
                      (1.0, 'Normal'),
                      (2.0, 'Wide'),
                    ])
                      NfChip(
                        label,
                        selected: settings.margin == value,
                        onTap: () => set(settings.copyWith(margin: value)),
                        size: NfChipSize.regular,
                      ),
                  ],
                ),
              ),
            ],
            Padding(
              padding: const EdgeInsets.only(top: 18),
              child: Row(
                children: [
                  Expanded(
                    child: Text(
                      'Two pages side by side on wide screens',
                      style: nfText(14.5, color: NfColors.text2),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Switch(
                    value: settings.spread,
                    onChanged: (on) => set(settings.copyWith(spread: on)),
                  ),
                ],
              ),
            ),
          ],
        ),
      );
    },
  ),
);

class _Swatch extends StatelessWidget {
  const _Swatch({
    required this.theme,
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final ReaderTheme theme;
  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    button: true,
    selected: selected,
    label: label,
    excludeSemantics: true,
    child: InkWell(
      onTap: onTap,
      borderRadius: BorderRadius.circular(NfRadii.m),
      child: Column(
        children: [
          AnimatedContainer(
            duration: NfMotion.fast,
            width: 64,
            height: 44,
            alignment: Alignment.center,
            decoration: BoxDecoration(
              color: Paper.of(theme),
              borderRadius: BorderRadius.circular(NfRadii.s),
              border: Border.all(
                color: selected ? NfColors.accent : NfColors.lineStrong,
                width: selected ? 2 : 1,
              ),
            ),
            child: Text(
              'Aa',
              style: TextStyle(
                fontFamily: 'serif',
                fontSize: 17,
                color: Paper.inkOf(theme),
              ),
            ),
          ),
          const SizedBox(height: 6),
          Text(label, style: NfType.caption),
        ],
      ),
    ),
  );
}

/// The search: a field, how many it's found, and every match with the words
/// around it. Picking one closes it on that match.
class _SearchPanel extends StatefulWidget {
  const _SearchPanel({required this.state});
  final _ReaderScreenState state;

  @override
  State<_SearchPanel> createState() => _SearchPanelState();
}

class _SearchPanelState extends State<_SearchPanel> {
  late final _field = TextEditingController(text: widget.state._query.peek());
  final _list = ScrollController();

  /// The match showing, to scroll the list to.
  final _shown = GlobalKey();

  double? _keyboard;

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // The keyboard rising shortens the list: keep the match in what's left.
    final keyboard = MediaQuery.viewInsetsOf(context).bottom;
    if (keyboard != _keyboard) {
      _keyboard = keyboard;
      _revealShown();
    }
  }

  @override
  void dispose() {
    _field.dispose();
    _list.dispose();
    super.dispose();
  }

  /// Scrolls the match showing into the list's view once it's laid out.
  /// Rows far down aren't built yet, so it jumps to where the rows built so
  /// far put it, and tries again from there.
  void _revealShown([int tries = 4]) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted) return;
      final index = widget.state._shownHit.peek();
      final count = widget.state._hits.peek().length;
      if (index == null || index >= count || !_list.hasClients) return;
      final row = _shown.currentContext;
      if (row != null) {
        unawaited(Scrollable.ensureVisible(row, alignment: 0.5));
        return;
      }
      if (tries == 0) return;
      final position = _list.position;
      final perRow =
          (position.maxScrollExtent + position.viewportDimension) / count;
      _list.jumpTo(
        (index * perRow - position.viewportDimension / 2).clamp(
          0.0,
          position.maxScrollExtent,
        ),
      );
      _revealShown(tries - 1);
    });
  }

  @override
  Widget build(BuildContext context) {
    final compact = context.windowClass.isCompact;
    final size = MediaQuery.sizeOf(context);
    final keyboard = MediaQuery.viewInsetsOf(context).bottom;
    final top = MediaQuery.viewPaddingOf(context).top;
    // Opened again on a match, it lists them without calling the keyboard
    // up over them; a new search starts typing at once.
    final typing = widget.state._shownHit.peek() == null;
    return Padding(
      // Above a phone's keyboard, never under it.
      padding: EdgeInsets.only(bottom: keyboard),
      child: ConstrainedBox(
        constraints: BoxConstraints(
          maxHeight: compact
              ? math.max(
                  0.0,
                  math.min(size.height * 0.7, size.height - keyboard - top),
                )
              : double.infinity,
        ),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Padding(
              padding: const EdgeInsets.fromLTRB(14, 14, 8, 4),
              child: Row(
                children: [
                  Expanded(
                    child: TextField(
                      controller: _field,
                      autofocus: typing,
                      textInputAction: TextInputAction.search,
                      onChanged: widget.state._searchFor,
                      onSubmitted: (_) {
                        if (widget.state._hits.peek().isNotEmpty) {
                          Navigator.of(context).pop(0);
                        }
                      },
                      style: nfText(15),
                      cursorColor: NfColors.accent,
                      decoration: InputDecoration(
                        isDense: true,
                        hintText: 'Search this book',
                        hintStyle: nfText(15, color: NfColors.text3),
                        prefixIcon: const Icon(
                          PhosphorIconsRegular.magnifyingGlass,
                          size: 17,
                          color: NfColors.text3,
                        ),
                        filled: true,
                        fillColor: NfColors.surface2,
                        contentPadding: const EdgeInsets.symmetric(
                          vertical: 11,
                        ),
                        border: OutlineInputBorder(
                          borderRadius: BorderRadius.circular(NfRadii.pill),
                          borderSide: BorderSide.none,
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 4),
                  NfIconButton(
                    icon: PhosphorIconsRegular.x,
                    label: 'Close',
                    onPressed: () => Navigator.of(context).pop(),
                  ),
                ],
              ),
            ),
            Flexible(
              child: SignalBuilder(builder: (context) => _results(context)),
            ),
          ],
        ),
      ),
    );
  }

  Widget _results(BuildContext context) {
    final state = widget.state;
    final hits = state._hits.value;
    final query = state._query.value.trim();
    final shown = state._shownHit.value;
    final status = state._searching.value
        ? 'Searching…'
        : query.length < 2
        ? ''
        : hits.length == 1
        ? '1 match'
        : '${hits.length}${hits.length >= _ReaderScreenState._hitCap ? '+' : ''} matches';
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(22, 4, 22, 6),
          child: Semantics(
            liveRegion: true,
            child: Text(status, style: NfType.caption),
          ),
        ),
        Flexible(
          child: ListView.builder(
            controller: _list,
            shrinkWrap: true,
            padding: const EdgeInsets.fromLTRB(8, 0, 8, 12),
            itemCount: hits.length,
            itemBuilder: (context, index) {
              final hit = hits[index];
              return InkWell(
                key: index == shown ? _shown : null,
                borderRadius: BorderRadius.circular(NfRadii.s),
                onTap: () => Navigator.of(context).pop(index),
                child: Ink(
                  decoration: BoxDecoration(
                    color: index == shown ? NfColors.surface2 : null,
                    borderRadius: BorderRadius.circular(NfRadii.s),
                  ),
                  padding: const EdgeInsets.fromLTRB(12, 10, 12, 10),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      if (hit.section.isNotEmpty)
                        Text(
                          hit.section,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: nfText(11.5, color: NfColors.text3),
                        ),
                      const SizedBox(height: 2),
                      Text.rich(
                        TextSpan(
                          style: nfText(
                            13.5,
                            color: NfColors.text2,
                            height: 1.45,
                          ),
                          children: [
                            TextSpan(text: hit.before),
                            TextSpan(
                              text: hit.match,
                              style: const TextStyle(
                                color: NfColors.accent,
                                backgroundColor: NfColors.accentSoft,
                              ),
                            ),
                            TextSpan(text: hit.after),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              );
            },
          ),
        ),
      ],
    );
  }
}

/// While a match is showing: which of how many, the ones either side, the
/// list again, and an end to the search. It stays while the chrome is away,
/// so the viewer steps through matches with the page in full view.
class _SearchBar extends SignalWidget {
  const _SearchBar({required this.state, required this.settings});

  final _ReaderScreenState state;
  final ReaderSettings settings;

  @override
  Widget build(BuildContext context) {
    final index = state._shownHit.value;
    final hits = state._hits.value;
    final still = MediaQuery.disableAnimationsOf(context);
    final insets = readerChromeInsets(context);
    final top = insets.top;
    final chrome = state._chrome.value;
    final ink = settings.ink;
    final shown = index != null && hits.isNotEmpty;
    final more =
        state._searching.value || hits.length >= _ReaderScreenState._hitCap;
    return AnimatedPositioned(
      duration: still ? Duration.zero : NfMotion.base,
      curve: NfMotion.easeOut,
      // Below the top bar while it's up.
      top: top + (chrome ? 64 : 10),
      left: 0,
      right: 0,
      child: IgnorePointer(
        ignoring: !shown,
        child: AnimatedOpacity(
          opacity: shown ? 1 : 0,
          duration: still ? Duration.zero : NfMotion.fast,
          child: Padding(
            // A phone's width holds the query, the count and four buttons
            // only by shortening the query.
            padding: EdgeInsets.fromLTRB(
              8 + insets.left,
              0,
              8 + insets.right,
              0,
            ),
            child: Center(
              child: !shown
                  ? const SizedBox.shrink()
                  : Container(
                      padding: const EdgeInsets.fromLTRB(14, 2, 2, 2),
                      decoration: BoxDecoration(
                        color: Color.alphaBlend(
                          ink.withValues(alpha: 0.08),
                          settings.paper,
                        ).withValues(alpha: 0.97),
                        borderRadius: BorderRadius.circular(NfRadii.pill),
                        border: Border.all(color: ink.withValues(alpha: 0.14)),
                        boxShadow: const [
                          BoxShadow(
                            color: Color(0x33000000),
                            blurRadius: 18,
                            offset: Offset(0, 6),
                          ),
                        ],
                      ),
                      child: Row(
                        mainAxisSize: MainAxisSize.min,
                        children: [
                          Flexible(
                            child: ConstrainedBox(
                              constraints: const BoxConstraints(maxWidth: 160),
                              child: Text(
                                '“${state._query.value.trim()}”',
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: nfText(13, weight: 600, color: ink),
                              ),
                            ),
                          ),
                          const SizedBox(width: 10),
                          Text(
                            '${index + 1} of ${hits.length}${more ? '+' : ''}',
                            style: nfText(
                              13,
                              color: ink.withValues(alpha: 0.65),
                              features: const [FontFeature.tabularFigures()],
                            ),
                          ),
                          const SizedBox(width: 4),
                          NfIconButton(
                            icon: PhosphorIconsRegular.caretUp,
                            label: 'Previous match',
                            color: ink,
                            onPressed: index > 0
                                ? () => state._showHit(index - 1)
                                : null,
                          ),
                          NfIconButton(
                            icon: PhosphorIconsRegular.caretDown,
                            label: 'Next match',
                            color: ink,
                            onPressed: index < hits.length - 1
                                ? () => state._showHit(index + 1)
                                : null,
                          ),
                          NfIconButton(
                            icon: PhosphorIconsRegular.listBullets,
                            label: 'All matches',
                            color: ink,
                            onPressed: state._openSearch,
                          ),
                          NfIconButton(
                            icon: PhosphorIconsRegular.x,
                            label: 'End the search',
                            color: ink,
                            onPressed: state._endSearch,
                          ),
                        ],
                      ),
                    ),
            ),
          ),
        ),
      ),
    );
  }
}
