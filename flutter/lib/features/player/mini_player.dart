// SPDX-License-Identifier: AGPL-3.0-only
//
// What's playing, kept small while the viewer browses: a card floating over the
// content, anywhere it's dragged to, sized by its handle or a pinch, and
// thrown off a side to put it away. It draws the full player's own controller,
// so minimizing and expanding leave the stream alone, and the picture flies
// between them.

import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' show lerpDouble;

import 'package:flutter/gestures.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/rendering.dart';
import 'package:media_kit_video/media_kit_video.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/pip_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import 'mini_geometry.dart';
import 'playback_service.dart';
import 'player_controller.dart';
import 'video_surface.dart';

const _pictureTag = 'noflex.player.picture';

/// Room around the floating card for its resize handle, which straddles the
/// corner.
const _grip = 12.0;
const _margin = 16.0;
const _revealFor = Duration(milliseconds: 2600);

/// How fast the players' controls come and go on a tap, full or mini: quick
/// enough that the tap seems to do it.
const controlsFade = Duration(milliseconds: 100);

/// The picture, the same texture or native layer wherever it's drawn. [radius]
/// is the corners it's drawn with, for the flight between the full player and
/// the mini one.
class PlayerPicture extends StatelessWidget {
  const PlayerPicture({
    super.key,
    required this.player,
    this.radius = 0,
    this.hero = true,
    this.fill = Colors.black,
  });

  final PlayerController player;
  final double radius;
  final bool hero;

  /// The bars beside the picture: the full player leaves them clear for its
  /// blurred backdrop.
  final Color fill;

  @override
  Widget build(BuildContext context) {
    final video = switch (player.video) {
      final controller? => Video(
        controller: controller,
        controls: NoVideoControls,
        fill: fill,
        // libmpv draws subtitles into the picture through libass.
        subtitleViewConfiguration: const SubtitleViewConfiguration(
          visible: false,
        ),
      ),
      null => _NativeVideo(player: player, radius: radius, fill: fill),
    };
    if (!hero) return video;
    return _PipSource(
      child: Hero(
        tag: _pictureTag,
        flightShuttleBuilder: _shuttle,
        child: video,
      ),
    );
  }
}

/// The native layer's view, at the video's shape inside the box so [fill]
/// draws the bars beside it.
class _NativeVideo extends SignalWidget {
  const _NativeVideo({
    required this.player,
    required this.radius,
    required this.fill,
  });

  final PlayerController player;
  final double radius;
  final Color fill;

  @override
  Widget build(BuildContext context) {
    final handle = player.surfaceHandle.value;
    final size = player.videoSize.value;
    if (handle == null) return ColoredBox(color: fill);
    final picture = NativePicture(handle: handle, radius: radius);
    return ColoredBox(
      color: fill,
      child: size == null
          ? picture
          : Center(
              child: AspectRatio(aspectRatio: size.aspectRatio, child: picture),
            ),
    );
  }
}

/// Tells picture-in-picture where the picture is whenever it's painted
/// somewhere new, so Android's window grows out of it.
class _PipSource extends SingleChildRenderObjectWidget {
  const _PipSource({required super.child});

  @override
  RenderObject createRenderObject(BuildContext context) => _RenderPipSource();
}

class _RenderPipSource extends RenderProxyBox {
  PipService get _pip => getIt<PipService>();

  @override
  void paint(PaintingContext context, Offset offset) {
    super.paint(context, offset);
    if (_pip.supported) {
      _pip.source(localToGlobal(Offset.zero) & size, from: this);
    }
  }

  @override
  void detach() {
    if (_pip.supported) _pip.forget(this);
    super.detach();
  }
}

Widget _shuttle(
  BuildContext context,
  Animation<double> animation,
  HeroFlightDirection direction,
  BuildContext from,
  BuildContext to,
) {
  double radiusOf(BuildContext hero) =>
      hero.findAncestorWidgetOfExactType<PlayerPicture>()?.radius ?? 0;
  // A pop runs its route's animation backwards, from 1.
  final (start, end) = direction == HeroFlightDirection.push
      ? (radiusOf(from), radiusOf(to))
      : (radiusOf(to), radiusOf(from));
  final player = to.findAncestorWidgetOfExactType<PlayerPicture>()?.player;
  if (player != null && player.video == null) {
    // A platform view rounds its own corners; only the black under it is
    // clipped.
    return AnimatedBuilder(
      animation: animation,
      builder: (context, _) {
        final radius = lerpDouble(start, end, animation.value)!;
        return Stack(
          fit: StackFit.expand,
          children: [
            ClipRRect(
              borderRadius: BorderRadius.circular(radius),
              child: const ColoredBox(color: Colors.black),
            ),
            PlayerPicture(player: player, radius: radius, hero: false),
          ],
        );
      },
    );
  }
  return AnimatedBuilder(
    animation: animation,
    // Black under the flying picture, though the full player leaves its bars
    // clear for the backdrop: software-rendered frames carry no real alpha, so
    // the picture is only solid over something opaque.
    builder: (context, child) => ClipRRect(
      borderRadius: BorderRadius.circular(
        lerpDouble(start, end, animation.value)!,
      ),
      child: ColoredBox(color: Colors.black, child: child),
    ),
    child: (to.widget as Hero).child,
  );
}

