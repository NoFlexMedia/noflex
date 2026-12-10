// SPDX-License-Identifier: AGPL-3.0-only
//
// The pieces every music view is built from: square art, the circular
// artist, album and artist cards, and the playing track's equalizer glyph.

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/nav_service.dart';
import '../../../services/watch_state.dart';
import '../../../theme.dart';
import '../../../widgets/source_credit.dart';
import '../../../widgets/artwork.dart';
import '../../../widgets/nf_press.dart';
import '../album_covers.dart';
import '../music_models.dart';
import '../offline/music_offline.dart';
import 'album_page.dart';
import 'artist_page.dart';
import 'music_menu.dart';
import 'music_motion.dart';
import 'offline_music.dart';

/// Album art is square everywhere; an artist is a circle.
class MusicArt extends StatelessWidget {
  const MusicArt({
    super.key,
    required this.work,
    this.size,
    this.radius = NfRadii.s,
    this.circle = false,
  });

  final WorkSummary work;
  final double? size;
  final double radius;
  final bool circle;

  @override
  Widget build(BuildContext context) {
    // With the server away, art comes from what's downloaded.
    final local = _localArt(work);
    if (local != null) {
      return OfflineArt(
        trackId: local,
        size: size,
        radius: radius,
        circle: circle,
      );
    }
    // A track's art is its album's, once that's read.
    if (work.kind == 'TRACK' &&
        work.images.isEmpty &&
        getIt.isRegistered<AlbumCovers>()) {
      return SignalBuilder(
        builder: (context) => _art(getIt<AlbumCovers>().coverOf(work)),
      );
    }
    return _art(work);
  }

  Widget _art(WorkSummary shown) {
    final art = AspectRatio(
      aspectRatio: 1,
      child: circle
          ? ClipOval(child: Artwork(work: shown, radius: 0))
          : Artwork(work: shown, radius: radius),
    );
    return size == null ? art : SizedBox.square(dimension: size, child: art);
  }
}

/// The downloaded track whose cover stands for [work] while the server is
/// away.
String? _localArt(WorkSummary work) {
  if (!getIt.isRegistered<MusicOffline>()) return null;
  final offline = getIt<MusicOffline>();
  if (offline.online.peek()) return null;
  final id = work.kind == 'TRACK' ? work.id : offline.covers.peek()[work.id];
  return id != null && offlineArtPath(id) != null ? id : null;
}

void openAlbum(String id, {WorkSummary? seed}) =>
    unawaited(getIt<NavService>().push(AlbumPage(albumId: id, seed: seed)));

void openArtist(String id, {WorkSummary? seed}) =>
    unawaited(getIt<NavService>().push(ArtistPage(artistId: id, seed: seed)));

/// A music title's page: an album's, an artist's, or a track's album.
void openMusicWork(WorkSummary work) {
  if (work.kind == 'ARTIST') return openArtist(work.id, seed: work);
  if (work.kind == 'TRACK') {
    final album = work.parentId;
    if (album != null) openAlbum(album);
    return;
  }
  openAlbum(work.id, seed: work);
}

/// A square cover over its title and a line beneath, pressing in as it's
/// touched; a long press or right click opens its menu.
class MusicCard extends StatelessWidget {
  const MusicCard({
    super.key,
    required this.work,
    required this.title,
    this.subtitle,
    this.circle = false,
    required this.onTap,
    this.onMenu,
    this.art,
    this.playing = true,
  });

  final WorkSummary work;

  /// Whether the playing bars show while [work] plays; a mix's covers
  /// aren't what it plays.
  final bool playing;

  /// Drawn in place of [work]'s own art: a mix's covers, a file on the
  /// device.
  final Widget? art;
  final String title;
  final String? subtitle;
  final bool circle;
  final VoidCallback onTap;
  final VoidCallback? onMenu;

  @override
  Widget build(BuildContext context) => NfPressable(
    builder: (context, onPress) => GestureDetector(
      onSecondaryTap: onMenu,
      child: InkWell(
        onTap: onTap,
        onLongPress: onMenu,
        onHighlightChanged: onPress,
        borderRadius: BorderRadius.circular(NfRadii.m),
        hoverColor: Colors.transparent,
        child: Column(
          crossAxisAlignment: circle
              ? CrossAxisAlignment.center
              : CrossAxisAlignment.start,
          children: [
            Stack(
              children: [
                art ?? MusicArt(work: work, circle: circle, radius: NfRadii.m),
                if (playing)
                  Positioned.fill(
                    child: PlayingMark(workId: work.id, circle: circle),
                  ),
              ],
            ),
            const SizedBox(height: 8),
            Text(
              title,
              maxLines: 1,
              overflow: TextOverflow.ellipsis,
              textAlign: circle ? TextAlign.center : TextAlign.start,
              style: nfText(13.5, weight: 600),
            ),
            if (subtitle != null && subtitle!.isNotEmpty)
              Text(
                subtitle!,
                maxLines: 1,
                overflow: TextOverflow.ellipsis,
                textAlign: circle ? TextAlign.center : TextAlign.start,
                style: NfType.caption,
              ),
          ],
        ),
      ),
    ),
  );
}

