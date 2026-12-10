// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's moving parts, built once: the art flying between the docked bar
// and Now playing, the art-tinted wash behind Now playing, the bars on
// whatever is playing, the art settling back while paused, and skeletons in
// music's own shapes while a page loads. Each holds still under reduced
// motion.

import 'dart:async';
import 'dart:ui' show lerpDouble;

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/tokens.dart';
import '../../../theme.dart';
import '../../../utils/ambient.dart';
import '../../../layout/window.dart';
import '../../../widgets/nf_state.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_widgets.dart';

/// The playing track's art, flying between the docked bar and Now playing.
/// Only one of each may be on a page.
class MusicArtHero extends StatelessWidget {
  const MusicArtHero({super.key, required this.radius, required this.child});

  static const tag = 'music-art';
  final double radius;

  /// The art, whatever it is: a crossfade of covers, say.
  final Widget child;

  @override
  Widget build(BuildContext context) => HeroMode(
    enabled: !MediaQuery.disableAnimationsOf(context),
    child: Hero(tag: tag, flightShuttleBuilder: _shuttle, child: child),
  );

  /// The larger end's art, its corners easing between the two.
  static Widget _shuttle(
    BuildContext _,
    Animation<double> animation,
    HeroFlightDirection direction,
    BuildContext from,
    BuildContext to,
  ) {
    final bar = direction == HeroFlightDirection.push ? from : to;
    final page = direction == HeroFlightDirection.push ? to : from;
    final barRadius =
        bar.findAncestorWidgetOfExactType<MusicArtHero>()?.radius ?? 0;
    final pageRadius =
        page.findAncestorWidgetOfExactType<MusicArtHero>()?.radius ?? 0;
    final track = getIt<MusicService>().currentTrack.peek();
    return AnimatedBuilder(
      animation: animation,
      builder: (_, child) => ClipRRect(
        borderRadius: BorderRadius.circular(
          lerpDouble(barRadius, pageRadius, animation.value)!,
        ),
        child: child,
      ),
      child: track == null
          ? const SizedBox.expand()
          : MusicArt(work: track.work, radius: 0),
    );
  }
}

/// Now playing's art at rest while it plays, settling back a little while
/// paused, on the spring. The moment between two tracks isn't a pause, so
/// it settles only once the music has stayed stopped for [_settleAfter].
class BreathingArt extends StatefulWidget {
  const BreathingArt({super.key, required this.playing, required this.child});

  /// Followed here, as the art's page may not rebuild when it changes.
  final ReadonlySignal<bool> playing;
  final Widget child;

  @override
  State<BreathingArt> createState() => _BreathingArtState();
}

const _settleAfter = Duration(milliseconds: 350);

class _BreathingArtState extends State<BreathingArt> {
  late final _resting = signal(!widget.playing.peek());
  late final void Function() _stop;
  Timer? _settle;

  @override
  void initState() {
    super.initState();
    _stop = effect(() {
      final playing = widget.playing.value;
      untracked(() {
        _settle?.cancel();
        if (playing) {
          _resting.value = false;
        } else {
          _settle = Timer(_settleAfter, () => _resting.value = true);
        }
      });
    });
  }

  @override
  void dispose() {
    _stop();
    _settle?.cancel();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) => AnimatedScale(
      scale: _resting.value ? 0.92 : 1,
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : NfMotion.slow,
      curve: NfMotion.spring,
      child: widget.child,
    ),
  );
}

/// The play and pause glyphs turning into each other.
class PlayPauseGlyph extends StatelessWidget {
  const PlayPauseGlyph({
    super.key,
    required this.playing,
    required this.size,
    required this.color,
  });
  final bool playing;
  final double size;
  final Color color;

  @override
  Widget build(BuildContext context) => AnimatedSwitcher(
    duration: MediaQuery.disableAnimationsOf(context)
        ? Duration.zero
        : NfMotion.base,
    switchInCurve: NfMotion.spring,
    switchOutCurve: NfMotion.easeOut,
    transitionBuilder: (child, animation) => ScaleTransition(
      scale: Tween(begin: 0.6, end: 1.0).animate(animation),
      child: FadeTransition(opacity: animation, child: child),
    ),
    child: Icon(
      playing ? PhosphorIconsFill.pause : PhosphorIconsFill.play,
      key: ValueKey(playing),
      size: size,
      color: color,
    ),
  );
}

/// Now playing's backdrop: the art's tint washing down from the top into
/// the dark, easing to the next track's.
class ArtWash extends StatefulWidget {
  const ArtWash({super.key, required this.url});
  final String? url;

  @override
  State<ArtWash> createState() => _ArtWashState();
}

class _ArtWashState extends State<ArtWash> {
  final _color = signal(NfColors.ambient);

  @override
  void initState() {
    super.initState();
    _sample();
  }

