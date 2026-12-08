// SPDX-License-Identifier: AGPL-3.0-only
//
// The audiobook's two faces: a bar along the bottom that stays while the
// viewer browses, and a full view with the cover, the chapter playing, its
// scrubber, the transport, speed, the sleep timer and the chapters.

import 'dart:async';
import 'dart:ui' show ImageFilter;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../utils/images.dart';
import '../../widgets/ambient_glow.dart';
import '../../widgets/artwork.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_press.dart';
import '../../widgets/nf_step_selector.dart';
import '../../widgets/skip_glyph.dart';
import '../account/account_widgets.dart';
import '../player/seek_run.dart';
import 'audiobook_expansion.dart';
import 'audiobook_service.dart';
import 'books.dart';
import 'listening.dart';

const _back = 15;
const _forward = 30;

/// Opens the full player over everything, growing it out of the bar.
Future<void> openAudiobookPlayer() => getIt<AudiobookExpansion>().expand();

// ---- the bar -------------------------------------------------------------------

/// The bar along the bottom while a book plays: a tap or a drag up opens the
/// full player, a drag down puts the book away. Its height is the room the
/// page above leaves for it, and that room follows it down as it goes.
class AudiobookBar extends StatefulWidget {
  const AudiobookBar({super.key});

  @override
  State<AudiobookBar> createState() => _AudiobookBarState();
}

enum _BarDrag { expand, dismiss }

class _AudiobookBarState extends State<AudiobookBar> {
  final _key = GlobalKey();
  final _expansion = getIt<AudiobookExpansion>();
  _BarDrag? _drag;

  /// Keeps the expansion told where the bar is, so the full player grows out
  /// of it wherever the layout put it.
  void _measure(Duration _) {
    if (!mounted) return;
    final box = _key.currentContext?.findRenderObject() as RenderBox?;
    if (box == null || !box.hasSize || !box.attached) return;
    final rect = box.localToGlobal(Offset.zero) & box.size;
    if (_expansion.barRect.peek() != rect) _expansion.barRect.value = rect;
  }

  void _update(DragUpdateDetails details) {
    final dy = details.delta.dy;
    switch (_drag ??= dy < 0 ? _BarDrag.expand : _BarDrag.dismiss) {
      case _BarDrag.expand:
        if (!_expansion.open.peek()) _expansion.startFromBar();
        _expansion.dragBy(dy);
      case _BarDrag.dismiss:
        _expansion.dismissBy(dy);
    }
  }

  void _end(double velocity) {
    final drag = _drag;
    _drag = null;
    switch (drag) {
      case _BarDrag.expand:
        unawaited(_expansion.letGo(velocity));
      case _BarDrag.dismiss:
        unawaited(_expansion.letGoOfBar(velocity));
      case null:
        break;
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      if (getIt<AudiobookService>().book.value == null) {
        return const SizedBox.shrink();
      }
      final hidden = _expansion.open.value;
      SchedulerBinding.instance.addPostFrameCallback(_measure);
      return AnimatedBuilder(
        animation: _expansion.dismissal,
        builder: (context, child) {
          final height = _expansion.barRect.peek()?.height ?? 80;
          final down = _expansion.dismissal.value;
          // The page above takes back the room as the bar goes down.
          return ClipRect(
            child: Align(
              alignment: Alignment.topCenter,
              heightFactor: (1 - down / height).clamp(0.0, 1.0),
              child: Transform.translate(
                offset: Offset(0, down),
                child: Opacity(
                  opacity: (1 - down / (height * 2)).clamp(0.0, 1.0),
                  child: child,
                ),
              ),
            ),
          );
        },
        child: GestureDetector(
          onVerticalDragUpdate: _update,
          onVerticalDragEnd: (details) =>
              _end(details.velocity.pixelsPerSecond.dy),
          onVerticalDragCancel: () => _end(0),
          child: Opacity(
            // The full player draws the bar's face while it grows from here.
            opacity: hidden ? 0 : 1,
            child: KeyedSubtree(key: _key, child: const AudiobookBarFace()),
          ),
        ),
      );
    },
  );
}