String albumLine(MusicAlbum album, {bool artist = true}) => [
  if (artist && album.artistCredit.isNotEmpty) album.artistCredit,
  ?albumTypeLabel(album.type),
  if (album.year != null) '${album.year}',
].join(' · ');

class AlbumCard extends StatelessWidget {
  const AlbumCard({
    super.key,
    required this.album,
    this.showArtist = true,
    this.note,
  });
  final MusicAlbum album;
  final bool showArtist;

  /// A fact ending its line, like "3 versions".
  final String? note;

  @override
  Widget build(BuildContext context) => MusicCard(
    work: album.work,
    title: album.work.title,
    subtitle: [
      albumLine(album, artist: showArtist),
      ?note,
    ].where((part) => part.isNotEmpty).join(' · '),
    onTap: () => openAlbum(album.work.id, seed: album.work),
    onMenu: () => unawaited(openMusicMenu(album.work)),
  );
}

class ArtistCard extends StatelessWidget {
  const ArtistCard({super.key, required this.artist});
  final WorkSummary artist;

  @override
  Widget build(BuildContext context) => MusicCard(
    work: artist,
    title: artist.title,
    circle: true,
    onTap: () => openArtist(artist.id, seed: artist),
    onMenu: () => unawaited(openMusicMenu(artist)),
  );
}

/// Cards in a grid that holds more of them as the window widens.
SliverGridDelegate musicGrid(double width) =>
    const SliverGridDelegateWithMaxCrossAxisExtent(
      maxCrossAxisExtent: 190,
      mainAxisSpacing: 18,
      crossAxisSpacing: 14,
      childAspectRatio: 0.74,
    );

/// A horizontal row of cards under a heading.
class MusicRail extends StatelessWidget {
  const MusicRail({
    super.key,
    required this.title,
    required this.children,
    this.cardWidth = 150,
    this.inset,
  });

  final String title;
  final List<Widget> children;
  final double cardWidth;

  /// Its sides' padding; the window's gutter unless a page already has it.
  final double? inset;

  @override
  Widget build(BuildContext context) {
    final gutter = inset ?? context.gutter;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 22, gutter, 10),
          child: Text(title, style: nfText(18, weight: 650)),
        ),
        SizedBox(
          height: cardWidth + 52,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            padding: EdgeInsets.symmetric(horizontal: gutter),
            itemCount: children.length,
            separatorBuilder: (_, _) => const SizedBox(width: 14),
            itemBuilder: (context, index) =>
                SizedBox(width: cardWidth, child: children[index]),
          ),
        ),
      ],
    );
  }
}

/// Three bars that dance while the track plays and rest when it's paused,
/// standing in for a playing track's number.
class PlayingGlyph extends StatefulWidget {
  const PlayingGlyph({
    super.key,
    required this.playing,
    this.size = 14,
    this.color = NfColors.accent,
  });

  final bool playing;
  final double size;
  final Color color;

  @override
  State<PlayingGlyph> createState() => _PlayingGlyphState();
}

class _PlayingGlyphState extends State<PlayingGlyph>
    with SingleTickerProviderStateMixin {
  late final _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1400),
  );

  void _follow() {
    final still = MediaQuery.disableAnimationsOf(context);
    if (widget.playing && !still) {
      if (!_controller.isAnimating) unawaited(_controller.repeat());
    } else {
      _controller.stop();
    }
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    _follow();
  }

  @override
  void didUpdateWidget(PlayingGlyph old) {
    super.didUpdateWidget(old);
    _follow();
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Semantics(
    label: widget.playing ? 'Playing' : 'Paused',
    child: SizedBox.square(
      dimension: widget.size,
      child: AnimatedBuilder(
        animation: _controller,
        builder: (context, _) => CustomPaint(
          painter: _BarsPainter(
            _controller.value,
            widget.color,
            moving: widget.playing,
          ),
        ),
      ),
    ),
  );
}

class _BarsPainter extends CustomPainter {
  _BarsPainter(this.t, this.color, {required this.moving});
  final double t;
  final Color color;
  final bool moving;

  @override
  void paint(Canvas canvas, Size size) {
    final paint = Paint()..color = color;
    final width = size.width / 5;
    for (var i = 0; i < 3; i++) {
      final phase = t * 2 * math.pi + i * 2.1;
      final level = moving ? 0.35 + 0.65 * (0.5 + 0.5 * math.sin(phase)) : 0.3;
      final height = size.height * level;
      canvas.drawRRect(
        RRect.fromRectAndRadius(
          Rect.fromLTWH(i * width * 2, size.height - height, width, height),
          Radius.circular(width / 2),
        ),
        paint,
      );
    }
  }

  @override
  bool shouldRepaint(_BarsPainter old) =>
      old.t != t || old.moving != moving || old.color != color;
}