  @override
  void didUpdateWidget(ArtWash old) {
    super.didUpdateWidget(old);
    if (old.url != widget.url) _sample();
  }

  Future<void> _sample() async {
    final url = widget.url;
    final color = url == null
        ? null
        : await ambientColor(getIt<TokenStore>().absolute(url));
    if (!mounted || widget.url != url) return;
    _color.value = color ?? NfColors.ambient;
  }

  @override
  Widget build(BuildContext context) => IgnorePointer(
    child: SignalBuilder(
      builder: (context) => TweenAnimationBuilder<Color?>(
        tween: ColorTween(end: _color.value),
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : const Duration(milliseconds: 1200),
        curve: NfMotion.easeOut,
        builder: (context, color, _) {
          final tint = color ?? NfColors.ambient;
          return DecoratedBox(
            decoration: BoxDecoration(
              gradient: LinearGradient(
                begin: Alignment.topCenter,
                end: Alignment.bottomCenter,
                stops: const [0, 0.45, 1],
                colors: [
                  Color.lerp(NfColors.bg, tint, 0.42)!.withValues(alpha: 0.7),
                  Color.lerp(NfColors.bg, tint, 0.16)!.withValues(alpha: 0.82),
                  NfColors.bg.withValues(alpha: 0.94),
                ],
              ),
            ),
          );
        },
      ),
    ),
  );
}

/// Whether [workId] is what's playing: the queue's source, the track, its
/// album, or one of its artists.
bool playingFrom(MusicService music, String workId) => playsFrom(
  queue: music.queue.value,
  track: music.currentTrack.value,
  workId: workId,
);

bool playsFrom({
  required PlayQueueState? queue,
  required MusicTrack? track,
  required String workId,
}) {
  if (queue == null || workId.isEmpty) return false;
  if (queue.source.id == workId) return true;
  if (track == null) return false;
  return track.id == workId ||
      track.albumId == workId ||
      track.artists.any((artist) => artist.id == workId);
}

/// The playing bars in a card's corner while what it stands for plays.
class PlayingMark extends StatelessWidget {
  const PlayingMark({super.key, required this.workId, this.circle = false});
  final String workId;

  /// On round art the mark sits lower, inside the curve.
  final bool circle;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final music = getIt<MusicService>();
      final here = playingFrom(music, workId);
      return IgnorePointer(
        child: AnimatedOpacity(
          opacity: here ? 1 : 0,
          duration: MediaQuery.disableAnimationsOf(context)
              ? Duration.zero
              : NfMotion.base,
          child: Align(
            alignment: circle ? const Alignment(0, 0.82) : Alignment.bottomLeft,
            child: Padding(
              padding: EdgeInsets.all(circle ? 0 : 8),
              child: Container(
                width: 28,
                height: 28,
                decoration: const BoxDecoration(
                  color: NfColors.bgOverlay,
                  shape: BoxShape.circle,
                ),
                alignment: Alignment.center,
                child: here
                    ? PlayingGlyph(playing: music.playing.value, size: 13)
                    : null,
              ),
            ),
          ),
        ),
      );
    },
  );
}

/// A card's shape while music loads: square art over two lines.
class MusicCardSkeleton extends StatelessWidget {
  const MusicCardSkeleton({super.key, this.circle = false});
  final bool circle;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: circle
        ? CrossAxisAlignment.center
        : CrossAxisAlignment.start,
    children: [
      AspectRatio(
        aspectRatio: 1,
        child: NfSkeleton(radius: circle ? NfRadii.pill : NfRadii.m),
      ),
      const SizedBox(height: 10),
      const FractionallySizedBox(
        widthFactor: 0.8,
        child: NfSkeleton(height: 12, radius: NfRadii.xs),
      ),
      const SizedBox(height: 6),
      const FractionallySizedBox(
        widthFactor: 0.5,
        child: NfSkeleton(height: 10, radius: NfRadii.xs),
      ),
    ],
  );
}

/// A rail of cards still loading, under its heading's place.
class MusicRailSkeleton extends StatelessWidget {
  const MusicRailSkeleton({super.key, this.cardWidth = 150, this.inset = 16});
  final double cardWidth;
  final double inset;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Padding(
        padding: EdgeInsets.fromLTRB(inset, 24, inset, 12),
        child: const NfSkeleton(width: 140, height: 16, radius: NfRadii.xs),
      ),
      SizedBox(
        height: cardWidth + 52,
        child: ListView.separated(
          scrollDirection: Axis.horizontal,
          physics: const NeverScrollableScrollPhysics(),
          padding: EdgeInsets.symmetric(horizontal: inset),
          itemCount: 8,
          separatorBuilder: (_, _) => const SizedBox(width: 14),
          itemBuilder: (_, _) =>
              SizedBox(width: cardWidth, child: const MusicCardSkeleton()),
        ),
      ),
    ],
  );
}