/// The mini player, floating over the content the shell gives it.
class MiniPlayer extends SignalWidget {
  const MiniPlayer({super.key});

  @override
  Widget build(BuildContext context) {
    final service = getIt<PlaybackService>();
    final player = service.player.value;
    if (player == null || !service.minimized.value) {
      return const SizedBox.shrink();
    }
    return _FloatingCard(player: player);
  }
}

/// Android's picture-in-picture shows the whole window, so while the mini
/// player is up the picture has to fill it. The full player hides its own
/// chrome instead.
class PipPicture extends SignalWidget {
  const PipPicture({super.key});

  @override
  Widget build(BuildContext context) {
    final service = getIt<PlaybackService>();
    final player = service.player.value;
    if (!getIt<PipService>().showsIn(MediaQuery.sizeOf(context)) ||
        player == null ||
        !service.minimized.value) {
      return const SizedBox.shrink();
    }
    return Positioned.fill(
      child: ColoredBox(
        color: Colors.black,
        child: PlayerPicture(player: player, hero: false),
      ),
    );
  }
}

class _FloatingCard extends StatefulWidget {
  const _FloatingCard({required this.player});

  final PlayerController player;

  @override
  State<_FloatingCard> createState() => _FloatingCardState();
}

class _FloatingCardState extends State<_FloatingCard> {
  /// Where the card's centre is while it's held, before it's let go.
  final _held = signal<Offset?>(null);

  /// Its width while it's being resized, by the handle or a pinch.
  final _resized = signal<double?>(null);

  /// Where it's sliding off to, once thrown away.
  final _away = signal<Offset?>(null);
  final _hover = signal(false);
  final _focused = signal(false);

  /// Touch has no hover, so a first tap shows the controls for a while.
  final _revealed = signal(false);
  Timer? _conceal;
  ScrollNotificationObserverState? _scrollObserver;

  /// The width a pinch started from.
  double _pinchFrom = 0;

  /// Fingers on the card.
  int _fingers = 0;

