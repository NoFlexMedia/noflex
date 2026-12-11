// SPDX-License-Identifier: AGPL-3.0-only
//
// The picture and its chrome. On a foldable bent into tabletop posture the
// picture takes the upper half and the controls the lower, so nothing sits on
// the crease and the viewer's hands stay away from the screen they're watching.

import 'dart:async';
import 'dart:io';
import 'dart:math';
import 'dart:ui' show lerpDouble;

import 'package:cached_network_image/cached_network_image.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/rendering.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:url_launcher/url_launcher.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/pip_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../utils/images.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/pull_away.dart';
import '../../widgets/skip_glyph.dart';
import '../account/account_widgets.dart';
import 'decoder_probe.dart';
import 'decoders.dart';
import 'dialogue_boost.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/work_detail.data.gql.dart';
import '../../models/work.dart';
import '../../services/watch_state.dart';
import '../../widgets/artwork.dart';
import '../../widgets/ends_at.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/person_photo.dart';
import '../../widgets/rail.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import '../detail/work_menu.dart';
import '../reports/reports.dart';
import 'now_playing.dart';
import 'mini_player.dart';
import 'playback_service.dart';
import 'player_controller.dart';
import 'quality.dart';
import 'seek_run.dart';
import 'segments.dart';
import 'stops.dart';
import 'subtitle_timing.dart';

bool get _isDesktop =>
    Platform.isLinux || Platform.isMacOS || Platform.isWindows;

/// A screen that's only comfortable sideways for a picture, whichever way the
/// app is laid out now.
bool _isPhone(BuildContext context) =>
    !_isDesktop && MediaQuery.sizeOf(context).shortestSide < 600;

/// The full player, a route above everything. The controller isn't its own:
/// it's [PlaybackService.player], which outlives this route while the mini
/// player shows the picture instead.
class PlayerScreen extends StatefulWidget {
  const PlayerScreen({super.key});

  @override
  State<PlayerScreen> createState() => _PlayerScreenState();
}

class _PlayerScreenState extends State<PlayerScreen> {
  final _focus = FocusNode();

  PlaybackService get _service => getIt<PlaybackService>();

  /// The player turns with the device, unless the viewer held it one way.
  @override
  void initState() {
    super.initState();
    unawaited(_service.player.peek()?.applyOrientation());
  }

  bool? _immersive;

  /// The system's bars go for a picture filling the screen, and stay over a
  /// page held upright.
  void _syncImmersive(PlayerController player, bool immersive) {
    if (_immersive == immersive) return;
    _immersive = immersive;
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => unawaited(player.setImmersive(immersive)),
    );
  }

  @override
  void dispose() {
    _focus.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final fold = context.fold;
    final tabletop = fold != null && !fold.isVertical && fold.halfOpen;
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) unawaited(_service.leave());
      },
      // Clear, so the upright page pulled down shows the app under it; the
      // picture's own layouts are black.
      child: Scaffold(
        backgroundColor: Colors.transparent,
        body: SignalBuilder(
          builder: (context) {
            // Gone once this route has gone to black as playback ends.
            final player = _service.player.value;
            if (player == null) {
              return const SizedBox.expand(
                child: ColoredBox(color: Colors.black),
              );
            }
            final size = MediaQuery.sizeOf(context);
            final upright =
                !tabletop &&
                size.width < 600 &&
                size.height > size.width &&
                !getIt<PipService>().showsIn(size);
            _syncImmersive(player, !upright);
            return Focus(
              focusNode: _focus,
              autofocus: true,
              onKeyEvent: (_, event) => player.onKey(event),
              child: upright
                  ? _Upright(player: player)
                  : ColoredBox(
                      color: Colors.black,
                      child: tabletop
                          ? Column(
                              children: [
                                SizedBox(
                                  height: fold.bounds.top,
                                  child: _Picture(
                                    player: player,
                                    chrome: false,
                                  ),
                                ),
                                SizedBox(height: fold.bounds.height),
                                Expanded(
                                  child: ColoredBox(
                                    color: NfColors.bg,
                                    child: _Chrome(
                                      player: player,
                                      docked: true,
                                    ),
                                  ),
                                ),
                              ],
                            )
                          : _Picture(player: player, chrome: true),
                    ),
            );
          },
        ),
      ),
    );
  }
}

class _Picture extends StatelessWidget {
  const _Picture({required this.player, required this.chrome});

  final PlayerController player;
  final bool chrome;

  @override
  Widget build(BuildContext context) => MouseRegion(
    onHover: (_) => player.showChrome(),
    child: Stack(
      fit: StackFit.expand,
      children: [
        const _Backdrop(),
        PlayerPicture(player: player, fill: Colors.transparent),
        _Gestures(player: player),
        _Status(player: player),
        _Flash(player: player),
        if (chrome) _Chrome(player: player, docked: false),
        _InfoPanel(player: player),
        _Problem(player: player),
      ],
    ),
  );
}

/// The title's art in the bars the picture leaves, as on the web. A tiny
/// image stretched is the blur: a filter would run again every video frame.
class _Backdrop extends SignalWidget {
  const _Backdrop();

  @override
  Widget build(BuildContext context) {
    final playback = getIt<PlaybackService>();
    final work = playback.current.value?.work;
    final url = work == null ? null : pickImage(work.images, ArtKind.backdrop);
    if (!playback.backdrop.value || url == null) return const SizedBox.shrink();
    final sized = sizedImage(getIt<TokenStore>().absolute(url), 32, height: 18);
    return IgnorePointer(
      child: Image(
        image: CachedNetworkImageProvider(
          sized,
          cacheKey: imageCacheKey(sized),
          errorListener: forgetOnError(imageCacheKey(sized)),
        ),
        fit: BoxFit.cover,
        filterQuality: FilterQuality.medium,
        opacity: const AlwaysStoppedAnimation(0.25),
        gaplessPlayback: true,
        errorBuilder: (_, _, _) => const SizedBox.shrink(),
      ),
    );
  }
}

/// Tap for chrome; on touch, double-tap a side to skip. Desktop clicks toggle
/// playback the way every desktop player does. With [onPull], dragging the
/// picture down pulls the page with it.
class _Gestures extends StatelessWidget {
  const _Gestures({required this.player, this.onPull, this.onPullEnd});
  final PlayerController player;
  final void Function(double dy)? onPull;
  final void Function(double velocity)? onPullEnd;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) => GestureDetector(
      behavior: HitTestBehavior.opaque,
      onTap: _isDesktop ? player.toggle : player.toggleChrome,
      onDoubleTapDown: (details) {
        if (_isDesktop) {
          unawaited(player.toggleFullscreen());
          return;
        }
        final back = details.localPosition.dx < constraints.maxWidth / 2;
        player.skipByStep(forward: !back);
        player.pulse(
          back
              ? PhosphorIconsRegular.arrowCounterClockwise
              : PhosphorIconsRegular.arrowClockwise,
        );
      },
      onDoubleTap: () {},
      onVerticalDragUpdate: onPull == null
          ? null
          : (details) => onPull!(details.delta.dy),
      onVerticalDragEnd: onPullEnd == null
          ? null
          : (details) => onPullEnd!(details.velocity.pixelsPerSecond.dy),
      onVerticalDragCancel: onPullEnd == null ? null : () => onPullEnd!(0),
    ),
  );
}

class _Status extends SignalWidget {
  const _Status({required this.player});
  final PlayerController player;

  @override
  Widget build(BuildContext context) {
    if (player.error.value.isNotEmpty || !player.waiting.value) {
      return const SizedBox.shrink();
    }
    return const IgnorePointer(
      child: Center(child: CircularProgressIndicator(color: NfColors.text)),
    );
  }
}

/// Over everything, since a stream can fail with a frame still on screen and
/// the chrome up, and nothing else there does anything by then.
class _Problem extends SignalWidget {
  const _Problem({required this.player});
  final PlayerController player;