/// A heading over a list, with a quiet action beside it.
class MusicSectionHead extends StatelessWidget {
  const MusicSectionHead(this.title, {super.key, this.action, this.onAction});
  final String title;
  final String? action;
  final VoidCallback? onAction;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(0, 22, 0, 8),
    child: Row(
      children: [
        Expanded(child: Text(title, style: nfText(17, weight: 650))),
        if (action != null)
          TextButton(
            onPressed: onAction,
            child: Text(
              action!,
              style: nfText(13, weight: 600, color: NfColors.text2),
            ),
          ),
      ],
    ),
  );
}

/// What a music grid shows with nothing in it.
class MusicEmpty extends StatelessWidget {
  const MusicEmpty(this.message, {super.key});
  final String message;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 48, horizontal: 24),
    child: Column(
      children: [
        const Icon(
          PhosphorIconsRegular.musicNotes,
          size: 34,
          color: NfColors.text3,
        ),
        const SizedBox(height: 10),
        Text(message, textAlign: TextAlign.center, style: NfType.small),
      ],
    ),
  );
}

/// An artist's biography or an album's description: three lines, and More
/// when there's more than that, which opens the rest in place.
class MusicAbout extends StatefulWidget {
  const MusicAbout({
    super.key,
    required this.text,
    required this.label,
    this.centered = false,
    this.source,
  });
  final String text;

  /// Where the text is quoted from, credited under it.
  final QuotedSource? source;

  /// Under a centred head (an artist's), the column centres with it.
  final bool centered;

  /// What the text is, for a screen reader ("Biography").
  final String label;

  @override
  State<MusicAbout> createState() => _MusicAboutState();
}

class _MusicAboutState extends State<MusicAbout> {
  final _open = signal(false);

  @override
  Widget build(BuildContext context) {
    final style = NfType.bodyMuted;
    return Semantics(
      label: widget.label,
      container: true,
      child: Align(
        alignment: widget.centered
            ? Alignment.topCenter
            : AlignmentDirectional.topStart,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 720),
          child: LayoutBuilder(
            builder: (context, constraints) {
              // Measured clamped, so a short text never offers More.
              final painter = TextPainter(
                text: TextSpan(text: widget.text, style: style),
                maxLines: 3,
                textDirection: Directionality.of(context),
                textScaler: MediaQuery.textScalerOf(context),
              )..layout(maxWidth: constraints.maxWidth);
              final overflows = painter.didExceedMaxLines;
              painter.dispose();
              return SignalBuilder(
                builder: (context) {
                  final open = _open.value;
                  return Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      AnimatedSize(
                        duration: MediaQuery.disableAnimationsOf(context)
                            ? Duration.zero
                            : NfMotion.base,
                        curve: NfMotion.easeOut,
                        alignment: Alignment.topCenter,
                        child: Text(
                          widget.text,
                          maxLines: open ? null : 3,
                          overflow: open
                              ? TextOverflow.visible
                              : TextOverflow.ellipsis,
                          style: style,
                        ),
                      ),
                      if (overflows || open)
                        TextButton(
                          onPressed: () => _open.value = !open,
                          style: TextButton.styleFrom(
                            foregroundColor: NfColors.text,
                            padding: const EdgeInsets.symmetric(vertical: 4),
                            minimumSize: const Size(0, 32),
                            tapTargetSize: MaterialTapTargetSize.shrinkWrap,
                          ),
                          child: Text(
                            open ? 'Less' : 'More',
                            style: nfText(14, weight: 650),
                          ),
                        ),
                      if (widget.source case final source?)
                        Padding(
                          padding: EdgeInsets.only(
                            top: overflows || open ? 2 : 8,
                          ),
                          child: SourceCredit(source: source),
                        ),
                    ],
                  );
                },
              );
            },
          ),
        ),
      ),
    );
  }
}

/// Five stars to rate [work] with: a tap rates it, a tap on the star it's
/// rated at clears it.
class MusicStars extends StatelessWidget {
  const MusicStars({super.key, required this.work, this.size = 18});
  final WorkSummary work;
  final double size;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final rating = getIt<WatchStateService>().of(work).rating;
      final filled = rating == null ? 0 : (rating / 2).round().clamp(0, 5);
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          for (var n = 1; n <= 5; n++)
            Tooltip(
              message: n == filled
                  ? 'Clear rating'
                  : 'Rate $n ${n == 1 ? 'star' : 'stars'}',
              child: InkResponse(
                radius: size,
                onTap: () => unawaited(setStars(work, n == filled ? 0 : n)),
                child: Padding(
                  padding: const EdgeInsets.all(4),
                  child: Icon(
                    n <= filled
                        ? PhosphorIconsFill.star
                        : PhosphorIconsRegular.star,
                    size: size,
                    color: n <= filled ? NfColors.accent : NfColors.text3,
                  ),
                ),
              ),
            ),
        ],
      );
    },
  );
}