/// The cover, as the bar's thumbnail, the full view's and the one flying
/// between them draw it.
class AudiobookCover extends SignalWidget {
  const AudiobookCover({super.key, this.radius = 0});
  final double radius;

  @override
  Widget build(BuildContext context) {
    final book = getIt<AudiobookService>().book.value;
    if (book == null) return const SizedBox.shrink();
    return Artwork(work: book.work, radius: radius);
  }
}

/// What the bar shows: the cover, the chapter and the transport.
class AudiobookBarFace extends SignalWidget {
  const AudiobookBarFace({super.key});

  @override
  Widget build(BuildContext context) {
    final books = getIt<AudiobookService>();
    final book = books.book.value;
    if (book == null) return const SizedBox.shrink();
    final chapters = book.chapters;
    final index = books.chapterIndex.value;
    final span = books.chapterSpanNow.value;
    final at = books.position.value;
    final chapterName = chapters.isEmpty
        ? null
        : chapterTitle(books.chapter.value, index < 0 ? 0 : index);
    final fraction = span.end > span.start
        ? ((at - span.start) / (span.end - span.start)).clamp(0.0, 1.0)
        : 0.0;
    final compact = MediaQuery.sizeOf(context).width < 560;
    return Semantics(
      container: true,
      label: 'Now playing: ${book.work.title}',
      child: Container(
        margin: const EdgeInsets.fromLTRB(8, 0, 8, 8),
        decoration: BoxDecoration(
          color: const Color(0xF0080A0C),
          borderRadius: BorderRadius.circular(NfRadii.l),
          border: Border.all(color: NfColors.lineStrong),
        ),
        clipBehavior: Clip.antiAlias,
        child: Material(
          type: MaterialType.transparency,
          child: InkWell(
            onTap: openAudiobookPlayer,
            child: Stack(
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(8, 8, 4, 10),
                  child: Row(
                    children: [
                      ClipRRect(
                        borderRadius: BorderRadius.circular(NfRadii.xs),
                        child: const SizedBox.square(
                          dimension: 48,
                          child: AudiobookCover(),
                        ),
                      ),
                      const SizedBox(width: 12),
                      Expanded(
                        child: Column(
                          crossAxisAlignment: CrossAxisAlignment.start,
                          children: [
                            Text(
                              chapterName ?? book.work.title,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: nfText(14.5, weight: 600),
                            ),
                            Text(
                              [
                                if (chapterName != null) book.work.title,
                                switch (books.sleep.value) {
                                  final SleepTimer timer =>
                                    'Sleep ${sleepLabel(timer, books)}',
                                  null => timeLeftLabel(
                                    book.totalMs - at,
                                    books.speed.value,
                                  ),
                                },
                              ].join(' · '),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: NfType.caption,
                            ),
                          ],
                        ),
                      ),
                      if (!compact)
                        NfIconButton(
                          glyph: const SkipGlyph(
                            seconds: _back,
                            forward: false,
                          ),
                          label: 'Back $_back seconds',
                          onPressed: () => books.skip(-_back * 1000),
                        ),
                      _PlayPause(size: 44),
                      if (!compact)
                        NfIconButton(
                          glyph: const SkipGlyph(
                            seconds: _forward,
                            forward: true,
                          ),
                          label: 'Forward $_forward seconds',
                          onPressed: () => books.skip(_forward * 1000),
                        ),
                      if (!compact)
                        const NfIconButton(
                          icon: PhosphorIconsRegular.caretUp,
                          iconSize: 18,
                          label: 'Open the player',
                          onPressed: openAudiobookPlayer,
                        ),
                      NfIconButton(
                        icon: PhosphorIconsRegular.x,
                        iconSize: 18,
                        label: 'Stop and close',
                        color: NfColors.text2,
                        onPressed: books.close,
                      ),
                    ],
                  ),
                ),
                Positioned(
                  left: 0,
                  right: 0,
                  bottom: 0,
                  child: LinearProgressIndicator(
                    value: fraction,
                    minHeight: 2,
                    color: NfColors.accent,
                    backgroundColor: Colors.transparent,
                  ),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _PlayPause extends SignalWidget {
  const _PlayPause({required this.size});
  final double size;

  @override
  Widget build(BuildContext context) {
    final books = getIt<AudiobookService>();
    final playing = books.playing.value;
    final waiting = books.buffering.value && playing;
    return NfPressable(
      scale: NfMotion.pressScaleSmall,
      builder: (context, onPress) => Semantics(
        button: true,
        label: playing ? 'Pause' : 'Play',
        excludeSemantics: true,
        child: Material(
          color: NfColors.text,
          shape: const CircleBorder(),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onTap: books.toggle,
            onHighlightChanged: onPress,
            child: SizedBox.square(
              dimension: size,
              child: waiting
                  ? Padding(
                      padding: EdgeInsets.all(size * 0.3),
                      child: const CircularProgressIndicator(
                        strokeWidth: 2.4,
                        color: NfColors.bg,
                      ),
                    )
                  : Icon(
                      playing
                          ? PhosphorIconsFill.pause
                          : PhosphorIconsFill.play,
                      size: size * 0.42,
                      color: NfColors.bg,
                    ),
            ),
          ),
        ),
      ),
    );
  }
}

// ---- the full view -------------------------------------------------------------

class AudiobookScreen extends StatefulWidget {
  const AudiobookScreen({super.key});

  @override
  State<AudiobookScreen> createState() => _AudiobookScreenState();
}

class _AudiobookScreenState extends State<AudiobookScreen> {
  final _books = getIt<AudiobookService>();
  final _expansion = getIt<AudiobookExpansion>();
  final _screenKey = GlobalKey();
  final _coverKey = GlobalKey();

  /// Where the cover sits in the settled view, for the bar's to fly to.
  void _measureCover(Duration _) {
    if (!mounted) return;
    final screen = _screenKey.currentContext?.findRenderObject() as RenderBox?;
    final cover = _coverKey.currentContext?.findRenderObject() as RenderBox?;
    if (screen == null || cover == null || !cover.attached || !cover.hasSize) {
      if (cover == null) _expansion.coverRect.value = null;
      return;
    }
    final rect =
        cover.localToGlobal(Offset.zero, ancestor: screen) & cover.size;
    if (_expansion.coverRect.peek() != rect) _expansion.coverRect.value = rect;
  }

  late final void Function() _stop;

  /// Where a drag of the scrubber is, until it lets go.
  final _scrub = signal<int?>(null);
  final _run = SeekRun();
  final _bubble = signal<int?>(null);
  Timer? _bubbleEnd;
  final _chaptersOpen = signal(false);

  @override
  void initState() {
    super.initState();
    // The book ended under it: nothing left to show.
    _stop = effect(() {
      if (_books.book.value == null) {
        untracked(() {
          if (mounted) _expansion.closed();
        });
      }
    });
  }

  @override
  void dispose() {
    _stop();
    _bubbleEnd?.cancel();
    super.dispose();
  }

  void _skip(int seconds) {
    unawaited(_books.skip(seconds * 1000));
    _bubble.value = _run.add(seconds);
    _bubbleEnd?.cancel();
    _bubbleEnd = Timer(SeekRun.hold, () {
      _run.end();
      if (mounted) _bubble.value = null;
    });
  }

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    switch (event.logicalKey) {
      case LogicalKeyboardKey.space:
        unawaited(_books.toggle());
      case LogicalKeyboardKey.arrowLeft:
        _skip(-_back);
      case LogicalKeyboardKey.arrowRight:
        _skip(_forward);
      case LogicalKeyboardKey.pageUp:
        unawaited(_books.previousChapter());
      case LogicalKeyboardKey.pageDown:
        unawaited(_books.nextChapter());
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    SchedulerBinding.instance.addPostFrameCallback(_measureCover);
    return _build(context);
  }

  // Dragged down anywhere the page doesn't scroll, it shrinks into the bar.
  Widget _build(BuildContext context) => GestureDetector(
    onVerticalDragStart: (_) => _expansion.startFromPlayer(),
    onVerticalDragUpdate: (details) => _expansion.dragBy(details.delta.dy),
    onVerticalDragEnd: (details) =>
        unawaited(_expansion.letGo(details.velocity.pixelsPerSecond.dy)),
    onVerticalDragCancel: () => unawaited(_expansion.letGo(0)),
    child: Focus(
      autofocus: true,
      onKeyEvent: _key,
      child: Scaffold(
        key: _screenKey,
        backgroundColor: NfColors.bg,
        body: SignalBuilder(
          builder: (context) {
            final book = _books.book.value;
            if (book == null) return const SizedBox.shrink();
            final cover = pickImage(book.work.images, ArtKind.poster);
            final wide = MediaQuery.sizeOf(context).width >= 900;
            final player = _Player(state: this, book: book);
            return Stack(
              fit: StackFit.expand,
              children: [
                // The cover, blurred to a wash of its own colour.
                Opacity(
                  opacity: 0.35,
                  child: ImageFiltered(
                    imageFilter: ImageFilter.blur(sigmaX: 60, sigmaY: 60),
                    child: Artwork(work: book.work, radius: 0),
                  ),
                ),
                const DecoratedBox(
                  decoration: BoxDecoration(
                    gradient: LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      colors: [Color(0x9907080B), Color(0xF207080B)],
                    ),
                  ),
                ),
                AmbientGlow(url: cover),
                SafeArea(
                  child: wide
                      ? Row(
                          children: [
                            Expanded(child: player),
                            SizedBox(
                              width: 380,
                              child: _ChapterPanel(books: _books),
                            ),
                          ],
                        )
                      : Stack(
                          children: [
                            player,
                            if (_chaptersOpen.value)
                              Positioned.fill(
                                child: ColoredBox(
                                  color: NfColors.bgRaised,
                                  child: Column(
                                    children: [
                                      Row(
                                        children: [
                                          const SizedBox(width: 20),
                                          Expanded(
                                            child: Text(
                                              'Chapters',
                                              style: NfType.sectionTitle,
                                            ),
                                          ),
                                          NfIconButton(
                                            icon: PhosphorIconsRegular.x,
                                            label: 'Close chapters',
                                            onPressed: () =>
                                                _chaptersOpen.value = false,
                                          ),
                                        ],
                                      ),
                                      Expanded(
                                        child: ChapterList(
                                          onPicked: () =>
                                              _chaptersOpen.value = false,
                                        ),
                                      ),
                                    ],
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
      ),
    ),
  );
}

class _Player extends SignalWidget {
  const _Player({required this.state, required this.book});

  final _AudiobookScreenState state;
  final Audiobook book;

  @override
  Widget build(BuildContext context) {
    final books = state._books;
    final size = MediaQuery.sizeOf(context);
    final wide = size.width >= 900;
    final chapters = book.chapters;
    final index = books.chapterIndex.value;
    final span = books.chapterSpanNow.value;
    final at = state._scrub.value ?? books.position.value;
    final length = span.end - span.start;
    final into = (at - span.start).clamp(0, length < 0 ? 0 : length);
    final coverSize = (size.shortestSide * 0.72).clamp(160.0, 380.0);
    final shortScreen = size.height < 640;
    final sleep = books.sleep.value;
    return Column(
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(4, 4, 4, 0),
          child: Row(
            children: [
              NfIconButton(
                icon: PhosphorIconsRegular.caretDown,
                label: 'Minimize',
                onPressed: () => unawaited(state._expansion.collapse()),
              ),
              const Spacer(),
              if (!wide && chapters.isNotEmpty)
                NfIconButton(
                  icon: PhosphorIconsRegular.listBullets,
                  label: 'Chapters',
                  onPressed: () => state._chaptersOpen.value = true,
                ),
              NfIconButton(
                icon: PhosphorIconsRegular.x,
                label: 'Stop and close',
                onPressed: books.close,
              ),
            ],
          ),
        ),
        Expanded(
          child: LayoutBuilder(
            builder: (context, constraints) => SingleChildScrollView(
              child: ConstrainedBox(
                constraints: BoxConstraints(minHeight: constraints.maxHeight),
                child: Padding(
                  padding: EdgeInsets.symmetric(horizontal: context.gutter),
                  child: Column(
                    mainAxisAlignment: MainAxisAlignment.center,
                    children: [
                      if (!shortScreen) ...[
                        AnimatedBuilder(
                          animation: state._expansion.progress,
                          // The flying cover stands in for this one until
                          // the view settles.
                          builder: (context, child) => Opacity(
                            opacity: state._expansion.progress.value == 1
                                ? 1
                                : 0,
                            child: child,
                          ),
                          child: Container(
                            key: state._coverKey,
                            width: coverSize,
                            height: coverSize,
                            decoration: BoxDecoration(
                              borderRadius: BorderRadius.circular(NfRadii.l),
                              boxShadow: const [
                                BoxShadow(
                                  color: Color(0xCC000000),
                                  offset: Offset(0, 24),
                                  blurRadius: 60,
                                  spreadRadius: -16,
                                ),
                              ],
                            ),
                            child: Artwork(work: book.work, radius: NfRadii.l),
                          ),
                        ),
                        const SizedBox(height: 28),
                      ],
                      Text(
                        book.work.title,
                        textAlign: TextAlign.center,
                        style: nfText(22, weight: 700, letterSpacing: -0.4),
                      ),
                      if (book.authors.isNotEmpty) ...[
                        const SizedBox(height: 4),
                        Text(
                          names(book.authors),
                          textAlign: TextAlign.center,
                          style: nfText(14.5, color: NfColors.text2),
                        ),
                      ],
                      if (book.narrators.isNotEmpty)
                        Text(
                          'Read by ${names(book.narrators)}',
                          textAlign: TextAlign.center,
                          style: NfType.caption,
                        ),
                      const SizedBox(height: 22),
                      ConstrainedBox(
                        constraints: const BoxConstraints(maxWidth: 560),
                        child: Column(
                          children: [
                            Text(
                              chapters.isEmpty
                                  ? 'Whole book'
                                  : chapterTitle(
                                      books.chapter.value,
                                      index < 0 ? 0 : index,
                                    ),
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: nfText(15, weight: 600),
                            ),
                            if (chapters.isNotEmpty)
                              Text(
                                'Chapter ${index < 0 ? 1 : index + 1} of ${chapters.length}',
                                style: NfType.caption,
                              ),
                            const SizedBox(height: 6),
                            _Scrubber(
                              state: state,
                              start: span.start,
                              length: length,
                            ),
                            Row(
                              children: [
                                Text(
                                  timecode(into),
                                  style: NfType.caption.copyWith(
                                    fontFeatures: NfType.tabular,
                                  ),
                                ),
                                const Spacer(),
                                Text(
                                  timeLeftLabel(
                                    book.totalMs - at,
                                    books.speed.value,
                                  ),
                                  style: NfType.caption,
                                ),
                                const Spacer(),
                                Text(
                                  '−${timecode((length - into).clamp(0, length < 0 ? 0 : length))}',
                                  style: NfType.caption.copyWith(
                                    fontFeatures: NfType.tabular,
                                  ),
                                ),
                              ],
                            ),
                            const SizedBox(height: 14),
                            Row(
                              mainAxisAlignment: MainAxisAlignment.spaceEvenly,
                              children: [
                                NfIconButton(
                                  icon: PhosphorIconsFill.skipBack,
                                  size: 52,
                                  iconSize: 24,
                                  label: 'Previous chapter',
                                  onPressed: chapters.isEmpty
                                      ? null
                                      : books.previousChapter,
                                ),
                                NfIconButton(
                                  glyph: const SkipGlyph(
                                    seconds: _back,
                                    forward: false,
                                    size: 34,
                                  ),
                                  size: 56,
                                  label: 'Back $_back seconds',
                                  onPressed: () => state._skip(-_back),
                                ),
                                const _PlayPause(size: 72),
                                NfIconButton(
                                  glyph: const SkipGlyph(
                                    seconds: _forward,
                                    forward: true,
                                    size: 34,
                                  ),
                                  size: 56,
                                  label: 'Forward $_forward seconds',
                                  onPressed: () => state._skip(_forward),
                                ),
                                NfIconButton(
                                  icon: PhosphorIconsFill.skipForward,
                                  size: 52,
                                  iconSize: 24,
                                  label: 'Next chapter',
                                  onPressed:
                                      chapters.isEmpty ||
                                          index >= chapters.length - 1
                                      ? null
                                      : books.nextChapter,
                                ),
                              ],
                            ),
                            const SizedBox(height: 18),
                            Wrap(
                              spacing: 10,
                              runSpacing: 10,
                              alignment: WrapAlignment.center,
                              children: [
                                NfChip(
                                  speedLabel(books.speed.value),
                                  selected: books.speed.value != 1,
                                  icon: PhosphorIconsRegular.gauge,
                                  onTap: openSpeedSheet,
                                  size: NfChipSize.regular,
                                ),
                                NfChip(
                                  sleep == null
                                      ? 'Sleep timer'
                                      : sleepLabel(sleep, books),
                                  selected: sleep != null,
                                  icon: PhosphorIconsRegular.moonStars,
                                  onTap: openSleepSheet,
                                  size: NfChipSize.regular,
                                ),
                              ],
                            ),
                            const SizedBox(height: 24),
                          ],
                        ),
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ),
        ),
      ],
    );
  }
}

/// A running timer as the player shows it: its countdown, or how many
/// chapters are left to play.
String sleepLabel(SleepTimer timer, AudiobookService books) => switch (timer) {
  SleepAt(:final at) => countdownLabel(
    at.difference(DateTime.now()).inMilliseconds,
  ),
  SleepAfterChapters(:final until) => chaptersLabel(
    until - (books.chapterIndex.value < 0 ? 0 : books.chapterIndex.value),
  ),
};

/// The chapter's span, with the playhead growing into the seek bubble.
class _Scrubber extends SignalWidget {
  const _Scrubber({
    required this.state,
    required this.start,
    required this.length,
  });

  final _AudiobookScreenState state;
  final int start;
  final int length;

  @override
  Widget build(BuildContext context) {
    final books = state._books;
    final at = state._scrub.value ?? books.position.value;
    final value = length <= 0
        ? 0.0
        : ((at - start) / length).clamp(0.0, 1.0).toDouble();
    final bubble = state._bubble.value;
    return LayoutBuilder(
      builder: (context, constraints) {
        // The slider's track is inset by its overlay radius.
        const inset = 12.0;
        final x = inset + (constraints.maxWidth - inset * 2) * value;
        return Stack(
          clipBehavior: Clip.none,
          children: [
            SliderTheme(
              data: SliderTheme.of(context).copyWith(
                trackHeight: 4,
                activeTrackColor: NfColors.accent,
                inactiveTrackColor: NfColors.surface3,
                thumbColor: NfColors.text,
                overlayColor: NfColors.accentSoft,
                thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 7),
              ),
              child: Slider(
                value: value,
                semanticFormatterCallback: (_) =>
                    '${timecode((at - start).clamp(0, length))} of ${timecode(length)}',
                onChanged: length <= 0
                    ? null
                    : (next) =>
                          state._scrub.value = start + (next * length).round(),
                onChangeEnd: (next) {
                  state._scrub.value = null;
                  unawaited(books.seekTo(start + (next * length).round()));
                },
              ),
            ),
            if (bubble != null)
              Positioned(
                left: x - 28,
                top: -22,
                width: 56,
                child: Center(
                  child: Container(
                    padding: const EdgeInsets.symmetric(
                      horizontal: 9,
                      vertical: 3,
                    ),
                    decoration: BoxDecoration(
                      color: NfColors.text,
                      borderRadius: BorderRadius.circular(NfRadii.pill),
                    ),
                    child: Text(
                      seekRunLabel(bubble),
                      style: nfText(12.5, weight: 700, color: NfColors.bg),
                    ),
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}

class _ChapterPanel extends StatelessWidget {
  const _ChapterPanel({required this.books});
  final AudiobookService books;

  @override
  Widget build(BuildContext context) => Container(
    margin: const EdgeInsets.fromLTRB(0, 12, 12, 12),
    decoration: BoxDecoration(
      color: const Color(0x99000000),
      borderRadius: BorderRadius.circular(NfRadii.l),
      border: Border.all(color: NfColors.line),
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(20, 18, 20, 6),
          child: Text('Chapters', style: NfType.sectionTitle),
        ),
        const Expanded(child: ChapterList()),
      ],
    ),
  );
}

/// The book's chapters, the one playing marked, each a jump. Scrolls the one
/// playing into view when it first shows.
class ChapterList extends StatefulWidget {
  const ChapterList({super.key, this.onPicked});
  final VoidCallback? onPicked;

  @override
  State<ChapterList> createState() => _ChapterListState();
}

class _ChapterListState extends State<ChapterList> {
  static const _row = 56.0;
  late final _scroll = ScrollController(
    initialScrollOffset: () {
      final index = getIt<AudiobookService>().chapterIndex.peek();
      return index > 2 ? (index - 2) * _row : 0.0;
    }(),
  );

  @override
  void dispose() {
    _scroll.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final books = getIt<AudiobookService>();
      final book = books.book.value;
      if (book == null) return const SizedBox.shrink();
      final chapters = book.chapters;
      final current = books.chapterIndex.value;
      return ListView.builder(
        controller: _scroll,
        itemExtent: _row,
        padding: const EdgeInsets.only(bottom: 16),
        itemCount: chapters.length,
        itemBuilder: (context, index) {
          final span = chapterSpan(chapters, index, book.totalMs);
          final playing = index == current;
          return InkWell(
            onTap: () {
              unawaited(books.seekTo(span.start));
              if (!books.playing.value) unawaited(books.resume());
              widget.onPicked?.call();
            },
            child: Container(
              padding: const EdgeInsets.symmetric(horizontal: 20),
              color: playing ? NfColors.accentSoft : null,
              child: Row(
                children: [
                  SizedBox(
                    width: 28,
                    child: playing
                        ? const Icon(
                            PhosphorIconsFill.speakerHigh,
                            size: 16,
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
                      chapterTitle(chapters[index], index),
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
                    timecode(span.end - span.start),
                    style: NfType.caption.copyWith(
                      fontFeatures: NfType.tabular,
                    ),
                  ),
                ],
              ),
            ),
          );
        },
      );
    },
  );
}

Future<void> openSpeedSheet() => getIt<NavService>().openSheet<void>(
  (context) => SignalBuilder(
    builder: (context) {
      final books = getIt<AudiobookService>();
      return Padding(
        padding: const EdgeInsets.fromLTRB(22, 20, 22, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Speed', style: NfType.sectionTitle),
            const SizedBox(height: 10),
            NfStepSelector(
              value: books.speed.value,
              stepper: speedStepper,
              format: speedLabel,
              onChanged: books.setSpeed,
              label: 'Playback speed',
              presets: speedPresets,
              reset: speedDefault,
              parse: parseSpeed,
              hint:
                  'For this book, on every device. Tap the speed to type one.',
            ),
          ],
        ),
      );
    },
  ),
);

Future<void> openSleepSheet() =>
    getIt<NavService>().openSheet<void>((context) => const _SleepSheet());

class _SleepSheet extends StatefulWidget {
  const _SleepSheet();

  @override
  State<_SleepSheet> createState() => _SleepSheetState();
}

class _SleepSheetState extends State<_SleepSheet> {
  final _books = getIt<AudiobookService>();

  /// What the viewer is lining up: a length of their own, and a number of
  /// chapters.
  final _minutes = signal(45);
  final _chapters = signal(1);

  /// Ticks the countdown while the sheet is open.
  final _now = signal(DateTime.now());
  late final Timer _clock;

  @override
  void initState() {
    super.initState();
    _clock = Timer.periodic(
      const Duration(milliseconds: 500),
      (_) => _now.value = DateTime.now(),
    );
  }

  @override
  void dispose() {
    _clock.cancel();
    super.dispose();
  }

  void _start(void Function() start) {
    start();
    Navigator.of(context).maybePop();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      _now.value;
      final books = _books;
      final timer = books.sleep.value;
      final chapters = books.book.value?.chapters ?? const <BookChapter>[];
      final phone =
          defaultTargetPlatform == TargetPlatform.android ||
          defaultTargetPlatform == TargetPlatform.iOS;
      return SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(22, 20, 22, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Sleep timer', style: NfType.sectionTitle),
            const SizedBox(height: 10),
            if (timer != null) ...[
              Text(
                sleepLabel(timer, books),
                textAlign: TextAlign.center,
                style: nfText(
                  34,
                  weight: 750,
                  letterSpacing: -0.8,
                  color: NfColors.accent,
                ).copyWith(fontFeatures: NfType.tabular),
              ),
              Text(
                timer is SleepAt
                    ? 'until the book pauses'
                    : 'then the book pauses',
                textAlign: TextAlign.center,
                style: NfType.caption,
              ),
              const SizedBox(height: 10),
              Row(
                mainAxisAlignment: MainAxisAlignment.center,
                children: [
                  NfButton(
                    label: timer is SleepAt ? '+5 min' : '+1 chapter',
                    size: NfButtonSize.small,
                    onPressed: books.extendSleep,
                  ),
                  const SizedBox(width: 8),
                  NfButton(
                    label: 'Cancel',
                    size: NfButtonSize.small,
                    style: NfButtonStyle.ghost,
                    onPressed: books.cancelSleep,
                  ),
                ],
              ),
              const Divider(height: 28, color: NfColors.line),
            ],
            NfStepSelector(
              value: _minutes.value.toDouble(),
              stepper: sleepFineStepper,
              format: durationLabel,
              onChanged: (minutes) => _minutes.value = minutes.round(),
              label: 'Sleep timer length',
              presets: [for (final minutes in sleepPresets) minutes.toDouble()],
              onPick: (minutes) => _start(() => books.sleepIn(minutes.round())),
              selected: timer is SleepAt ? timer.minutes.toDouble() : -1,
              parse: (text) => parseDuration(text)?.toDouble(),
              hint: 'Up to 12 h. Tap the length to type one, as 1:30 or 90.',
            ),
            const SizedBox(height: 12),
            Center(
              child: NfButton(
                label: 'Pause in ${durationLabel(_minutes.value)}',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                onPressed: () => _start(() => books.sleepIn(_minutes.peek())),
              ),
            ),
            if (chapters.isNotEmpty) ...[
              const Divider(height: 28, color: NfColors.line),
              Wrap(
                alignment: WrapAlignment.center,
                crossAxisAlignment: WrapCrossAlignment.center,
                spacing: 8,
                runSpacing: 8,
                children: [
                  Text('End of', style: nfText(14.5, color: NfColors.text2)),
                  NfStepSelector(
                    compact: true,
                    value: _chapters.value.toDouble(),
                    stepper: chaptersStepper,
                    format: (count) => count == 1
                        ? 'this chapter'
                        : '${count.round()} chapters',
                    onChanged: (count) => _chapters.value = count.round(),
                    label: 'Chapters to play',
                  ),
                  NfButton(
                    label: 'Set',
                    size: NfButtonSize.small,
                    onPressed: () => _start(
                      () => books.sleepAfterChapters(_chapters.peek()),
                    ),
                  ),
                ],
              ),
            ],
            if (phone) ...[
              const Divider(height: 28, color: NfColors.line),
              AccountToggle(
                title: 'Shake to add time',
                detail: 'A shake while the timer runs adds 5 minutes.',
                value: books.shakeToExtend.value,
                onChanged: (on) => unawaited(books.rememberShakeToExtend(on)),
              ),
            ],
          ],
        ),
      );
    },
  );
}