  @override
  Widget build(BuildContext context) {
    final problem = player.error.value;
    if (problem.isEmpty) return const SizedBox.shrink();
    return ColoredBox(
      color: NfColors.bgOverlay,
      child: Center(
        child: Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(
              PhosphorIconsRegular.warningCircle,
              size: 34,
              color: NfColors.danger,
            ),
            const SizedBox(height: 10),
            Text(problem, style: NfType.body),
            const SizedBox(height: 14),
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                NfButton(label: 'Close', onPressed: player.close),
                if (player.canRetry) ...[
                  const SizedBox(width: 10),
                  NfButton(
                    label: 'Try again',
                    style: NfButtonStyle.primary,
                    onPressed: player.retry,
                  ),
                ],
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _Flash extends SignalWidget {
  const _Flash({required this.player});
  final PlayerController player;

  @override
  Widget build(BuildContext context) {
    final icon = player.flash.value;
    final label = player.flashLabel.value;
    return IgnorePointer(
      child: Center(
        child: AnimatedOpacity(
          opacity: icon == null ? 0 : 1,
          duration: NfMotion.fast,
          child: label == null
              ? Container(
                  width: 72,
                  height: 72,
                  decoration: const BoxDecoration(
                    color: Color(0x8C000000),
                    shape: BoxShape.circle,
                  ),
                  child: icon == null
                      ? null
                      : Icon(icon, size: 30, color: NfColors.text),
                )
              : Container(
                  padding: const EdgeInsets.symmetric(
                    horizontal: 18,
                    vertical: 14,
                  ),
                  decoration: BoxDecoration(
                    color: const Color(0x8C000000),
                    borderRadius: BorderRadius.circular(NfRadii.m),
                  ),
                  child: Row(
                    mainAxisSize: MainAxisSize.min,
                    children: [
                      if (icon != null) ...[
                        Icon(icon, size: 22, color: NfColors.text),
                        const SizedBox(width: 10),
                      ],
                      Text(
                        label,
                        style: nfText(
                          16,
                          weight: 600,
                        ).copyWith(fontFeatures: NfType.tabular),
                      ),
                    ],
                  ),
                ),
        ),
      ),
    );
  }
}

class _Chrome extends SignalWidget {
  const _Chrome({required this.player, required this.docked});

  final PlayerController player;

  /// In tabletop posture the controls have their own half of the screen and
  /// stay visible.
  final bool docked;

  @override
  Widget build(BuildContext context) {
    if (getIt<PipService>().showsIn(MediaQuery.sizeOf(context))) {
      return const SizedBox.shrink();
    }
    final visible = docked || player.chromeVisible.value;
    final current = getIt<PlaybackService>().current.value;
    if (current == null) return const SizedBox.shrink();
    return IgnorePointer(
      ignoring: !visible,
      child: AnimatedOpacity(
        opacity: visible ? 1 : 0,
        duration: controlsFade,
        curve: NfMotion.easeOut,
        // The shade under the controls lets taps through to the picture's
        // gestures, so a tap anywhere but a control hides them again.
        child: Stack(
          fit: StackFit.expand,
          children: [
            IgnorePointer(
              child: DecoratedBox(
                decoration: BoxDecoration(
                  gradient: docked
                      ? null
                      : const LinearGradient(
                          begin: Alignment.topCenter,
                          end: Alignment.bottomCenter,
                          stops: [0, 0.22, 0.62, 1],
                          colors: [
                            Color(0xB3000000),
                            Colors.transparent,
                            Colors.transparent,
                            Color(0xD9000000),
                          ],
                        ),
                ),
              ),
            ),
            SafeArea(
              child: Padding(
                padding: const EdgeInsets.symmetric(
                  horizontal: 12,
                  vertical: 6,
                ),
                child: Column(
                  children: [
                    _TopBar(player: player, current: current),
                    Expanded(
                      child: Center(child: _Transport(player: player)),
                    ),
                    _SkipAndNext(player: player),
                    _Scrubber(player: player, current: current),
                    _BottomBar(player: player, current: current),
                  ],
                ),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _TopBar extends StatelessWidget {
  const _TopBar({required this.player, required this.current});

  final PlayerController player;
  final ActivePlayback current;

  @override
  Widget build(BuildContext context) => Row(
    children: [
      SignalBuilder(
        builder: (context) {
          final service = getIt<PlaybackService>();
          return NfIconButton(
            icon: PhosphorIconsRegular.arrowLeft,
            label: service.keepMini.value ? 'Minimize player' : 'Close player',
            onPressed: () => unawaited(service.leave()),
          );
        },
      ),
      const SizedBox(width: 4),
      Expanded(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Text(
              current.title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              style: nfText(16, weight: 650),
            ),
            if (current.subtitle.isNotEmpty || current.room != null)
              Text(
                current.room != null
                    ? 'Watch room · ${current.room!.isHost ? 'you’re hosting' : 'synced to host'}'
                    : current.subtitle,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                style: NfType.small,
              ),
          ],
        ),
      ),
      const SizedBox(width: 8),
      // How this is reaching the screen, and the way into the details.
      SignalBuilder(
        builder: (context) => Semantics(
          label: 'Playback info',
          child: NfChip(
            player.routeLabel.value,
            selected: player.infoOpen.value,
            onTap: player.toggleInfo,
            size: NfChipSize.regular,
          ),
        ),
      ),
    ],
  );
}

class _Transport extends SignalWidget {
  const _Transport({required this.player, this.compact = false});
  final PlayerController player;

  /// Inside the picture of a phone held upright.
  final bool compact;

  @override
  Widget build(BuildContext context) {
    // A pointer has the bottom bar's, as on the web.
    if (player.isGuest.value || (_isDesktop && !compact)) {
      return const SizedBox.shrink();
    }
    final step = getIt<PlaybackService>().skipStep.value;
    return Row(
      mainAxisAlignment: MainAxisAlignment.center,
      children: [
        NfIconButton(
          glyph: SkipGlyph(
            seconds: step,
            forward: false,
            size: compact ? 28 : 32,
          ),
          label: 'Back $step seconds',
          size: compact ? 48 : 56,
          onPressed: () => player.skipByStep(forward: false),
        ),
        SizedBox(width: compact ? 22 : 18),
        NfIconButton(
          icon: player.playing.value
              ? PhosphorIconsFill.pause
              : PhosphorIconsFill.play,
          label: player.playing.value ? 'Pause' : 'Play',
          size: compact ? 58 : 72,
          iconSize: compact ? 26 : 32,
          background: const Color(0x33FFFFFF),
          onPressed: player.toggle,
        ),
        SizedBox(width: compact ? 22 : 18),
        NfIconButton(
          glyph: SkipGlyph(
            seconds: step,
            forward: true,
            size: compact ? 28 : 32,
          ),
          label: 'Forward $step seconds',
          size: compact ? 48 : 56,
          onPressed: () => player.skipByStep(forward: true),
        ),
      ],
    );
  }
}

class _SkipAndNext extends SignalWidget {
  const _SkipAndNext({required this.player, this.size = NfButtonSize.medium});
  final PlayerController player;
  final NfButtonSize size;

  @override
  Widget build(BuildContext context) {
    final offer = player.offer.value;
    final skip =
        offer != null && !offer.next && player.skipNow.value == SkipAction.ask
        ? offer
        : null;
    final next = player.nextUp.value;
    final left = player.countdown.value;
    return Row(
      mainAxisAlignment: MainAxisAlignment.end,
      children: [
        if (skip != null)
          Padding(
            padding: const EdgeInsets.only(left: 8, bottom: 8),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.end,
              children: [
                if (player.markerProvider.value case final provider?)
                  _MarkerCredit(name: provider.name, url: provider.url),
                NfButton(
                  key: ValueKey(skip.span.startMs),
                  label: skip.label,
                  size: size,
                  style: NfButtonStyle.glass,
                  icon: const Icon(PhosphorIconsRegular.skipForward),
                  onPressed: player.skipSegment,
                ),
              ],
            ),
          ),
        if (left != null && next != null) ...[
          Padding(
            padding: const EdgeInsets.only(left: 8, bottom: 8),
            child: NfButton(
              label: 'Cancel',
              size: size,
              style: NfButtonStyle.ghost,
              onPressed: player.cancelCountdown,
            ),
          ),
          Padding(
            padding: const EdgeInsets.only(left: 8, bottom: 8),
            child: NfButton(
              label: 'Next in $left',
              size: size,
              style: NfButtonStyle.light,
              icon: const Icon(PhosphorIconsFill.skipForward),
              onPressed: player.playNext,
            ),
          ),
        ],
      ],
    );
  }
}

/// Whose skip markers these are, under their terms: quiet, over the picture.
class _MarkerCredit extends StatelessWidget {
  const _MarkerCredit({required this.name, this.url});

  /// The provider's name and homepage, as it gave them when it answered.
  final String name;
  final String? url;

  Future<void> _open(Uri link) async {
    var opened = false;
    try {
      opened = await launchUrl(link, mode: LaunchMode.externalApplication);
    } on Exception {
      // Reported below, as for a refusal.
    }
    if (!opened) getIt<ToastService>().show('Couldn’t open ${link.host}');
  }

  @override
  Widget build(BuildContext context) {
    final link = Uri.tryParse(url ?? '');
    final web =
        link != null && (link.isScheme('https') || link.isScheme('http'));
    final style = nfText(11.5, color: const Color(0x8CFFFFFF));
    final label = Text(
      name,
      style: style.copyWith(
        color: web ? const Color(0xC7FFFFFF) : null,
        decoration: web ? TextDecoration.underline : null,
        decorationColor: const Color(0x4DFFFFFF),
      ),
    );
    return Padding(
      padding: const EdgeInsets.only(bottom: 6, right: 4),
      child: Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          Text('Markers from ', style: style),
          if (web)
            Semantics(
              link: true,
              child: GestureDetector(
                onTap: () => unawaited(_open(link)),
                child: label,
              ),
            )
          else
            label,
        ],
      ),
    );
  }
}

class _Scrubber extends SignalWidget {
  const _Scrubber({required this.player, required this.current});

  final PlayerController player;
  final ActivePlayback current;

  @override
  Widget build(BuildContext context) {
    final length = player.duration.value;
    final position = player.position.value;
    double fraction(int ms) => length > 0 ? (ms / length).clamp(0.0, 1.0) : 0;
    return LayoutBuilder(
      builder: (context, constraints) {
        int at(double dx) =>
            ((dx / constraints.maxWidth).clamp(0.0, 1.0) * length).round();
        return Column(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (player.scrubbing.value)
              _ScrubPreview(
                player: player,
                current: current,
                ms: player.scrubTarget.value,
                maxWidth: constraints.maxWidth,
                fraction: fraction(player.scrubTarget.value),
              ),
            GestureDetector(
              behavior: HitTestBehavior.opaque,
              onHorizontalDragStart: (details) =>
                  player.startScrub(at(details.localPosition.dx)),
              onHorizontalDragUpdate: (details) =>
                  player.moveScrub(at(details.localPosition.dx)),
              onHorizontalDragEnd: (_) => player.endScrub(),
              onTapUp: (details) => player.seekTo(at(details.localPosition.dx)),
              child: SizedBox(
                height: 28,
                child: Center(
                  child: Stack(
                    clipBehavior: Clip.none,
                    alignment: Alignment.centerLeft,
                    children: [
                      Container(
                        height: 4,
                        decoration: BoxDecoration(
                          color: const Color(0x38FFFFFF),
                          borderRadius: BorderRadius.circular(2),
                        ),
                      ),
                      for (final span in player.segments.value)
                        Positioned(
                          left: fraction(span.startMs) * constraints.maxWidth,
                          width:
                              (fraction(span.endMs) - fraction(span.startMs)) *
                              constraints.maxWidth,
                          height: 4,
                          child: const ColoredBox(color: Color(0x2EFFFFFF)),
                        ),
                      FractionallySizedBox(
                        widthFactor: fraction(player.buffered.value),
                        child: Container(
                          height: 4,
                          decoration: BoxDecoration(
                            color: const Color(0x52FFFFFF),
                            borderRadius: BorderRadius.circular(2),
                          ),
                        ),
                      ),
                      FractionallySizedBox(
                        widthFactor: fraction(position),
                        child: Container(
                          height: 4,
                          decoration: BoxDecoration(
                            color: NfColors.accent,
                            borderRadius: BorderRadius.circular(2),
                          ),
                        ),
                      ),
                      _Playhead(
                        x: fraction(position) * constraints.maxWidth,
                        track: constraints.maxWidth,
                        label: switch (player.seekRun.value) {
                          final total? => seekRunLabel(total),
                          null => null,
                        },
                      ),
                    ],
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

const _dot = 14.0;
const _bubbleHeight = _dot * 2;
const _bubblePadding = 8.0;

/// The scrubber's dot, which grows into a bubble holding a run of skips'
/// total ([PlayerController.seekRun]) and shrinks back once the run ends. It's
/// the dot itself rather than a tooltip, so it rides the playhead.
class _Playhead extends StatefulWidget {
  const _Playhead({required this.x, required this.track, required this.label});

  /// The playhead's centre along the track.
  final double x;
  final double track;

  /// A run's total, or null for the dot.
  final String? label;

  @override
  State<_Playhead> createState() => _PlayheadState();
}

class _PlayheadState extends State<_Playhead>
    with SingleTickerProviderStateMixin {
  late final _grow = AnimationController(
    vsync: this,
    // The spring settles in its first 41%, so it gets the long duration.
    duration: NfMotion.slow,
    reverseDuration: NfMotion.base,
    value: widget.label == null ? 0 : 1,
  );

  // Shrinking, the label fades in the first 40% and the pill holds its size
  // for the first quarter, so the text is gone before the pill closes on it.
  late final _size = CurvedAnimation(
    parent: _grow,
    curve: NfMotion.spring,
    reverseCurve: Interval(0, 0.75, curve: NfMotion.easeOut.flipped),
  );
  late final _ink = CurvedAnimation(
    parent: _grow,
    curve: const Interval(0.1, 0.35),
    reverseCurve: const Interval(0.6, 1),
  );

  /// What the bubble says, kept while it shrinks after the run.
  late String _shown = widget.label ?? '';

  /// Counts runs, so a new one's width starts at its own label rather than
  /// springing from the last run's.
  var _runs = 0;

  @override
  void didUpdateWidget(_Playhead old) {
    super.didUpdateWidget(old);
    final label = widget.label;
    if (label != null) _shown = label;
    if ((label == null) == (old.label == null)) return;
    if (label != null && _grow.isDismissed) _runs++;
    if (MediaQuery.disableAnimationsOf(context)) {
      _grow.value = label == null ? 0 : 1;
    } else if (label == null) {
      _grow.reverse();
    } else {
      _grow.forward();
    }
  }

  @override
  void dispose() {
    _size.dispose();
    _ink.dispose();
    _grow.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    final style = nfText(
      12,
      weight: 600,
      color: NfColors.bg,
      height: 1,
      features: NfType.tabular,
    );
    final text = TextPainter(
      text: TextSpan(text: _shown, style: style),
      textDirection: TextDirection.ltr,
      textScaler: MediaQuery.textScalerOf(context),
      maxLines: 1,
    )..layout();
    final pill = max(_bubbleHeight, text.width + _bubblePadding * 2);
    text.dispose();
    // The pill's width springs to a new label's rather than jumping.
    return TweenAnimationBuilder<double>(
      key: ValueKey(_runs),
      tween: Tween(end: pill),
      duration: still ? Duration.zero : NfMotion.slow,
      curve: NfMotion.spring,
      builder: (context, pill, _) => AnimatedBuilder(
        animation: _grow,
        builder: (context, _) {
          final t = _size.value;
          final settled = t.clamp(0.0, 1.0);
          final width = lerpDouble(_dot, pill, t)!;
          final height = lerpDouble(_dot, _bubbleHeight, t)!;
          // The dot hangs past the ends of the track; the bubble stays on it.
          final free = widget.x - width / 2;
          final inside = free.clamp(0.0, max(0.0, widget.track - width));
          return Positioned(
            left: lerpDouble(free, inside, settled),
            child: Container(
              width: width,
              height: height,
              clipBehavior: Clip.antiAlias,
              decoration: BoxDecoration(
                // The dot is the accent; the bubble is white, as on the web.
                color: Color.lerp(NfColors.accent, NfColors.text, settled),
                borderRadius: BorderRadius.circular(NfRadii.pill),
              ),
              alignment: Alignment.center,
              child: OverflowBox(
                maxWidth: double.infinity,
                child: Opacity(
                  opacity: _ink.value.clamp(0.0, 1.0),
                  child: Text(_shown, style: style, softWrap: false),
                ),
              ),
            ),
          );
        },
      ),
    );
  }
}

/// The frame under a scrub, cut from the server's trickplay sheets.
class _ScrubPreview extends StatelessWidget {
  const _ScrubPreview({
    required this.player,
    required this.current,
    required this.ms,
    required this.maxWidth,
    required this.fraction,
  });

  final PlayerController player;
  final ActivePlayback current;
  final int ms;
  final double maxWidth;
  final double fraction;

  @override
  Widget build(BuildContext context) {
    final tile = tileAt(current.edition?.trickplay, ms);
    final frame = tile == null
        ? null
        : SpriteThumb.tile(
            tile,
            server: current.server?.origin,
            displayWidth: 176,
          );
    const previewWidth = 176.0;
    final left = (fraction * maxWidth - previewWidth / 2).clamp(
      0.0,
      maxWidth - previewWidth,
    );
    return Padding(
      padding: EdgeInsets.only(left: left, bottom: 6),
      child: Align(
        alignment: Alignment.centerLeft,
        child: SizedBox(
          width: previewWidth,
          child: Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              ?frame,
              const SizedBox(height: 4),
              Text(
                timecode(ms),
                style: nfText(13, weight: 650, features: NfType.tabular),
              ),
            ],
          ),
        ),
      ),
    );
  }
}

class SpriteThumb extends StatelessWidget {
  const SpriteThumb({
    super.key,
    required this.url,
    required this.x,
    required this.y,
    required this.width,
    required this.height,
    required this.displayWidth,
    this.sheetWidth,
    this.sheetHeight,
    this.server,
  });

  SpriteThumb.tile(
    TrickTile tile, {
    Key? key,
    required double displayWidth,
    String? server,
  }) : this(
         key: key,
         url: tile.url,
         x: tile.x,
         y: tile.y,
         width: tile.width,
         height: tile.height,
         sheetWidth: tile.sheetWidth,
         sheetHeight: tile.sheetHeight,
         displayWidth: displayWidth,
         server: server,
       );

  final String url;
  final String? server;
  final int x;
  final int y;
  final int width;
  final int height;
  final int? sheetWidth;
  final int? sheetHeight;
  final double displayWidth;

  @override
  Widget build(BuildContext context) {
    final absolute = url.startsWith('/')
        ? (server != null ? '$server$url' : getIt<TokenStore>().absolute(url))
        : url;
    final scale = displayWidth / width;
    return ClipRRect(
      borderRadius: BorderRadius.circular(NfRadii.s),
      child: SizedBox(
        width: displayWidth,
        height: height * scale,
        child: Stack(
          clipBehavior: Clip.hardEdge,
          children: [
            Positioned(
              left: -x * scale,
              top: -y * scale,
              width: sheetWidth == null ? null : sheetWidth! * scale,
              height: sheetHeight == null ? null : sheetHeight! * scale,
              child: CachedNetworkImage(
                imageUrl: absolute,
                cacheKey: imageCacheKey(absolute),
                errorListener: forgetOnError(imageCacheKey(absolute)),
                fit: BoxFit.fill,
                placeholder: (_, _) =>
                    const ColoredBox(color: NfColors.surface2),
                errorWidget: (_, _, _) =>
                    const ColoredBox(color: NfColors.surface2),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// Where playback is, and when what's left of it ends: "1:02:03 / 2:00:00
/// Ends at 9:33 PM". The estimate gives way first when the row is short.
class _TimeReadout extends StatelessWidget {
  const _TimeReadout({
    required this.position,
    required this.length,
    required this.size,
  });

  final int position;
  final int length;
  final double size;

  @override
  Widget build(BuildContext context) => Row(
    children: [
      Text(
        '${timecode(position)} / ${timecode(length)}',
        style: nfText(
          size,
          weight: 550,
          color: NfColors.text2,
          features: NfType.tabular,
        ),
      ),
      if (length > 0) ...[
        const SizedBox(width: 12),
        Flexible(
          child: EndsAtText(
            remainingMs: length - position,
            style: nfText(
              size,
              weight: 550,
              color: NfColors.text3,
              features: NfType.tabular,
            ),
          ),
        ),
      ],
    ],
  );
}

class _BottomBar extends SignalWidget {
  const _BottomBar({required this.player, required this.current});

  final PlayerController player;
  final ActivePlayback current;

  @override
  Widget build(BuildContext context) {
    final length = player.duration.value;
    final position = player.position.value;
    final audio = current.version?.probe.audio ?? const [];
    // Its menu also holds dialogue boost, which needs only sound.
    final hasAudio = audio.isNotEmpty || player.audioTracks.value.isNotEmpty;
    final hasSubtitles =
        current.subtitleTracks.isNotEmpty ||
        player.embeddedSubtitles.value.isNotEmpty;
    final playback = getIt<PlaybackService>();
    final step = playback.skipStep.value;
    final guest = player.isGuest.value;
    // Transport sits on the left, where people look for it: play and the
    // skips for a pointer (touch has them in the middle), then the next episode.
    return Row(
      children: [
        if (_isDesktop && !guest) ...[
          NfIconButton(
            icon: player.playing.value
                ? PhosphorIconsFill.pause
                : PhosphorIconsFill.play,
            label: player.playing.value ? 'Pause' : 'Play',
            size: 48,
            iconSize: 24,
            onPressed: player.toggle,
          ),
          NfIconButton(
            glyph: SkipGlyph(seconds: step, forward: false),
            label: 'Back $step seconds',
            onPressed: () => player.skipByStep(forward: false),
          ),
          NfIconButton(
            glyph: SkipGlyph(seconds: step, forward: true),
            label: 'Forward $step seconds',
            onPressed: () => player.skipByStep(forward: true),
          ),
        ],
        if (player.nextUp.value != null && player.countdown.value == null)
          NfIconButton(
            icon: PhosphorIconsFill.skipForward,
            label: 'Next episode',
            onPressed: player.playNext,
          ),
        const SizedBox(width: 6),
        Expanded(
          child: _TimeReadout(position: position, length: length, size: 13),
        ),
        if (hasAudio)
          NfIconButton(
            icon: PhosphorIconsRegular.translate,
            label: 'Audio',
            onPressed: () => _chooseAudio(player, audio),
          ),
        NfIconButton(
          icon: PhosphorIconsRegular.gear,
          label: 'Settings',
          onPressed: () => _openSettings(player),
        ),
        if (hasSubtitles)
          NfIconButton(
            icon: player.subtitleIndex.value != null
                ? PhosphorIconsFill.subtitles
                : PhosphorIconsRegular.subtitles,
            label: 'Subtitles',
            onPressed: () => _chooseSubtitles(player, current),
          ),
        if (_isDesktop)
          NfIconButton(
            icon: player.muted.value
                ? PhosphorIconsRegular.speakerSlash
                : PhosphorIconsRegular.speakerHigh,
            label: player.muted.value ? 'Unmute' : 'Mute',
            onPressed: player.toggleMute,
          ),
        if (getIt<PipService>().supported)
          NfIconButton(
            icon: PhosphorIconsRegular.pictureInpicture,
            label: 'Picture in picture',
            onPressed: getIt<PipService>().enter,
          ),
        if (!_isDesktop) _RotationLock(player: player),
        // A phone's full screen is sideways; leaving it is turning upright.
        if (_isPhone(context))
          NfIconButton(
            icon: PhosphorIconsRegular.cornersIn,
            label: 'Exit fullscreen',
            onPressed: () => unawaited(player.turn(Orientation.portrait)),
          )
        else
          NfIconButton(
            icon: player.fullscreen.value
                ? PhosphorIconsRegular.cornersIn
                : PhosphorIconsRegular.cornersOut,
            label: player.fullscreen.value ? 'Exit fullscreen' : 'Fullscreen',
            onPressed: player.toggleFullscreen,
          ),
      ],
    );
  }
}

/// The file's audio tracks, when it has a choice of them, with dialogue boost
/// at the foot.
Future<void> _chooseAudio(
  PlayerController player,
  List<dynamic> streams,
) async {
  final choice = await getIt<NavService>().openSheet<int>(
    (context) => NfOptionList<int>(
      title: 'Audio',
      selected: player.audioIndex.value,
      onPick: (index) => Navigator.of(context).pop(index),
      options: [
        if (streams.length > 1)
          for (final stream in streams)
            NfOption(
              stream.index as int,
              (languageName(stream.language as String?).isNotEmpty
                  ? languageName(stream.language as String?)
                  : (stream.title as String?) ??
                        'Track ${(stream.index as int) + 1}'),
              detail: stream.format as String,
            ),
      ],
      footer: Padding(
        padding: const EdgeInsets.fromLTRB(22, 4, 22, 0),
        child: SignalBuilder(
          builder: (context) => AccountToggle(
            title: dialogueBoostTitle,
            detail: dialogueBoostDetail,
            value: getIt<SessionService>().playbackPrefs.value.dialogueBoost,
            onChanged: (on) => unawaited(player.setDialogueBoost(on)),
          ),
        ),
      ),
    ),
  );
  if (choice != null) await player.chooseAudio(choice);
}

/// This device's choices for the player, as on the web's settings menu.
Future<void> _openSettings(
  PlayerController player,
) => getIt<NavService>().openSheet<void>(
  (context) => SignalBuilder(
    builder: (context) {
      final service = getIt<PlaybackService>();
      final current = service.current.value;
      final qualities =
          current != null &&
          !player.isGuest.value &&
          current.qualities.isNotEmpty;
      return SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(22, 20, 22, 16),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Settings', style: NfType.sectionTitle),
            const SizedBox(height: 10),
            AccountToggle(
              title: 'Keep playing in a mini player',
              detail: 'Leaving the player shrinks it while you browse',
              value: service.keepMini.value,
              onChanged: (value) => unawaited(service.rememberKeepMini(value)),
            ),
            AccountToggle(
              title: 'Blurred background',
              detail: 'The title’s art around the picture, rather than black',
              value: service.backdrop.value,
              onChanged: (value) => unawaited(service.rememberBackdrop(value)),
            ),
            if (current != null && !player.isGuest.value) const _SkipSteps(),
            if (qualities)
              InkWell(
                borderRadius: BorderRadius.circular(NfRadii.s),
                onTap: () {
                  Navigator.of(context).pop();
                  unawaited(_chooseQuality(player, current));
                },
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 10),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(
                          'Quality',
                          style: nfText(14.5, weight: 550),
                        ),
                      ),
                      Text(_qualityName(current), style: NfType.small),
                      const SizedBox(width: 6),
                      const Icon(
                        PhosphorIconsRegular.caretRight,
                        size: 16,
                        color: NfColors.text3,
                      ),
                    ],
                  ),
                ),
              ),
            if (_reportable(current))
              InkWell(
                borderRadius: BorderRadius.circular(NfRadii.s),
                onTap: () {
                  Navigator.of(context).pop();
                  unawaited(_reportProblem(player, current!));
                },
                child: Padding(
                  padding: const EdgeInsets.symmetric(vertical: 10),
                  child: Row(
                    children: [
                      Expanded(
                        child: Text(
                          'Report a problem',
                          style: nfText(14.5, weight: 550),
                        ),
                      ),
                      const Icon(
                        PhosphorIconsRegular.caretRight,
                        size: 16,
                        color: NfColors.text3,
                      ),
                    ],
                  ),
                ),
              ),
          ],
        ),
      );
    },
  ),
);

/// A title from the home server the viewer may report, rather than a linked
/// server's.
bool _reportable(ActivePlayback? current) {
  final work = current?.work;
  return work != null &&
      work.server == null &&
      getIt<ReportsService>().allowed.value &&
      const {'MOVIE', 'EPISODE'}.contains(work.kind);
}

/// Report a problem with what's playing, with where it's got to, the tracks
/// chosen and how the server is sending it.
Future<void> _reportProblem(
  PlayerController player,
  ActivePlayback current,
) async {
  final work = current.work;
  if (work == null) return;
  final streams = current.version?.probe.audio ?? const [];
  final chosen = player.audioIndex.value;
  final audio =
      streams.where((s) => s.index == chosen).firstOrNull ??
      streams.where((s) => s.isDefault).firstOrNull ??
      streams.firstOrNull;
  final subtitle = player.subtitleIndex.value;
  final decision = current.session?.decision;
  await getIt<ReportsService>().openReport(
    ReportTarget(
      work: work,
      editionId: current.edition?.id ?? current.version?.editionId,
      mediaFileId: current.version?.id,
      positionMs: player.position.value,
      audio: audio == null
          ? null
          : audioTrackName(
              language: audio.language,
              title: audio.title,
              channels: audio.channels,
              index: audio.index,
            ),
      subtitles: subtitle == null
          ? null
          : current.subtitleTracks
                .where((t) => t.index == subtitle)
                .firstOrNull
                ?.label,
      // A file played here as it is has no session to say how.
      plan: decision?.plan ?? GPlaybackPlanKind.DIRECT_PLAY,
      reasons: [...?decision?.reasons.map((r) => r.code)],
    ),
  );
}

/// How far skips go, in one row as on the web.
class _SkipSteps extends SignalWidget {
  const _SkipSteps();

  @override
  Widget build(BuildContext context) {
    final service = getIt<PlaybackService>();
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 10),
      child: Row(
        children: [
          Expanded(child: Text('Skip by', style: nfText(14.5, weight: 550))),
          for (final seconds in skipSteps)
            Padding(
              padding: const EdgeInsets.only(left: 6),
              child: NfChip(
                '$seconds s',
                selected: service.skipStep.value == seconds,
                onTap: () => unawaited(service.rememberSkipStep(seconds)),
                size: NfChipSize.regular,
              ),
            ),
        ],
      ),
    );
  }
}

String _qualityName(ActivePlayback current) => switch (current.quality.kind) {
  QualityKind.original => 'Original',
  QualityKind.auto => 'Auto',
  QualityKind.pinned =>
    current.qualities
            .where((step) => step.bitrateBps == current.quality.bitrateBps)
            .firstOrNull
            ?.label ??
        megabits(current.quality.bitrateBps),
};

Future<void> _chooseQuality(
  PlayerController player,
  ActivePlayback current,
) async {
  final source = current.session?.decision?.source;
  final choice = await pickOption<QualityChoice>(
    title: 'Quality',
    selected: current.quality,
    options: [
      NfOption(
        QualityChoice.original,
        'Original',
        detail: [
          ?frameLabel(source?.width, source?.height),
          megabits(source?.bitrateBps),
        ].where((part) => part.isNotEmpty).join(' · ').ifEmptyNull,
      ),
      const NfOption(
        QualityChoice.auto,
        'Auto',
        detail: 'Adapts to your connection',
      ),
      for (final step in current.qualities)
        NfOption(
          QualityChoice.pinned(step.bitrateBps),
          step.label,
          detail: megabits(step.bitrateBps),
        ),
    ],
  );
  if (choice != null) await player.setQuality(choice);
}

/// The file's subtitle tracks, and while one is on, its timing as the last
/// row, which opens in place.
Future<void> _chooseSubtitles(
  PlayerController player,
  ActivePlayback current,
) async {
  const off = -1;
  final timing = signal(false);
  final choice = await getIt<NavService>().openSheet<int>(
    (context) => AnimatedSize(
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : NfMotion.fast,
      curve: NfMotion.easeOut,
      alignment: Alignment.topCenter,
      child: SignalBuilder(
        builder: (context) {
          if (timing.value) {
            return _SubtitleTiming(
              player: player,
              onBack: () => timing.value = false,
            );
          }
          final on = player.subtitleIndex.value != null;
          return NfOptionList<int>(
            title: 'Subtitles',
            selected: player.subtitleIndex.value ?? off,
            onPick: (index) => Navigator.of(context).pop(index),
            options: [
              const NfOption(off, 'Off'),
              for (final track in current.subtitleTracks)
                NfOption(
                  track.index,
                  track.label,
                  detail: [
                    if (track.forced) 'Forced',
                    if (current.transcoding && track.isImage) 'Burned in',
                  ].join(' · ').ifEmptyNull,
                ),
            ],
            footer: on
                ? InkWell(
                    onTap: () => timing.value = true,
                    child: Padding(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 22,
                        vertical: 12,
                      ),
                      child: Row(
                        children: [
                          Expanded(child: Text('Timing', style: NfType.body)),
                          Text(
                            subtitleTiming(player.subtitleShift.value),
                            style: NfType.small,
                          ),
                          const SizedBox(width: 6),
                          const Icon(
                            PhosphorIconsRegular.caretRight,
                            size: 16,
                            color: NfColors.text3,
                          ),
                        ],
                      ),
                    ),
                  )
                : null,
          );
        },
      ),
    ),
  );
  if (choice != null) {
    await player.chooseSubtitle(choice == off ? null : choice);
  }
}

/// Earlier and Later move the track showing a step at a time, and on while
/// held; the shift sits between them.
class _SubtitleTiming extends StatefulWidget {
  const _SubtitleTiming({required this.player, required this.onBack});

  final PlayerController player;
  final VoidCallback onBack;

  @override
  State<_SubtitleTiming> createState() => _SubtitleTimingState();
}

class _SubtitleTimingState extends State<_SubtitleTiming> {
  Timer? _hold;

  /// The held press already stepped by repeating, so letting go isn't
  /// another step.
  bool _repeated = false;

  @override
  void dispose() {
    _hold?.cancel();
    super.dispose();
  }

  void _startHold(int steps) {
    _hold?.cancel();
    _repeated = false;
    _hold = Timer(const Duration(milliseconds: 400), () {
      _hold = Timer.periodic(const Duration(milliseconds: 90), (_) {
        _repeated = true;
        widget.player.nudgeSubtitles(steps);
      });
    });
  }

  void _endHold() {
    _hold?.cancel();
    _hold = null;
    // The button's press lands later in this same pointer-up; a key press
    // afterwards steps as usual.
    scheduleMicrotask(() => _repeated = false);
  }

  Widget _step(String label, IconData icon, int steps) => Listener(
    onPointerDown: (_) => _startHold(steps),
    onPointerUp: (_) => _endHold(),
    onPointerCancel: (_) => _endHold(),
    child: NfButton(
      label: label,
      icon: Icon(icon, size: 15),
      onPressed: () {
        if (!_repeated) widget.player.nudgeSubtitles(steps);
      },
    ),
  );

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final shift = widget.player.subtitleShift.value;
      return Padding(
        padding: const EdgeInsets.fromLTRB(10, 12, 22, 24),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Row(
              children: [
                NfIconButton(
                  icon: PhosphorIconsRegular.caretLeft,
                  label: 'Back to subtitles',
                  size: 40,
                  onPressed: widget.onBack,
                ),
                const SizedBox(width: 4),
                Text('Timing', style: NfType.sectionTitle),
              ],
            ),
            const SizedBox(height: 14),
            Padding(
              padding: const EdgeInsets.only(left: 12),
              child: Row(
                children: [
                  _step('Earlier', PhosphorIconsRegular.minus, -1),
                  Expanded(
                    child: Semantics(
                      liveRegion: true,
                      child: Text(
                        subtitleTiming(shift),
                        textAlign: TextAlign.center,
                        style: nfText(
                          20,
                          weight: 700,
                        ).copyWith(fontFeatures: NfType.tabular),
                      ),
                    ),
                  ),
                  _step('Later', PhosphorIconsRegular.plus, 1),
                ],
              ),
            ),
            const SizedBox(height: 10),
            Padding(
              padding: const EdgeInsets.only(left: 12),
              child: Text(
                'Later shows the words later. Kept for this track on every '
                'device.',
                textAlign: TextAlign.center,
                style: NfType.caption,
              ),
            ),
            const SizedBox(height: 8),
            Center(
              child: NfButton(
                label: 'Reset',
                icon: const Icon(
                  PhosphorIconsRegular.arrowCounterClockwise,
                  size: 15,
                ),
                style: NfButtonStyle.ghost,
                size: NfButtonSize.small,
                onPressed: shift == 0
                    ? null
                    : () => widget.player.setSubtitleShift(0),
              ),
            ),
          ],
        ),
      );
    },
  );
}

extension on String {
  String? get ifEmptyNull => isEmpty ? null : this;
}

/// Why this is playing the way it is: the route, the plan, and what actually
/// decoded it, which is the first thing to check when a title stutters.
class _InfoPanel extends SignalWidget {
  const _InfoPanel({required this.player});
  final PlayerController player;

  static const _plans = {
    'DIRECT_PLAY': 'Direct play',
    'REMUX': 'Direct stream (remux)',
    'TRANSCODE_AUDIO': 'Transcoding audio',
    'TRANSCODE_VIDEO': 'Transcoding video',
    'TRANSCODE': 'Transcoding',
  };

  @override
  Widget build(BuildContext context) {
    if (!player.infoOpen.value) return const SizedBox.shrink();
    final current = getIt<PlaybackService>().current.value;
    final decision = current?.session?.decision;
    final stats = player.stats.value;
    final video = current?.version?.probe.video;
    final profile = getIt<DecoderProbeService>().profile.value;
    // A transcode's source says nothing about how its stream decodes.
    final tier =
        video == null || profile == null || (current?.transcoding ?? false)
        ? null
        : profile.tierOf(video);
    final rows = <(String, String)>[
      (
        'Playing',
        current?.localPath != null
            ? 'Downloaded file'
            : (_plans[decision?.plan.name] ?? decision?.plan.name ?? '—'),
      ),
      if (stats != null)
        (
          'Decoder',
          stats.hardware ? 'Hardware (${stats.decoder})' : 'Software',
        ),
      if (tier != null)
        (
          'Expected',
          switch (tier) {
            DecodeTier.hardware => 'Hardware',
            DecodeTier.software => 'Software',
            DecodeTier.server => 'Beyond this device',
          },
        ),
      if (video != null) ('Source', current!.version!.label ?? ''),
      if (decision?.target.videoCodec != null &&
          decision!.route.name != 'DIRECT')
        (
          'Target',
          '${codecName(decision.target.videoCodec?.name)} ${decision.target.width}×${decision.target.height}',
        ),
      if (decision?.encoder != null)
        (
          'Encoder',
          '${decision!.encoder}${decision.hardware ? ' (hardware)' : ''}',
        ),
      if (current != null && current.session != null)
        (
          'Quality',
          [
            switch (current.quality.kind) {
              QualityKind.auto => 'Auto',
              QualityKind.original => 'Original',
              QualityKind.pinned => 'Pinned',
            },
            if (player.stepName.value case final step?)
              '$step at ${megabits(player.variant.value?.bandwidth)}',
          ].join(' · '),
        ),
      if (player.estimateBps.value case final estimate?)
        ('Connection', megabits(estimate)),
      if (stats != null) ...[
        ('Picture', stats.size),
        ('Frame rate', stats.fps),
        ('Dropped', stats.dropped),
        ('Buffer', '${stats.bufferSeconds.toStringAsFixed(1)} s'),
      ],
      if (decision != null)
        for (final reason in decision.reasons) ('Why', reason.description),
    ];
    return Align(
      alignment: Alignment.topRight,
      child: SafeArea(
        child: Container(
          margin: const EdgeInsets.fromLTRB(16, 60, 16, 16),
          padding: const EdgeInsets.all(14),
          constraints: const BoxConstraints(maxWidth: 340),
          decoration: BoxDecoration(
            color: const Color(0xE60C0E12),
            borderRadius: BorderRadius.circular(NfRadii.m),
            border: Border.all(color: NfColors.lineStrong),
          ),
          child: SingleChildScrollView(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              mainAxisSize: MainAxisSize.min,
              children: [
                for (final (term, value) in rows)
                  Padding(
                    padding: const EdgeInsets.only(bottom: 5),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        SizedBox(
                          width: 76,
                          child: Text(term, style: NfType.caption),
                        ),
                        Expanded(
                          child: Text(value, style: nfText(12.5, weight: 500)),
                        ),
                      ],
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

/// Holds the player the way it's turned now, or lets it follow the device
/// again.
class _RotationLock extends SignalWidget {
  const _RotationLock({required this.player});
  final PlayerController player;

  @override
  Widget build(BuildContext context) {
    final held = player.heldOrientation.value != null;
    return NfIconButton(
      icon: held
          ? PhosphorIconsFill.lockSimple
          : PhosphorIconsRegular.deviceRotate,
      label: held ? 'Unlock rotation' : 'Lock rotation',
      color: held ? NfColors.accent : NfColors.text,
      onPressed: () => unawaited(
        player.holdOrientation(held ? null : MediaQuery.orientationOf(context)),
      ),
    );
  }
}

/// A phone held upright: the picture across the top with its own controls,
/// then the title and, for an episode, the episodes around it, as a page.
/// Turning the phone sideways gives the picture the whole screen.
class _Upright extends StatefulWidget {
  const _Upright({required this.player});
  final PlayerController player;

  @override
  State<_Upright> createState() => _UprightState();
}

class _UprightState extends State<_Upright>
    with SingleTickerProviderStateMixin {
  NowPlaying? _now;

  /// How far the picture has pulled the page down, in logical pixels; less
  /// than nothing while it's pushed up past the top, where it gives a little.
  late final _pull = AnimationController.unbounded(vsync: this);

  /// How far the finger has gone since the drag began, which [_pull] follows
  /// one for one downward and rubber-banded upward.
  double _dragged = 0;
  final _tab = signal<_UprightTab?>(null);
  final _scroll = ScrollController();
  final _barKey = GlobalKey();

  /// A new one for each title, so the next episode lists its own season.
  NowPlaying? _nowFor(WorkSummary? work) {
    if (work?.id != _now?.work.id) {
      _now?.dispose();
      _now = work == null ? null : NowPlaying(work);
    }
    return _now;
  }

  @override
  void dispose() {
    _now?.dispose();
    _tab.dispose();
    _scroll.dispose();
    _pull.dispose();
    super.dispose();
  }

  /// The route's first entry, which is the one that hides everything under
  /// it. It's made see-through while the page is pulled so the app shows
  /// above, as the framework does during a route's own transition.
  OverlayEntry? get _entry {
    final entries = ModalRoute.of(context)?.overlayEntries;
    return entries == null || entries.isEmpty ? null : entries.first;
  }

  void _pullBy(double dy) {
    final height = MediaQuery.sizeOf(context).height;
    // Caught on its way back: the drag carries on from where it is.
    if (_pull.isAnimating) {
      _pull.stop();
      _dragged = max(0, _pull.value);
    }
    final before = _dragged;
    _dragged += dy;
    if (_pull.value <= 0 && _dragged > 0) _entry?.opaque = false;
    if (PullAway.crosses(before, _dragged, height)) PullAway.crossed();
    // Upward there's nowhere to go, so it gives a little and stops.
    _pull.value = _dragged >= 0
        ? _dragged
        : -PullAway.rubberBand(-_dragged, height / 4);
  }

  void _letGo(double velocity) {
    final height = MediaQuery.sizeOf(context).height;
    final pulled = _pull.value;
    _dragged = 0;
    if (pulled == 0) return;
    if (pulled > 0 &&
        PullAway.completes(
          pulled: pulled,
          extent: height,
          velocity: velocity,
        )) {
      // The route fades out from where it was let go, and the picture flies
      // to the mini player from there.
      unawaited(getIt<PlaybackService>().leave());
      return;
    }
    final still = MediaQuery.disableAnimationsOf(context);
    _pull
        .animateTo(
          0,
          duration: still ? Duration.zero : NfMotion.base,
          curve: NfMotion.easeOut,
        )
        .whenCompleteOrCancel(() {
          if (!mounted || _pull.value != 0) return;
          final route = ModalRoute.of(context);
          if (route != null && route.isCurrent) _entry?.opaque = route.opaque;
        });
  }

  @override
  Widget build(BuildContext context) {
    final player = widget.player;
    return SignalBuilder(
      builder: (context) {
        final current = getIt<PlaybackService>().current.value;
        if (current == null) return const SizedBox.expand();
        final now = _nowFor(current.work);
        final page = ColoredBox(
          color: NfColors.bg,
          child: Stack(
            children: [
              Column(
                children: [
                  ColoredBox(
                    color: Colors.black,
                    child: SafeArea(
                      bottom: false,
                      child: AspectRatio(
                        aspectRatio: 16 / 9,
                        child: _UprightPicture(
                          player: player,
                          onPull: _pullBy,
                          onPullEnd: _letGo,
                        ),
                      ),
                    ),
                  ),
                  // The preview of a scrub rises over the picture rather
                  // than pushing the page down.
                  SizedBox(
                    height: 28,
                    child: Stack(
                      clipBehavior: Clip.none,
                      children: [
                        Positioned(
                          left: 12,
                          right: 12,
                          bottom: 0,
                          child: _Scrubber(player: player, current: current),
                        ),
                      ],
                    ),
                  ),
                  Expanded(
                    child: _UprightDetails(
                      player: player,
                      current: current,
                      now: now,
                      tab: _tab,
                      scroll: _scroll,
                      barKey: _barKey,
                    ),
                  ),
                ],
              ),
              _InfoPanel(player: player),
            ],
          ),
        );
        // Pulled down by its picture, the page follows the finger, and the
        // app shows above it.
        // Pushed up, the page's own colour fills in under it.
        return AnimatedBuilder(
          animation: _pull,
          builder: (context, child) => ColoredBox(
            color: _pull.value < 0 ? NfColors.bg : Colors.transparent,
            child: Transform.translate(
              offset: Offset(0, _pull.value),
              child: child,
            ),
          ),
          child: page,
        );
      },
    );
  }
}

class _UprightPicture extends StatelessWidget {
  const _UprightPicture({required this.player, this.onPull, this.onPullEnd});
  final PlayerController player;
  final void Function(double dy)? onPull;
  final void Function(double velocity)? onPullEnd;

  @override
  Widget build(BuildContext context) => Stack(
    fit: StackFit.expand,
    children: [
      const _Backdrop(),
      PlayerPicture(player: player, fill: Colors.transparent),
      _Gestures(player: player, onPull: onPull, onPullEnd: onPullEnd),
      _Status(player: player),
      _Flash(player: player),
      _UprightChrome(player: player),
      _UprightSkip(player: player),
      _Problem(player: player),
    ],
  );
}

/// Skip and Up next in the upright picture, where the full screen has them:
/// bottom right, over the picture, risen above the controls' bottom row while
/// it shows, and still there once the controls hide.
class _UprightSkip extends SignalWidget {
  const _UprightSkip({required this.player});
  final PlayerController player;

  /// The controls' bottom row, with the padding around it.
  static const _controlsRow = 42.0;

  @override
  Widget build(BuildContext context) {
    final lifted = player.chromeVisible.value;
    final still = MediaQuery.disableAnimationsOf(context);
    return AnimatedPositioned(
      duration: still ? Duration.zero : controlsFade,
      curve: NfMotion.easeOut,
      right: 8 + MediaQuery.paddingOf(context).right,
      bottom: lifted ? _controlsRow - 8 : 0,
      child: _SkipAndNext(player: player, size: NfButtonSize.small),
    );
  }
}

class _UprightChrome extends SignalWidget {
  const _UprightChrome({required this.player});
  final PlayerController player;

  @override
  Widget build(BuildContext context) {
    final service = getIt<PlaybackService>();
    final current = service.current.value;
    if (current == null) return const SizedBox.shrink();
    final visible = player.chromeVisible.value;
    final length = player.duration.value;
    final position = player.position.value;
    final audio = current.version?.probe.audio ?? const [];
    // Its menu also holds dialogue boost, which needs only sound.
    final hasAudio = audio.isNotEmpty || player.audioTracks.value.isNotEmpty;
    final hasSubtitles =
        current.subtitleTracks.isNotEmpty ||
        player.embeddedSubtitles.value.isNotEmpty;
    return IgnorePointer(
      ignoring: !visible,
      child: AnimatedOpacity(
        opacity: visible ? 1 : 0,
        duration: controlsFade,
        curve: NfMotion.easeOut,
        // As the full screen's: the shade doesn't take the taps that hide it.
        child: Stack(
          fit: StackFit.expand,
          children: [
            const IgnorePointer(child: ColoredBox(color: Color(0x73000000))),
            Padding(
              padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
              child: Column(
                children: [
                  Row(
                    children: [
                      NfIconButton(
                        icon: PhosphorIconsRegular.caretDown,
                        label: service.keepMini.value
                            ? 'Minimize player'
                            : 'Close player',
                        size: 40,
                        onPressed: () => unawaited(service.leave()),
                      ),
                      const Spacer(),
                      Semantics(
                        label: 'Playback info',
                        child: NfChip(
                          player.routeLabel.value,
                          selected: player.infoOpen.value,
                          onTap: player.toggleInfo,
                          size: NfChipSize.regular,
                        ),
                      ),
                      if (!_isDesktop) _RotationLock(player: player),
                      NfIconButton(
                        icon: PhosphorIconsRegular.gear,
                        label: 'Settings',
                        size: 40,
                        onPressed: () => _openSettings(player),
                      ),
                    ],
                  ),
                  Expanded(
                    child: Center(
                      child: _Transport(player: player, compact: true),
                    ),
                  ),
                  Row(
                    children: [
                      const SizedBox(width: 10),
                      Expanded(
                        child: _TimeReadout(
                          position: position,
                          length: length,
                          size: 12,
                        ),
                      ),
                      if (hasAudio)
                        NfIconButton(
                          icon: PhosphorIconsRegular.translate,
                          label: 'Audio',
                          size: 40,
                          onPressed: () => _chooseAudio(player, audio),
                        ),
                      if (hasSubtitles)
                        NfIconButton(
                          icon: player.subtitleIndex.value != null
                              ? PhosphorIconsFill.subtitles
                              : PhosphorIconsRegular.subtitles,
                          label: 'Subtitles',
                          size: 40,
                          onPressed: () => _chooseSubtitles(player, current),
                        ),
                      NfIconButton(
                        icon: PhosphorIconsRegular.cornersOut,
                        label: 'Fullscreen',
                        size: 40,
                        onPressed: _isDesktop
                            ? player.toggleFullscreen
                            : () =>
                                  unawaited(player.turn(Orientation.landscape)),
                      ),
                    ],
                  ),
                ],
              ),
            ),
          ],
        ),
      ),
    );
  }
}

/// What a phone held upright shows under the picture's tabs.
enum _UprightTab { episodes, chapters, cast, similar }

class _UprightDetails extends SignalWidget {
  const _UprightDetails({
    required this.player,
    required this.current,
    required this.now,
    required this.tab,
    required this.scroll,
    required this.barKey,
  });

  final PlayerController player;
  final ActivePlayback current;
  final NowPlaying? now;

  /// The viewer's last choice, kept from one episode to the next.
  final Signal<_UprightTab?> tab;
  final ScrollController scroll;
  final GlobalKey barKey;

  @override
  Widget build(BuildContext context) {
    final work = current.work;
    final detail = now?.detail.value;
    final genres = [
      for (final tag in detail?.tags ?? const <GWorkDetailData_work_tags>[])
        if (tag.namespace == 'genre') tag.display,
    ];
    final parental = detail?.tags
        .where((tag) => tag.namespace == 'parental')
        .firstOrNull
        ?.display;
    // An episode leads with its show, which a card from a show's page
    // doesn't carry: the title's details do.
    final series = detail?.seriesTitle ?? work?.seriesTitle;
    final episode = work != null && work.isEpisode && series != null;
    final heading = episode ? series : work?.title ?? current.title;
    final line = work == null
        ? current.subtitle
        : [
            work.subtitle,
            if (episode && work.episodeTitle.isEmpty) work.title,
            if (episode) work.episodeTitle,
          ].where((part) => part.isNotEmpty).join(' · ');
    final facts = [
      if (work?.isEpisode ?? false) ?work?.year?.toString(),
      runtime(current.edition?.runtimeMs ?? work?.runtimeMs),
      ?parental,
    ].where((part) => part.isNotEmpty).join(' · ');
    final overview = detail?.overview ?? work?.overview;

    final edition = current.edition;
    final stops = chapterStops(edition);
    final credits = now?.credits.value ?? const <Credit>[];
    final tabs = [
      if (work?.isEpisode ?? false) (_UprightTab.episodes, 'Episodes'),
      if (stops.isNotEmpty)
        (
          _UprightTab.chapters,
          edition?.chapters.isNotEmpty ?? false ? 'Chapters' : 'Scenes',
        ),
      if (credits.isNotEmpty) (_UprightTab.cast, 'Cast'),
      if (work != null) (_UprightTab.similar, 'More like this'),
    ];
    final wanted = tab.value;
    final chosen = tabs.any((entry) => entry.$1 == wanted)
        ? wanted
        : tabs.firstOrNull?.$1;
    final bottom = 18 + MediaQuery.paddingOf(context).bottom;

    void choose(_UprightTab next) {
      tab.value = next;
      // With the bar held at the top, the new tab opens from its start.
      final sliver = barKey.currentContext
          ?.findAncestorRenderObjectOfType<RenderSliver>();
      final top = sliver?.constraints.precedingScrollExtent;
      if (top != null && scroll.hasClients && scroll.offset > top) {
        scroll.jumpTo(top);
      }
    }

    return LayoutBuilder(
      builder: (context, box) => CustomScrollView(
        controller: scroll,
        slivers: [
          SliverPadding(
            padding: EdgeInsets.fromLTRB(
              18,
              12,
              18,
              chosen == null ? bottom : 18,
            ),
            sliver: SliverList.list(
              children: [
                Text(heading, style: nfText(20, weight: 650, height: 1.25)),
                if (line.isNotEmpty) ...[
                  const SizedBox(height: 4),
                  Text(
                    line,
                    style: nfText(14.5, weight: 550, color: NfColors.text2),
                  ),
                ],
                if (facts.isNotEmpty || genres.isNotEmpty) ...[
                  const SizedBox(height: 6),
                  Text(
                    [
                      facts,
                      genres.join(', '),
                    ].where((p) => p.isNotEmpty).join(' · '),
                    style: NfType.caption,
                  ),
                ],
                if (overview != null && overview.isNotEmpty) ...[
                  const SizedBox(height: 12),
                  _Overview(text: overview),
                ],
                if (player.nextUp.value case final next?
                    when player.countdown.value == null) ...[
                  const SizedBox(height: 14),
                  Align(
                    alignment: Alignment.centerLeft,
                    child: NfButton(
                      label: 'Next episode',
                      style: NfButtonStyle.glass,
                      icon: const Icon(PhosphorIconsFill.skipForward),
                      onPressed: player.playNext,
                      key: ValueKey(next.id),
                    ),
                  ),
                ],
              ],
            ),
          ),
          if (chosen != null) ...[
            SliverPersistentHeader(
              pinned: true,
              delegate: _UprightTabBar(
                key: barKey,
                tabs: tabs,
                chosen: chosen,
                onChoose: choose,
              ),
            ),
            SliverToBoxAdapter(
              // Tall enough that the bar can stay at the top on any tab.
              child: ConstrainedBox(
                constraints: BoxConstraints(
                  minHeight: max(0, box.maxHeight - _UprightTabBar.height),
                ),
                child: Padding(
                  padding: EdgeInsets.fromLTRB(18, 10, 18, bottom),
                  child: switch (chosen) {
                    _UprightTab.episodes => _UprightEpisodes(
                      now: now,
                      playingId: work?.id,
                    ),
                    _UprightTab.chapters => _UprightStops(
                      player: player,
                      current: current,
                      stops: stops,
                    ),
                    _UprightTab.cast => _UprightCast(
                      credits: credits,
                      server: work?.server?.origin,
                    ),
                    _UprightTab.similar => _UprightSimilar(now: now),
                  },
                ),
              ),
            ),
          ],
        ],
      ),
    );
  }
}

/// Text tabs with an accent bar under the chosen one, held at the top of the
/// page once it scrolls up to them.
class _UprightTabBar extends SliverPersistentHeaderDelegate {
  _UprightTabBar({
    required this.key,
    required this.tabs,
    required this.chosen,
    required this.onChoose,
  });

  static const height = 46.0;

  final GlobalKey key;
  final List<(_UprightTab, String)> tabs;
  final _UprightTab chosen;
  final ValueChanged<_UprightTab> onChoose;

  @override
  double get minExtent => height;

  @override
  double get maxExtent => height;

  @override
  bool shouldRebuild(_UprightTabBar old) =>
      old.chosen != chosen ||
      old.onChoose != onChoose ||
      old.tabs.map((t) => t.$2).join() != tabs.map((t) => t.$2).join();

  @override
  Widget build(BuildContext context, double shrinkOffset, bool overlaps) =>
      DecoratedBox(
        key: key,
        decoration: const BoxDecoration(
          color: NfColors.bg,
          border: Border(bottom: BorderSide(color: NfColors.line)),
        ),
        child: SingleChildScrollView(
          scrollDirection: Axis.horizontal,
          padding: const EdgeInsets.symmetric(horizontal: 8),
          child: Semantics(
            role: SemanticsRole.tabBar,
            container: true,
            explicitChildNodes: true,
            child: _UprightTabRow(
              tabs: tabs,
              chosen: chosen,
              onChoose: onChoose,
            ),
          ),
        ),
      );
}

/// The tabs, with one accent bar that springs across to the chosen one, as
/// the web's tab indicator does.
class _UprightTabRow extends StatefulWidget {
  const _UprightTabRow({
    required this.tabs,
    required this.chosen,
    required this.onChoose,
  });

  final List<(_UprightTab, String)> tabs;
  final _UprightTab chosen;
  final ValueChanged<_UprightTab> onChoose;

  @override
  State<_UprightTabRow> createState() => _UprightTabRowState();
}

class _UprightTabRowState extends State<_UprightTabRow> {
  final _row = GlobalKey();
  final _keys = <_UprightTab, GlobalKey>{};

  /// The chosen tab's left edge and width, once laid out.
  final _bar = signal<(double, double)?>(null);

  /// The first placement doesn't slide in from nowhere.
  var _placed = false;

  void _measure() {
    if (!mounted) return;
    final row = _row.currentContext?.findRenderObject() as RenderBox?;
    final tab =
        _keys[widget.chosen]?.currentContext?.findRenderObject() as RenderBox?;
    if (row == null || tab == null || !tab.hasSize) return;
    final left = tab.localToGlobal(Offset.zero, ancestor: row).dx;
    _placed = _bar.peek() != null;
    _bar.value = (left, tab.size.width);
  }

  @override
  Widget build(BuildContext context) {
    // A tab's width only shows after layout.
    WidgetsBinding.instance.addPostFrameCallback((_) => _measure());
    final still = MediaQuery.disableAnimationsOf(context);
    return Stack(
      key: _row,
      children: [
        Row(
          children: [
            for (final (tab, label) in widget.tabs)
              _UprightTabButton(
                key: _keys.putIfAbsent(tab, GlobalKey.new),
                label: label,
                selected: tab == widget.chosen,
                onTap: () => widget.onChoose(tab),
              ),
          ],
        ),
        SignalBuilder(
          builder: (_) {
            final bar = _bar.value;
            if (bar == null) return const SizedBox.shrink();
            final (left, width) = bar;
            return AnimatedPositioned(
              duration: still || !_placed ? Duration.zero : NfMotion.slow,
              curve: NfMotion.spring,
              // Inside the button's own padding, under its label.
              left: left + 10,
              width: width - 20,
              bottom: 0,
              height: 2,
              child: DecoratedBox(
                decoration: BoxDecoration(
                  color: NfColors.accent,
                  borderRadius: BorderRadius.circular(2),
                ),
              ),
            );
          },
        ),
      ],
    );
  }
}

class _UprightTabButton extends StatelessWidget {
  const _UprightTabButton({
    super.key,
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final duration = MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : NfMotion.fast;
    return Semantics(
      role: SemanticsRole.tab,
      selected: selected,
      container: true,
      child: InkWell(
        onTap: selected ? () {} : onTap,
        borderRadius: BorderRadius.circular(NfRadii.s),
        child: Padding(
          padding: const EdgeInsets.symmetric(horizontal: 10),
          child: IntrinsicWidth(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Expanded(
                  child: Center(
                    child: AnimatedDefaultTextStyle(
                      duration: duration,
                      style: nfText(
                        14.5,
                        weight: 600,
                        color: selected ? NfColors.text : NfColors.text3,
                      ),
                      child: Text(label, maxLines: 1),
                    ),
                  ),
                ),
                // Where the row's sliding bar runs.
                const SizedBox(height: 2),
              ],
            ),
          ),
        ),
      ),
    );
  }
}

class _UprightEpisodes extends SignalWidget {
  const _UprightEpisodes({required this.now, required this.playingId});
  final NowPlaying? now;
  final String? playingId;

  @override
  Widget build(BuildContext context) {
    final episodes = now?.episodes.value ?? const <WorkSummary>[];
    final seasons = now?.seasons.value ?? const <WorkSummary>[];
    final loading = now?.loadingEpisodes.value ?? true;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        if (seasons.length > 1) ...[
          SizedBox(
            height: 36,
            child: ListView(
              scrollDirection: Axis.horizontal,
              children: [
                for (final season in seasons)
                  Padding(
                    padding: const EdgeInsets.only(right: 8),
                    child: NfChip(
                      season.title,
                      selected: now?.season.value?.id == season.id,
                      onTap: () => unawaited(now?.chooseSeason(season)),
                      size: NfChipSize.regular,
                    ),
                  ),
              ],
            ),
          ),
          const SizedBox(height: 8),
        ],
        if (loading && episodes.isEmpty)
          const _UprightRowSkeletons()
        else if (episodes.isEmpty)
          const _UprightNote('Nothing else in this season yet.')
        else
          Rollout(
            key: ValueKey(now?.season.value?.id),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final (index, episode) in episodes.indexed)
                  RolloutItem(
                    index: index,
                    child: _UprightEpisode(
                      episode: episode,
                      playing: episode.id == playingId,
                    ),
                  ),
              ],
            ),
          ),
      ],
    );
  }
}

/// A chapter or scene, in the same shape as an episode: the frame there, its
/// name and where it starts.
class _UprightStops extends SignalWidget {
  const _UprightStops({
    required this.player,
    required this.current,
    required this.stops,
  });

  final PlayerController player;
  final ActivePlayback current;
  final List<Stop> stops;

  @override
  Widget build(BuildContext context) {
    final edition = current.edition;
    final scenes = edition?.chapters.isEmpty ?? true;
    final here = stopAt(stops, player.position.value);
    return Rollout(
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          for (final (index, stop) in stops.indexed)
            RolloutItem(
              index: index,
              child: _UprightRow(
                playing: index == here,
                onTap: () => player.seekTo(stop.positionMs),
                thumb: _StopFrame(
                  tile: tileAt(edition?.trickplay, stop.positionMs),
                  server: current.server?.origin,
                ),
                title:
                    stop.title ??
                    '${scenes ? 'Scene' : 'Chapter'} ${index + 1}',
                caption: index == here
                    ? 'Now · ${timecode(stop.positionMs)}'
                    : timecode(stop.positionMs),
              ),
            ),
        ],
      ),
    );
  }
}

class _StopFrame extends StatelessWidget {
  const _StopFrame({required this.tile, required this.server});
  final TrickTile? tile;
  final String? server;

  @override
  Widget build(BuildContext context) {
    final found = tile;
    return ColoredBox(
      color: NfColors.surface2,
      child: found == null
          ? const Center(
              child: Icon(
                PhosphorIconsRegular.filmStrip,
                size: 22,
                color: NfColors.text3,
              ),
            )
          : FittedBox(
              fit: BoxFit.cover,
              clipBehavior: Clip.hardEdge,
              child: SpriteThumb(
                url: found.url,
                server: server,
                x: found.x,
                y: found.y,
                width: found.width,
                height: found.height,
                sheetWidth: found.sheetWidth,
                sheetHeight: found.sheetHeight,
                displayWidth: 132,
              ),
            ),
    );
  }
}

class _UprightCast extends StatelessWidget {
  const _UprightCast({required this.credits, required this.server});
  final List<Credit> credits;
  final String? server;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    children: [
      for (final credit in credits)
        MergeSemantics(
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 7),
            child: Row(
              children: [
                PersonPhoto(
                  name: credit.name,
                  url: credit.photo?.url,
                  server: server,
                ),
                const SizedBox(width: 14),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        credit.name,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(14.5, weight: 600),
                      ),
                      if ((credit.character ?? credit.role) case final part?
                          when part.isNotEmpty) ...[
                        const SizedBox(height: 2),
                        Text(
                          crewRoles.contains(credit.role) ? credit.role! : part,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: NfType.caption,
                        ),
                      ],
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
    ],
  );
}

/// Posters, three across, each opening its title with this one carried on in
/// the mini player.
class _UprightSimilar extends SignalWidget {
  const _UprightSimilar({required this.now});
  final NowPlaying? now;

  @override
  Widget build(BuildContext context) {
    final similar = now?.similar.value;
    if (similar != null && similar.isEmpty) {
      return const _UprightNote('Nothing like it in your libraries yet.');
    }
    const across = 3;
    final cards = <Widget>[
      if (similar == null)
        for (var i = 0; i < across * 2; i++) const PosterSkeleton()
      else
        for (final (index, work) in similar.indexed)
          RolloutItem(
            index: index,
            child: WorkCard(work: work),
          ),
    ];
    // Rows as tall as their captions, which a grid's fixed cells can't be.
    final grid = Padding(
      padding: const EdgeInsets.only(top: 6),
      child: Column(
        spacing: 18,
        children: [
          for (var start = 0; start < cards.length; start += across)
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 10,
              children: [
                for (var i = start; i < start + across; i++)
                  Expanded(
                    child: i < cards.length ? cards[i] : const SizedBox(),
                  ),
              ],
            ),
        ],
      ),
    );
    return similar == null ? grid : Rollout(child: grid);
  }
}

/// Rows of a tab while they load, in [_UprightRow]'s shape.
class _UprightRowSkeletons extends StatelessWidget {
  const _UprightRowSkeletons();

  @override
  Widget build(BuildContext context) => Column(
    children: [
      for (var i = 0; i < 3; i++)
        const Padding(
          padding: EdgeInsets.symmetric(vertical: 7),
          child: Row(
            children: [
              SizedBox(
                width: 132,
                child: AspectRatio(aspectRatio: 16 / 9, child: NfSkeleton()),
              ),
              SizedBox(width: 14),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    FractionallySizedBox(
                      widthFactor: 0.6,
                      child: NfSkeleton(height: 14, radius: NfRadii.xs),
                    ),
                    SizedBox(height: 8),
                    NfSkeleton(width: 64, height: 11, radius: NfRadii.xs),
                  ],
                ),
              ),
            ],
          ),
        ),
    ],
  );
}

class _UprightNote extends StatelessWidget {
  const _UprightNote(this.text);
  final String text;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 18),
    child: Text(text, style: NfType.bodyMuted),
  );
}

