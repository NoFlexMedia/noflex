// SPDX-License-Identifier: AGPL-3.0-only
//
// What's playing, kept small while the viewer browses: a card floating over the
// content on wider windows, a bar docked above a phone's bottom navigation. Both
// draw the full player's own controller, so minimizing and expanding leave the
// stream alone, and the picture flies between them.

import 'dart:async';
import 'dart:math' as math;
import 'dart:ui' show lerpDouble;

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:media_kit_video/media_kit_video.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/pip_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import 'mini_geometry.dart';
import 'playback_service.dart';
import 'player_controller.dart';

const _pictureTag = 'noflex.player.picture';

/// Room around the floating card for its resize handle, which straddles the
/// corner.
const _grip = 12.0;
const _margin = 16.0;
const _barHeight = 64.0;
const _revealFor = Duration(milliseconds: 2600);

/// The picture, the same texture wherever it's drawn. [radius] is the corners
/// it's drawn with, for the flight between the full player and the mini one.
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
    final video = Video(
      controller: player.video,
      controls: NoVideoControls,
      fill: fill,
      // libmpv draws subtitles into the picture through libass.
      subtitleViewConfiguration: const SubtitleViewConfiguration(
        visible: false,
      ),
    );
    if (!hero) return video;
    return Hero(tag: _pictureTag, flightShuttleBuilder: _shuttle, child: video);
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

/// The mini player, where the shell puts it: [docked] above a phone's bottom
/// navigation, or floating over the content.
class MiniPlayer extends SignalWidget {
  const MiniPlayer({super.key, required this.docked});

  final bool docked;

  @override
  Widget build(BuildContext context) {
    final service = getIt<PlaybackService>();
    final player = service.player.value;
    if (player == null || !service.minimized.value) {
      return const SizedBox.shrink();
    }
    return docked ? _DockedBar(player: player) : _FloatingCard(player: player);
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
    if (!getIt<PipService>().active.value ||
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
  /// Where the card is while it's being dragged, before it snaps to a corner.
  final _dragged = signal<Offset?>(null);

  /// Its width while the handle is being dragged.
  final _resized = signal<double?>(null);
  final _hover = signal(false);

  /// Touch has no hover, so a first tap shows the controls for a while.
  final _revealed = signal(false);
  Timer? _conceal;

  PlaybackService get _service => getIt<PlaybackService>();

  @override
  void dispose() {
    _conceal?.cancel();
    super.dispose();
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
      final window = MediaQuery.sizeOf(context).width;
      final still = MediaQuery.disableAnimationsOf(context);
      final area = Rect.fromLTRB(
        _margin,
        padding.top + _margin,
        constraints.maxWidth - padding.right - _margin,
        constraints.maxHeight - padding.bottom - _margin,
      );
      return SignalBuilder(
        builder: (context) {
          final corner = _service.miniCorner.value;
          final width = clampMiniWidth(
            _resized.value ?? _service.miniWidth.value,
            window: window,
            room: area.size,
          );
          final card = Size(width, width / miniAspect);
          final dragged = _dragged.value;
          final origin = dragged ?? miniOrigin(corner, card, area);
          final moving = dragged != null || _resized.value != null;
          final controls = (_hover.value || _revealed.value) && dragged == null;
          return Stack(
            children: [
              AnimatedPositioned(
                left: origin.dx - _grip,
                top: origin.dy - _grip,
                width: card.width + _grip * 2,
                height: card.height + _grip * 2,
                duration: moving || still ? Duration.zero : NfMotion.slow,
                curve: NfMotion.spring,
                child: MouseRegion(
                  hitTestBehavior: HitTestBehavior.deferToChild,
                  onEnter: (_) => _hover.value = true,
                  onExit: (_) => _hover.value = false,
                  child: Stack(
                    children: [
                      Positioned.fill(
                        left: _grip,
                        top: _grip,
                        right: _grip,
                        bottom: _grip,
                        child: _card(card, area, origin, controls),
                      ),
                      _handle(corner, card, area, window, visible: controls),
                    ],
                  ),
                ),
              ),
            ],
          );
        },
      );
    },
  );

  Widget _card(Size card, Rect area, Offset origin, bool controls) {
    final radius = BorderRadius.circular(NfRadii.m);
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
      child: ClipRRect(
        borderRadius: radius,
        child: MouseRegion(
          cursor: SystemMouseCursors.click,
          child: GestureDetector(
            behavior: HitTestBehavior.opaque,
            onTapUp: (details) {
              if (details.kind == PointerDeviceKind.touch && !_revealed.value) {
                _reveal();
              } else {
                _service.expand();
              }
            },
            onPanStart: (_) => _dragged.value = origin,
            onPanUpdate: (details) =>
                _dragged.value = (_dragged.value ?? origin) + details.delta,
            onPanEnd: (details) {
              final at = _dragged.value;
              if (at == null) return;
              // A flick carries on a little, so it lands where it was thrown.
              final center =
                  at +
                  card.center(Offset.zero) +
                  details.velocity.pixelsPerSecond * 0.12;
              batch(() {
                _dragged.value = null;
                unawaited(
                  _service.rememberMiniPlace(
                    corner: nearestCorner(center, area),
                  ),
                );
              });
            },
            onPanCancel: () => _dragged.value = null,
            child: Stack(
              fit: StackFit.expand,
              children: [
                PlayerPicture(player: widget.player, radius: NfRadii.m),
                _MiniStatus(player: widget.player),
                _CardControls(player: widget.player, visible: controls),
                Align(
                  alignment: Alignment.bottomCenter,
                  child: _Progress(player: widget.player, thickness: 3),
                ),
              ],
            ),
          ),
        ),
      ),
    );
  }