/// A grid of cards still loading, as many as fill a screen.
class MusicGridSkeleton extends StatelessWidget {
  const MusicGridSkeleton({super.key, this.circle = false, this.count = 12});
  final bool circle;
  final int count;

  @override
  Widget build(BuildContext context) => GridView.builder(
    shrinkWrap: true,
    physics: const NeverScrollableScrollPhysics(),
    gridDelegate: musicGrid(MediaQuery.sizeOf(context).width),
    itemCount: count,
    itemBuilder: (_, _) => MusicCardSkeleton(circle: circle),
  );
}

/// Track rows still loading: a number or cover, a title and a line, a
/// length.
class TrackRowsSkeleton extends StatelessWidget {
  const TrackRowsSkeleton({super.key, this.count = 8, this.art = false});
  final int count;
  final bool art;

  @override
  Widget build(BuildContext context) => Column(
    children: [
      for (var i = 0; i < count; i++)
        Padding(
          padding: const EdgeInsets.symmetric(vertical: 9, horizontal: 4),
          child: Row(
            children: [
              if (art)
                const NfSkeleton(width: 44, height: 44, radius: NfRadii.xs)
              else
                const SizedBox(
                  width: 30,
                  child: Center(
                    child: NfSkeleton(width: 14, height: 12, radius: 3),
                  ),
                ),
              const SizedBox(width: 12),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    FractionallySizedBox(
                      // Titles vary, so the rows don't read as a barcode.
                      widthFactor: const [0.62, 0.45, 0.7, 0.52][i % 4],
                      child: const NfSkeleton(height: 12, radius: NfRadii.xs),
                    ),
                    const SizedBox(height: 7),
                    FractionallySizedBox(
                      widthFactor: const [0.3, 0.38, 0.26, 0.34][i % 4],
                      child: const NfSkeleton(height: 10, radius: NfRadii.xs),
                    ),
                  ],
                ),
              ),
              const SizedBox(width: 12),
              const NfSkeleton(width: 32, height: 10, radius: NfRadii.xs),
            ],
          ),
        ),
    ],
  );
}

/// An album's or artist's page still loading, laid out as it will be: an
/// album's art and words beside its tracks once there's room, an artist's
/// round portrait centred over them.
class MusicPageSkeleton extends StatelessWidget {
  const MusicPageSkeleton({super.key, this.artist = false});
  final bool artist;

  /// Where an album page puts its tracks beside its head.
  static const _sideBySide = 860.0;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final top = MediaQuery.paddingOf(context).top + kToolbarHeight;
    final head = Column(
      crossAxisAlignment: artist
          ? CrossAxisAlignment.center
          : CrossAxisAlignment.start,
      children: [
        if (artist)
          // An artist's portrait is a circle: half its side.
          const NfSkeleton(width: 180, height: 180, radius: 90)
        else
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 360),
            child: const AspectRatio(
              aspectRatio: 1,
              child: NfSkeleton(radius: NfRadii.l),
            ),
          ),
        const SizedBox(height: 18),
        const NfSkeleton(width: 220, height: 22, radius: NfRadii.xs),
        const SizedBox(height: 10),
        const NfSkeleton(width: 150, height: 14, radius: NfRadii.xs),
        const SizedBox(height: 18),
        const Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            NfSkeleton(width: 96, height: 40, radius: NfRadii.pill),
            SizedBox(width: 10),
            NfSkeleton(width: 96, height: 40, radius: NfRadii.pill),
          ],
        ),
      ],
    );
    return LayoutBuilder(
      builder: (context, constraints) {
        if (!artist && constraints.maxWidth >= _sideBySide) {
          return Padding(
            padding: EdgeInsets.fromLTRB(gutter, top, gutter, 32),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Expanded(flex: 38, child: head),
                SizedBox(width: gutter),
                const Expanded(flex: 62, child: TrackRowsSkeleton(count: 10)),
              ],
            ),
          );
        }
        return SingleChildScrollView(
          physics: const NeverScrollableScrollPhysics(),
          padding: EdgeInsets.fromLTRB(gutter, top, gutter, 32),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              head,
              const SizedBox(height: 18),
              TrackRowsSkeleton(count: artist ? 5 : 10, art: artist),
            ],
          ),
        );
      },
    );
  }
}

/// Lyrics still loading: lines of a verse.
class LyricsSkeleton extends StatelessWidget {
  const LyricsSkeleton({super.key});

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(24, 24, 24, 0),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        for (final width in const [0.7, 0.55, 0.8, 0.45, 0.0, 0.6, 0.75, 0.5])
          Padding(
            padding: const EdgeInsets.only(bottom: 16),
            child: FractionallySizedBox(
              widthFactor: width == 0 ? 0.01 : width,
              child: width == 0
                  ? const SizedBox(height: 6)
                  : const NfSkeleton(height: 18, radius: NfRadii.xs),
            ),
          ),
      ],
    ),
  );
}