/// One row of a tab: a 16:9 picture, a name and a line under it, marked when
/// it's what's playing.
class _UprightRow extends StatelessWidget {
  const _UprightRow({
    required this.thumb,
    required this.title,
    required this.caption,
    required this.playing,
    this.onTap,
    this.onLongPress,
    this.badges = const [],
  });

  final Widget thumb;
  final String title;
  final String caption;
  final bool playing;
  final VoidCallback? onTap;
  final VoidCallback? onLongPress;

  /// Laid over the picture, as a progress bar or a watched mark.
  final List<Widget> badges;

  @override
  Widget build(BuildContext context) => InkWell(
    borderRadius: BorderRadius.circular(NfRadii.m),
    onTap: playing ? null : onTap,
    onLongPress: onLongPress,
    child: Padding(
      padding: const EdgeInsets.symmetric(vertical: 7),
      child: Row(
        children: [
          SizedBox(
            width: 132,
            child: AspectRatio(
              aspectRatio: 16 / 9,
              child: ClipRRect(
                borderRadius: BorderRadius.circular(NfRadii.m),
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    thumb,
                    if (playing)
                      DecoratedBox(
                        decoration: BoxDecoration(
                          color: const Color(0x8C000000),
                          borderRadius: BorderRadius.circular(NfRadii.m),
                          border: Border.all(color: NfColors.accent, width: 2),
                        ),
                        child: const Center(
                          child: Icon(
                            PhosphorIconsFill.speakerHigh,
                            size: 20,
                            color: NfColors.accent,
                          ),
                        ),
                      )
                    else
                      ...badges,
                  ],
                ),
              ),
            ),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(
                  title,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(
                    14,
                    weight: 600,
                    color: playing ? NfColors.accent : NfColors.text,
                  ),
                ),
                const SizedBox(height: 3),
                Text(
                  caption,
                  style: playing
                      ? nfText(
                          12,
                          weight: 600,
                          color: NfColors.accent,
                          height: 1.35,
                        )
                      : NfType.caption,
                ),
              ],
            ),
          ),
        ],
      ),
    ),
  );
}