  /// On the corner facing the middle of the window, so it pulls the card out
  /// into the room it has.
  Widget _handle(
    MiniCorner corner,
    Size card,
    Rect area,
    double window, {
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
            _resized.value = clampMiniWidth(
              (_resized.value ?? card.width) + growth,
              window: window,
              room: area.size,
            );
          },
          onPanEnd: (_) {
            final width = _resized.value;
            batch(() {
              _resized.value = null;
              if (width != null) {
                unawaited(_service.rememberMiniPlace(width: width));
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
  const _CardControls({required this.player, required this.visible});

  final PlayerController player;
  final bool visible;

  @override
  Widget build(BuildContext context) {
    final service = getIt<PlaybackService>();
    final failed = player.error.value.isNotEmpty;
    return IgnorePointer(
      ignoring: !visible,
      child: AnimatedOpacity(
        opacity: visible ? 1 : 0,
        duration: NfMotion.fast,
        child: ColoredBox(
          color: const Color(0x73000000),
          child: Stack(
            children: [
              Positioned(
                left: 8,
                top: 8,
                child: NfIconButton(
                  icon: PhosphorIconsRegular.arrowsOutSimple,
                  label: 'Expand player',
                  size: 34,
                  iconSize: 18,
                  onPressed: service.expand,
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
              // Guests follow the host.
              if (!failed && !player.isGuest.value)
                Center(
                  child: NfIconButton(
                    icon: player.playing.value
                        ? PhosphorIconsFill.pause
                        : PhosphorIconsFill.play,
                    label: player.playing.value ? 'Pause' : 'Play',
                    size: 48,
                    iconSize: 22,
                    background: const Color(0x33FFFFFF),
                    onPressed: player.toggle,
                  ),
                ),
            ],
          ),
        ),
      ),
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

class _DockedBar extends StatefulWidget {
  const _DockedBar({required this.player});

  final PlayerController player;

  @override
  State<_DockedBar> createState() => _DockedBarState();
}

class _DockedBarState extends State<_DockedBar> {
  /// How far it's been pulled down, toward dismissing it.
  final _pulled = signal(0.0);
  final _pulling = signal(false);

  void _release(DragEndDetails details) {
    final away =
        _pulled.value > _barHeight * 0.45 ||
        (details.primaryVelocity ?? 0) > 700;
    batch(() {
      _pulling.value = false;
      _pulled.value = away ? _barHeight : 0;
    });
    if (away) unawaited(widget.player.close());
  }

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    return SignalBuilder(
      builder: (context) {
        final service = getIt<PlaybackService>();
        final current = service.current.value;
        if (current == null) return const SizedBox.shrink();
        final player = widget.player;
        final pulled = _pulled.value / _barHeight;
        final duration = _pulling.value || still
            ? Duration.zero
            : NfMotion.base;
        final subtitle = current.room != null ? 'Watch room' : current.subtitle;
        return GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: service.expand,
          onVerticalDragStart: (_) => _pulling.value = true,
          onVerticalDragUpdate: (details) =>
              _pulled.value = math.max(0, _pulled.value + details.delta.dy),
          onVerticalDragEnd: _release,
          onVerticalDragCancel: () => batch(() {
            _pulling.value = false;
            _pulled.value = 0;
          }),
          child: AnimatedSlide(
            offset: Offset(0, pulled),
            duration: duration,
            curve: NfMotion.easeOut,
            child: AnimatedOpacity(
              opacity: 1 - pulled.clamp(0.0, 1.0) * 0.8,
              duration: duration,
              child: Container(
                height: _barHeight,
                decoration: const BoxDecoration(
                  color: Color(0xF0080A0C),
                  border: Border(top: BorderSide(color: NfColors.line)),
                ),
                child: Stack(
                  children: [
                    Row(
                      children: [
                        SizedBox(
                          width: _barHeight * miniAspect,
                          height: _barHeight,
                          child: ColoredBox(
                            color: Colors.black,
                            child: PlayerPicture(player: player),
                          ),
                        ),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            mainAxisAlignment: MainAxisAlignment.center,
                            crossAxisAlignment: CrossAxisAlignment.start,
                            children: [
                              Text(
                                current.title,
                                maxLines: 1,
                                overflow: TextOverflow.ellipsis,
                                style: nfText(14, weight: 600),
                              ),
                              if (subtitle.isNotEmpty)
                                Text(
                                  subtitle,
                                  maxLines: 1,
                                  overflow: TextOverflow.ellipsis,
                                  style: NfType.caption,
                                ),
                            ],
                          ),
                        ),
                        _MiniStatus(player: player),
                        if (!player.isGuest.value && player.error.value.isEmpty)
                          NfIconButton(
                            icon: player.playing.value
                                ? PhosphorIconsFill.pause
                                : PhosphorIconsFill.play,
                            label: player.playing.value ? 'Pause' : 'Play',
                            iconSize: 22,
                            onPressed: player.toggle,
                          ),
                        NfIconButton(
                          icon: PhosphorIconsRegular.x,
                          label: 'Close player',
                          onPressed: () => unawaited(player.close()),
                        ),
                        const SizedBox(width: 6),
                      ],
                    ),
                    Positioned(
                      left: 0,
                      right: 0,
                      top: 0,
                      child: _Progress(player: player, thickness: 2),
                    ),
                  ],
                ),
              ),
            ),
          ),
        );
      },
    );
  }
}
