// SPDX-License-Identifier: AGPL-3.0-only
//
// The audiobook's bar and its full view as one surface a finger moves. One
// controller, [AudiobookExpansion.progress], runs from the bar (0) to the
// full view (1): dragging the bar up grows it into the player, and dragging
// the player down shrinks it back, the same transition both ways, settling by
// distance and speed as the video's pull into the mini player does
// (`PullAway`). Dragging the bar down instead puts the book away.

import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' show lerpDouble;

import 'package:material_ui/material_ui.dart';
import 'package:flutter/scheduler.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/pull_away.dart';
import 'audiobook_player.dart';
import 'audiobook_service.dart';

/// Tickers for controllers that outlive any one widget: the bar moves
/// between layouts as the window changes, and the player comes and goes.
class _Vsync implements TickerProvider {
  const _Vsync();

  @override
  Ticker createTicker(TickerCallback onTick) => Ticker(onTick);
}

/// Where a drag started, which decides what letting go means.
enum _From { bar, player }

class AudiobookExpansion {
  AudiobookExpansion();

  /// From the bar (0) to the full view (1); past 1 while dragged up beyond it.
  final progress = AnimationController.unbounded(vsync: const _Vsync());

  /// How far the bar is dragged down toward putting the book away, in
  /// logical pixels.
  final dismissal = AnimationController.unbounded(vsync: const _Vsync());

  /// Where the bar sits on screen, so the full view grows out of it.
  final barRect = signal<Rect?>(null);

  /// Where the full view's cover sits on screen, so the bar's flies to it.
  final coverRect = signal<Rect?>(null);

  /// The full view is up, or on its way: the bar itself hides meanwhile.
  final open = signal(false);

  _ExpansionRoute? _route;

  /// The surface while the bar is dragged up. Pushing a route cancels the
  /// pointers on screen, which would end the drag, so it's an overlay entry
  /// until the finger lifts.
  OverlayEntry? _entry;
  _From? _from;

  /// What the drag has asked for, before an end's resistance.
  double _raw = 0;

  /// How far the bar's top travels to reach the top of the window.
  double get _travel => math.max(1, barRect.peek()?.top ?? 600);

  bool get _still {
    final context = rootNavigatorKey.currentContext;
    return context != null && MediaQuery.disableAnimationsOf(context);
  }

  void _push() {
    if (_route != null) return;
    final navigator = rootNavigatorKey.currentState;
    if (navigator == null) return;
    final route = _route = _ExpansionRoute(this);
    open.value = true;
    unawaited(
      navigator.push(route).whenComplete(() {
        if (identical(_route, route)) _route = null;
        open.value = false;
        progress.value = 0;
      }),
    );

    _removeEntry();
  }

  void _pop() {
    final route = _route;
    _route = null;
    _removeEntry();
    open.value = false;
    if (route != null && route.isActive) route.navigator?.removeRoute(route);
  }

  void _insertEntry() {
    if (_entry != null || _route != null) return;
    final overlay = rootNavigatorKey.currentState?.overlay;
    if (overlay == null) return;
    final entry = _entry = OverlayEntry(
      builder: (_) => _Expanding(expansion: this),
    );
    overlay.insert(entry);
    open.value = true;
  }

  void _removeEntry() {
    final entry = _entry;
    _entry = null;
    if (entry == null) return;
    // The route drawing the same surface takes over on its first frame.
    SchedulerBinding.instance.addPostFrameCallback((_) => entry.remove());
  }

  /// Opens the full view, growing it out of the bar.
  Future<void> expand() async {
    _push();
    await progress.animateTo(
      1,
      duration: _still ? Duration.zero : NfMotion.sheetIn,
      curve: NfMotion.easeOut,
    );
  }

  /// Shrinks the full view back into the bar.
  Future<void> collapse() async {
    if (_route == null && _entry == null) return;
    await progress.animateTo(
      0,
      duration: _still ? Duration.zero : NfMotion.sheetIn,
      curve: NfMotion.easeOut,
    );
    _pop();
  }

  /// The full view goes at once, the book with it.
  void closed() {
    _pop();
    progress.value = 0;
  }

  // ---- dragging between the bar and the full view ----------------------------

  void startFromBar() => _start(_From.bar);
  void startFromPlayer() => _start(_From.player);

  void _start(_From from) {
    progress.stop();
    _from = from;
    _raw = progress.value.clamp(0.0, 1.0);
    if (from == _From.bar) _insertEntry();
  }

  /// A drag of [dy] logical pixels, down positive.
  void dragBy(double dy) {
    if (_from == null) return;
    final travel = _travel;
    final before = (_from == _From.bar ? progress.value : 1 - progress.value);
    _raw -= dy / travel;
    // Beyond either end it gives a little, rather than stopping dead.
    progress.value = _raw > 1
        ? 1 + PullAway.rubberBand((_raw - 1) * travel, travel) / travel
        : _raw < 0
        ? -PullAway.rubberBand(-_raw * travel, travel) / travel
        : _raw;
    final after = (_from == _From.bar ? progress.value : 1 - progress.value);
    if (PullAway.crosses(before * travel, after * travel, travel)) {
      PullAway.crossed();
    }
  }

  /// Let go at [velocity] logical pixels a second, down positive.
  Future<void> letGo(double velocity) async {
    final from = _from;
    _from = null;
    if (from == null) return;
    final travel = _travel;
    final shown = progress.value.clamp(0.0, 1.0);
    final toFull = from == _From.bar
        ? PullAway.completes(
            pulled: shown * travel,
            extent: travel,
            velocity: -velocity,
          )
        : !PullAway.completes(
            pulled: (1 - shown) * travel,
            extent: travel,
            velocity: velocity,
          );
    await (toFull ? expand() : collapse());
  }