class _Overview extends StatefulWidget {
  const _Overview({required this.text});
  final String text;

  @override
  State<_Overview> createState() => _OverviewState();
}

class _OverviewState extends State<_Overview> {
  final _expanded = signal(false);

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) => GestureDetector(
      onTap: () => _expanded.value = !_expanded.value,
      child: AnimatedSize(
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : NfMotion.base,
        alignment: Alignment.topCenter,
        child: Text(
          widget.text,
          maxLines: _expanded.value ? null : 3,
          overflow: _expanded.value ? null : TextOverflow.ellipsis,
          style: NfType.bodyMuted,
        ),
      ),
    ),
  );
}

class _UprightEpisode extends SignalWidget {
  const _UprightEpisode({required this.episode, required this.playing});
  final WorkSummary episode;
  final bool playing;

  @override
  Widget build(BuildContext context) {
    final data = getIt<WatchStateService>().of(episode);
    final position = data.positionMs ?? 0;
    final length = episode.runtimeMs ?? 0;
    final progress = !data.played && position > 0 && length > 0
        ? (position / length).clamp(0.0, 1.0)
        : null;
    final number = episode.indexNumber;
    return _UprightRow(
      playing: playing,
      onTap: () => getIt<PlaybackService>().playWork(episode),
      onLongPress: () => openWorkMenu(episode),
      thumb: Artwork(work: episode, kind: ArtKind.thumb),
      title: [?number?.toString(), episode.title].join('. '),
      caption: playing ? 'Playing' : runtime(episode.runtimeMs),
      badges: [
        if (progress != null)
          Positioned(
            left: 6,
            right: 6,
            bottom: 6,
            child: NfProgressBar(value: progress, height: 3),
          ),
        if (data.played)
          const Positioned(
            left: 6,
            top: 6,
            child: Icon(
              PhosphorIconsFill.checkCircle,
              size: 18,
              color: NfColors.accent,
            ),
          ),
      ],
    );
  }
}