  PlaybackService get _service => getIt<PlaybackService>();

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    final observer = ScrollNotificationObserver.maybeOf(context);
    if (observer == _scrollObserver) return;
    _scrollObserver?.removeListener(_onScroll);
    _scrollObserver = observer;
    observer?.addListener(_onScroll);
  }

  @override
  void dispose() {
    _scrollObserver?.removeListener(_onScroll);
    _conceal?.cancel();
    super.dispose();
  }

  void _onScroll(ScrollNotification notification) {
    // The observer also sends updates without a delta when dimensions change.
    if (notification is OverscrollNotification ||
        (notification is ScrollUpdateNotification &&
            (notification.scrollDelta ?? 0) != 0)) {
      _dismissControls();
    }
  }

  void _dismissControls() {
    _conceal?.cancel();
    _conceal = null;
    batch(() {
      _revealed.value = false;
      _hover.value = false;
    });
  }

  void _reveal() {
    _revealed.value = true;
    _conceal?.cancel();
    _conceal = Timer(_revealFor, () => _revealed.value = false);
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final padding = MediaQuery.paddingOf(context);
      final screen = MediaQuery.sizeOf(context);
      final compact = WindowClass.ofWidth(screen.width).isCompact;
      final still = MediaQuery.disableAnimationsOf(context);
      // The keyboard rises over whatever is below this layer (a phone's
      // navigation) before it reaches the card.
      final keyboard = math.max(
        0.0,
        MediaQuery.viewInsetsOf(context).bottom -
            (screen.height - constraints.maxHeight),
      );
      final area = Rect.fromLTRB(
        padding.left + _margin,
        padding.top + _margin,
        constraints.maxWidth - padding.right - _margin,
        constraints.maxHeight - math.max(padding.bottom, keyboard) - _margin,
      );
      double fit(double width) => clampMiniWidth(
        width,
        window: screen.width,
        room: area.size,
        compact: compact,
      );
      return SignalBuilder(
        builder: (context) {
          final place = _service.miniPlace.value;
          final stored = compact
              ? _service.miniCompactWidth.value ??
                    miniStartWidth(window: screen.width, compact: true)
              : _service.miniWidth.value;
          final width = fit(_resized.value ?? stored);
          final card = Size(width, width / miniAspect);
          final held = _held.value;
          final away = _away.value;
          final origin =
              away ??
              (held != null
                  ? held - card.center(Offset.zero)
                  : miniOrigin(place, card, area));
          final moving = held != null || _resized.value != null;
          final controls =
              (_hover.value || _revealed.value || _focused.value) &&
              held == null &&
              away == null;
          return Stack(
            children: [
              AnimatedPositioned(
                left: origin.dx - _grip,
                top: origin.dy - _grip,
                width: card.width + _grip * 2,
                height: card.height + _grip * 2,
                duration: moving || still
                    ? Duration.zero
                    : away != null
                    ? NfMotion.base
                    : NfMotion.slow,
                curve: away != null ? NfMotion.easeOut : NfMotion.spring,
                onEnd: away != null
                    ? () => unawaited(widget.player.close())
                    : null,
                child: AnimatedOpacity(
                  opacity: away != null ? 0 : 1,
                  duration: still ? Duration.zero : NfMotion.base,
                  child: MouseRegion(
                    hitTestBehavior: HitTestBehavior.deferToChild,
                    onEnter: (_) => _hover.value = true,
                    onHover: (_) => _hover.value = true,
                    onExit: (_) => _hover.value = false,
                    child: TapRegion(
                      onTapOutside: (_) => _dismissControls(),
                      child: Stack(
                        children: [
                          Positioned.fill(
                            left: _grip,
                            top: _grip,
                            right: _grip,
                            bottom: _grip,
                            child: _card(
                              start: miniStartWidth(
                                window: screen.width,
                                compact: compact,
                              ),
                              card: card,
                              origin: origin,
                              area: area,
                              bounds: constraints.biggest,
                              fit: fit,
                              compact: compact,
                              controls: controls,
                            ),
                          ),
                          // A mouse has no pinch. Touch resizes the way the
                          // system's own picture-in-picture does.
                          _handle(
                            place.corner,
                            card,
                            fit: fit,
                            compact: compact,
                            visible:
                                _hover.value && held == null && away == null,
                          ),
                        ],
                      ),
                    ),
                  ),
                ),
              ),
            ],
          );
        },
      );
    },
  );

  Widget _card({
    required double start,
    required Size card,
    required Offset origin,
    required Rect area,
    required Size bounds,
    required double Function(double) fit,
    required bool compact,
    required bool controls,
  }) {
    final radius = BorderRadius.circular(NfRadii.m);

    void settle(Offset velocity) {
      final center = _held.value;
      final width = _resized.value;
      if (center == null) return;
      // A flick carries on a little, so it lands where it was thrown.
      final landing = center + velocity * 0.12;
      batch(() {
        _held.value = null;
        _resized.value = null;
        if (width != null) {
          unawaited(_service.rememberMiniPlace(width: width, compact: compact));
        }
        if (flungAway(landing, area)) {
          // Off the way it was going, from where it was let go.
          final at = center - card.center(Offset.zero);
          _away.value = landing.dx < area.left
              ? Offset(-card.width - _grip * 2, at.dy)
              : landing.dx > area.right
              ? Offset(bounds.width + _grip * 2, at.dy)
              : Offset(at.dx, bounds.height + _grip * 2);
        } else {
          unawaited(
            _service.rememberMiniPlace(place: placeMini(landing, card, area)),
          );
        }
      });
    }

    // A platform view (iOS) stays out of Flutter's clip, which it's clipped
    // and hit-tested badly under, and rounds its own corners.
    final native = widget.player.video == null;
    final clipped = ClipRRect(
      borderRadius: radius,
      child: MouseRegion(
        cursor: SystemMouseCursors.click,
        // The scale gesture doesn't say when the last finger of a pinch
        // lifts without moving after the first, so it's counted here. After
        // the gesture's own end, which knows how fast it was thrown.
        child: Listener(
          onPointerDown: (_) => _fingers++,
          onPointerUp: (_) => _lifted(settle),
          onPointerCancel: (_) => _lifted(settle),
          child: Focus(
            canRequestFocus: false,
            onFocusChange: (focused) => _focused.value = focused,
            child: GestureDetector(
              behavior: HitTestBehavior.opaque,
              excludeFromSemantics: true,
              onTapUp: (details) {
                if (details.kind == PointerDeviceKind.touch &&
                    !_revealed.value) {
                  _reveal();
                } else {
                  _service.expand();
                }
              },
              // One finger (or the mouse) moves it; two pinch it bigger or
              // smaller about where they are.
              onScaleStart: (_) {
                _pinchFrom = card.width;
                _held.value ??= origin + card.center(Offset.zero);
              },
              onScaleUpdate: (details) => batch(() {
                final center = _held.value;
                if (center == null) return;
                _held.value = center + details.focalPointDelta;
                if (details.pointerCount > 1) {
                  _resized.value = fit(_pinchFrom * details.scale);
                }
              }),
              // One finger of a pinch lifting starts the gesture over with the
              // other, so it's still held.
              onScaleEnd: (details) {
                if (details.pointerCount == 0) {
                  settle(details.velocity.pixelsPerSecond);
                }
              },
              // When the picture is bare, double-tap resizes it like Android's
              // window. With controls up, a button tap should resolve at once.
              onDoubleTap: controls
                  ? null
                  : () {
                      final largest = fit(double.infinity);
                      final width = card.width < (start + largest) / 2
                          ? largest
                          : fit(start);
                      unawaited(
                        _service.rememberMiniPlace(
                          width: width,
                          compact: compact,
                        ),
                      );
                    },
              child: Stack(
                fit: StackFit.expand,
                children: [
                  if (!native)
                    PlayerPicture(player: widget.player, radius: NfRadii.m),
                  // Beside the centred Expand button, not under it.
                  Transform.translate(
                    offset: controls ? const Offset(-42, 0) : Offset.zero,
                    child: _MiniStatus(player: widget.player),
                  ),
                  _CardControls(
                    player: widget.player,
                    visible: controls,
                    expand: _service.expand,
                  ),
                  Align(
                    alignment: Alignment.bottomCenter,
                    child: _Progress(player: widget.player, thickness: 3),
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    return Container(
      decoration: BoxDecoration(
        color: Colors.black,
        borderRadius: radius,
        boxShadow: const [
          BoxShadow(
            color: Color(0xA6000000),
            blurRadius: 32,
            offset: Offset(0, 14),
          ),
        ],
      ),
      foregroundDecoration: BoxDecoration(
        borderRadius: radius,
        border: Border.all(color: NfColors.lineStrong),
      ),
      child: native
          ? Stack(
              fit: StackFit.expand,
              children: [
                PlayerPicture(player: widget.player, radius: NfRadii.m),
                clipped,
              ],
            )
          : clipped,
    );
  }

  void _lifted(void Function(Offset velocity) settle) {
    _fingers = math.max(0, _fingers - 1);
    if (_fingers > 0) return;
    scheduleMicrotask(() => settle(Offset.zero));
  }

  /// On the corner facing the middle of the window, so it pulls the card out
  /// into the room it has.
  Widget _handle(
    MiniCorner corner,
    Size card, {
    required double Function(double) fit,
    required bool compact,
    required bool visible,
  }) {
    final left = !corner.left;
    final top = !corner.top;
    return Positioned(
      left: left ? 0 : null,
      right: left ? null : 0,
      top: top ? 0 : null,
      bottom: top ? null : 0,
      width: _grip * 2,
      height: _grip * 2,
      child: MouseRegion(
        cursor: left == top
            ? SystemMouseCursors.resizeUpLeftDownRight
            : SystemMouseCursors.resizeUpRightDownLeft,
        child: GestureDetector(
          behavior: HitTestBehavior.opaque,
          onPanStart: (_) => _resized.value = card.width,
          onPanUpdate: (details) {
            final across = (left ? -1 : 1) * details.delta.dx;
            final down = (top ? -1 : 1) * details.delta.dy * miniAspect;
            final growth = across.abs() > down.abs() ? across : down;
            _resized.value = fit((_resized.value ?? card.width) + growth);
          },
          onPanEnd: (_) {
            final width = _resized.value;
            batch(() {
              _resized.value = null;
              if (width != null) {
                unawaited(
                  _service.rememberMiniPlace(width: width, compact: compact),
                );
              }
            });
          },
          onPanCancel: () => _resized.value = null,
          child: IgnorePointer(
            child: AnimatedOpacity(
              opacity: visible || _resized.value != null ? 1 : 0,
              duration: NfMotion.fast,
              child: CustomPaint(
                painter: _GripPainter(left: left, top: top),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// An arc just outside the card's rounded corner.
class _GripPainter extends CustomPainter {
  const _GripPainter({required this.left, required this.top});

  final bool left;
  final bool top;

  @override
  void paint(Canvas canvas, Size size) {
    canvas
      ..translate(size.width / 2, size.height / 2)
      ..scale(left ? 1 : -1, top ? 1 : -1);
    const inset = Offset(NfRadii.m, NfRadii.m);
    canvas.drawArc(
      Rect.fromCircle(center: inset, radius: NfRadii.m + 4),
      math.pi,
      math.pi / 2,
      false,
      Paint()
        ..color = NfColors.text
        ..style = PaintingStyle.stroke
        ..strokeWidth = 3
        ..strokeCap = StrokeCap.round,
    );
  }

  @override
  bool shouldRepaint(_GripPainter old) => old.left != left || old.top != top;
}

class _CardControls extends SignalWidget {
  const _CardControls({
    required this.player,
    required this.visible,
    required this.expand,
  });

  final PlayerController player;
  final bool visible;
  final VoidCallback expand;

  @override
  Widget build(BuildContext context) {
    final failed = player.error.value.isNotEmpty;
    final controls = AnimatedOpacity(
      opacity: visible ? 1 : 0,
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : controlsFade,
      curve: NfMotion.easeOut,
      // Keep Expand available to assistive technology before a touch or hover.
      alwaysIncludeSemantics: true,
      child: Stack(
        children: [
          const Positioned.fill(
            child: IgnorePointer(child: ColoredBox(color: Color(0x73000000))),
          ),
          Center(
            child: Semantics(
              onTap: expand,
              child: IgnorePointer(
                ignoring: !visible,
                child: NfIconButton(
                  icon: PhosphorIconsRegular.cornersOut,
                  label: 'Expand player',
                  iconSize: 22,
                  onPressed: expand,
                ),
              ),
            ),
          ),
          Positioned.fill(
            child: IgnorePointer(
              ignoring: !visible,
              child: ExcludeSemantics(
                excluding: !visible,
                child: Stack(
                  children: [
                    // Guests follow the host.
                    if (!failed && !player.isGuest.value)
                      Positioned(
                        left: 8,
                        top: 8,
                        child: NfIconButton(
                          icon: player.playing.value
                              ? PhosphorIconsFill.pause
                              : PhosphorIconsFill.play,
                          label: player.playing.value ? 'Pause' : 'Play',
                          size: 34,
                          iconSize: 18,
                          onPressed: player.toggle,
                        ),
                      ),
                    Positioned(
                      right: 8,
                      top: 8,
                      child: NfIconButton(
                        icon: PhosphorIconsRegular.x,
                        label: 'Close player',
                        size: 34,
                        iconSize: 18,
                        onPressed: () => unawaited(player.close()),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    );
    return Theme(
      data: Theme.of(context).copyWith(hoverColor: Colors.transparent),
      child: controls,
    );
  }
}

/// Buffering, or a stream that failed: expanding has the way out of that.
class _MiniStatus extends SignalWidget {
  const _MiniStatus({required this.player});

  final PlayerController player;

  @override
  Widget build(BuildContext context) {
    if (player.error.value.isNotEmpty) {
      return const IgnorePointer(
        child: Center(
          child: Icon(
            PhosphorIconsRegular.warningCircle,
            size: 26,
            color: NfColors.danger,
          ),
        ),
      );
    }
    if (!player.waiting.value) return const SizedBox.shrink();
    return const IgnorePointer(
      child: Center(
        child: SizedBox.square(
          dimension: 22,
          child: CircularProgressIndicator(
            strokeWidth: 2,
            color: NfColors.text,
          ),
        ),
      ),
    );
  }
}

/// How far through the title, along an edge. A live channel has no end to be
/// through.
class _Progress extends SignalWidget {
  const _Progress({required this.player, required this.thickness});

  final PlayerController player;
  final double thickness;

  @override
  Widget build(BuildContext context) {
    final current = getIt<PlaybackService>().current.value;
    if (current == null || current.live) return const SizedBox.shrink();
    final length = player.duration.value;
    final fraction = length > 0
        ? (player.position.value / length).clamp(0.0, 1.0)
        : 0.0;
    return IgnorePointer(
      child: ColoredBox(
        color: const Color(0x38FFFFFF),
        child: SizedBox(
          height: thickness,
          width: double.infinity,
          child: FractionallySizedBox(
            alignment: Alignment.centerLeft,
            widthFactor: fraction,
            child: const ColoredBox(color: NfColors.accent),
          ),
        ),
      ),
    );
  }
}