  // ---- dragging the bar away -------------------------------------------------

  /// The bar dragged down by [dy]; it follows the finger, and never up.
  void dismissBy(double dy) =>
      dismissal.value = math.max(0, dismissal.value + dy);

  /// The bar let go while being dragged down: off and away, with the book,
  /// or back up if it wasn't far or fast enough.
  Future<void> letGoOfBar(double velocity) async {
    final height = barRect.peek()?.height ?? 72;
    // The bar is short, so its own drag counts in twice its height.
    if (!PullAway.completes(
      pulled: dismissal.value,
      extent: height * 2,
      velocity: velocity,
    )) {
      await dismissal.animateTo(
        0,
        duration: _still ? Duration.zero : NfMotion.base,
        curve: NfMotion.spring,
      );
      return;
    }
    PullAway.crossed();
    await dismissal.animateTo(
      height + 24,
      duration: _still ? Duration.zero : NfMotion.fast,
      curve: Curves.easeIn,
    );
    await putAway();
  }

  /// Stops the book and lets the bar go, offering it back.
  Future<void> putAway() async {
    final books = getIt<AudiobookService>();
    final book = books.book.peek();
    if (book == null) return;
    final at = books.position.peek();
    final wasPlaying = books.playing.peek();
    await books.close();
    dismissal.value = 0;
    getIt<ToastService>().show(
      'Stopped “${book.work.title}”',
      actionLabel: 'Undo',
      action: () =>
          unawaited(books.restore(book, positionMs: at, play: wasPlaying)),
    );
  }
}

/// The full view's route, drawn over everything while it grows or shrinks.
/// It has no transition of its own: the expansion is the transition.
class _ExpansionRoute extends PageRoute<void> {
  _ExpansionRoute(this.expansion);

  final AudiobookExpansion expansion;

  @override
  bool get opaque => false;

  @override
  Color? get barrierColor => null;

  @override
  String? get barrierLabel => null;

  @override
  bool get maintainState => true;

  @override
  Duration get transitionDuration => Duration.zero;

  @override
  Duration get reverseTransitionDuration => Duration.zero;

  @override
  Widget buildPage(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
  ) => PopScope(
    canPop: false,
    // Back shrinks it into the bar, as the minimize button does.
    onPopInvokedWithResult: (didPop, _) {
      if (!didPop) unawaited(expansion.collapse());
    },
    child: _Expanding(expansion: expansion),
  );
}

class _Expanding extends StatelessWidget {
  const _Expanding({required this.expansion});

  final AudiobookExpansion expansion;

  @override
  Widget build(BuildContext context) {
    final size = MediaQuery.sizeOf(context);
    final full = Offset.zero & size;
    const player = AudiobookScreen();
    const face = AudiobookBarFace();
    return AnimatedBuilder(
      animation: expansion.progress,
      child: player,
      builder: (context, player) {
        final p = expansion.progress.value;
        final t = p.clamp(0.0, 1.0);
        final bar =
            expansion.barRect.value ??
            Rect.fromLTWH(8, size.height - 80, size.width - 16, 72);
        // Up past the full view it lifts a little; down past the bar it
        // sinks a little.
        final lift = p > 1 ? (p - 1) * expansion._travel : 0.0;
        final sink = p < 0 ? -p * expansion._travel : 0.0;
        final rect = Rect.lerp(bar, full, t)!.translate(0, sink - lift);
        final radius = lerpDouble(NfRadii.l, 0, t)!;
        final faceOpacity = (1 - t / 0.35).clamp(0.0, 1.0);
        final playerOpacity = ((t - 0.15) / 0.6).clamp(0.0, 1.0);
        final settled = t == 1 && lift == 0;
        final thumb = Rect.fromLTWH(bar.left + 8, bar.top + 8, 48, 48);
        final cover = expansion.coverRect.value;
        return Stack(
          children: [
            Positioned.fromRect(
              rect: rect,
              child: ClipRRect(
                borderRadius: BorderRadius.circular(radius),
                child: ColoredBox(
                  color: Color.lerp(const Color(0xF0080A0C), NfColors.bg, t)!,
                  child: Stack(
                    clipBehavior: Clip.none,
                    children: [
                      OverflowBox(
                        alignment: Alignment.topCenter,
                        minWidth: size.width,
                        maxWidth: size.width,
                        minHeight: size.height,
                        maxHeight: size.height,
                        child: Opacity(
                          opacity: playerOpacity,
                          child: IgnorePointer(
                            ignoring: t < 0.5,
                            child: player,
                          ),
                        ),
                      ),
                      if (faceOpacity > 0)
                        Positioned(
                          left: 0,
                          right: 0,
                          top: 0,
                          height: bar.height,
                          child: IgnorePointer(
                            child: Opacity(opacity: faceOpacity, child: face),
                          ),
                        ),
                    ],
                  ),
                ),
              ),
            ),
            // The cover flies between the bar's thumbnail and the full
            // view's, over both, until the view settles.
            if (!settled && cover != null)
              Positioned.fromRect(
                // The full view is laid out from the surface's top centre,
                // so its cover moves with the surface.
                rect: Rect.lerp(
                  thumb.translate(0, sink),
                  cover.shift(
                    Offset(rect.center.dx - size.width / 2, rect.top),
                  ),
                  Curves.easeOut.transform(t),
                )!,
                child: IgnorePointer(
                  child: ClipRRect(
                    borderRadius: BorderRadius.circular(
                      lerpDouble(NfRadii.xs, NfRadii.l, t)!,
                    ),
                    child: const AudiobookCover(),
                  ),
                ),
              ),
          ],
        );
      },
    );
  }
}
