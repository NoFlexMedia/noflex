// SPDX-License-Identifier: AGPL-3.0-only
//
// A title's page. One column on a phone; two panes once there's room, split on a
// foldable's hinge so neither runs across it.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/smart_marks_for_work.data.gql.dart';
import '../../layout/window.dart';
import '../../models/media_probe.dart';
import '../../models/work.dart';
import '../../services/nav_service.dart';
import '../../services/watch_state.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../utils/images.dart';
import '../../widgets/ambient_glow.dart';
import '../../widgets/artwork.dart';
import '../../widgets/ends_at.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/person_photo.dart';
import '../../widgets/poster_flight.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import 'attributions.dart';
import '../music/music_models.dart';
import '../music/ui/music_widgets.dart';
import '../books/book_page.dart';
import '../books/books.dart';
import '../downloads/download_models.dart';
import '../connect/connect_picker.dart';
import '../downloads/downloads_service.dart';
import '../downloads/series_download_sheet.dart';
import '../player/decoder_probe.dart';
import '../player/decoders.dart';
import '../player/playback_service.dart';
import '../player/player_screen.dart';
import 'manage_sheet.dart';
import 'work_actions.dart';
import 'work_menu.dart';
import 'work_detail_controller.dart';
import '../discover/person_screen.dart';
import '../discover/requests.dart';
import '../discover/title_screen.dart';

class WorkDetailScreen extends StatefulWidget {
  const WorkDetailScreen({
    super.key,
    required this.workId,
    this.server,
    this.seed,
    this.flight,
  });

  final String workId;
  final ServerRef? server;
  final WorkSummary? seed;
  final PosterFlight? flight;

  @override
  State<WorkDetailScreen> createState() => _WorkDetailScreenState();
}

class _WorkDetailScreenState extends State<WorkDetailScreen> {
  late final _controller = WorkDetailController(
    workId: widget.workId,
    server: widget.server,
    seed: widget.seed,
    flight: widget.flight,
  );

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    extendBodyBehindAppBar: true,
    appBar: AppBar(
      backgroundColor: Colors.transparent,
      surfaceTintColor: Colors.transparent,
      foregroundColor: NfColors.text,
      actions: [_MoreMenu(controller: _controller)],
    ),
    body: Stack(
      fit: StackFit.expand,
      children: [
        SignalBuilder(
          builder: (_) {
            final work = _controller.work.value;
            return AmbientGlow(
              url: work == null
                  ? null
                  : pickImage(work.images, ArtKind.backdrop),
            );
          },
        ),
        SignalBuilder(
          builder: (context) {
            final work = _controller.work.value;
            final failure = _controller.query.error.value;
            if (work == null) {
              if (_controller.query.waiting.value) {
                return const _DetailSkeleton();
              }
              return failure != null
                  ? NfState.error(
                      title: 'Couldn’t open this title',
                      message: failure.toString(),
                      retry: _controller.query.refetch,
                    )
                  : const NfState(
                      icon: PhosphorIconsRegular.magnifyingGlass,
                      title: 'This title isn’t here',
                      message: 'It may have been removed, or you don’t have access to its library.',
                    );
            }
            if (isBookKind(work.kind)) {
              return BookPage(controller: _controller, work: work);
            }
            // Reached by id alone (a search hit, a link): music's own page
            // takes the place of this one.
            if (isMusicKind(work.kind)) {
              WidgetsBinding.instance.addPostFrameCallback((_) {
                if (!context.mounted) return;
                Navigator.of(context).pop();
                openMusicWork(work);
              });
              return const SizedBox.shrink();
            }
            return _Layout(controller: _controller, work: work);
          },
        ),
      ],
    ),
  );
}

/// A title's page while it loads with nothing to go on, laid out as the page
/// will be at this width: the poster, then the words and buttons beside or
/// under it.
class _DetailSkeleton extends StatelessWidget {
  const _DetailSkeleton();

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final top = MediaQuery.paddingOf(context).top;
      final gutter = context.gutter;
      const words = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          NfSkeleton(width: 70, height: 11, radius: NfRadii.xs),
          SizedBox(height: 10),
          NfSkeleton(width: 300, height: 34, radius: NfRadii.s),
          SizedBox(height: 14),
          NfSkeleton(width: 190, height: 14, radius: NfRadii.xs),
          SizedBox(height: 18),
          NfSkeleton(height: 14, radius: NfRadii.xs),
          SizedBox(height: 9),
          NfSkeleton(height: 14, radius: NfRadii.xs),
          SizedBox(height: 9),
          FractionallySizedBox(
            widthFactor: 0.6,
            child: NfSkeleton(height: 14, radius: NfRadii.xs),
          ),
          SizedBox(height: 22),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              NfSkeleton(width: 120, height: 50, radius: NfRadii.pill),
              NfSkeleton(width: 44, height: 44, radius: NfRadii.pill),
              NfSkeleton(width: 44, height: 44, radius: NfRadii.pill),
            ],
          ),
        ],
      );
      // As `_Layout` decides; an open book's panes start like a phone's page.
      if (constraints.maxWidth < 760 || (context.fold?.isVertical ?? false)) {
        return SingleChildScrollView(
          physics: const NeverScrollableScrollPhysics(),
          padding: EdgeInsets.fromLTRB(gutter, top + 64, gutter, 0),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              const SizedBox(
                width: 150,
                child: AspectRatio(
                  aspectRatio: 2 / 3,
                  child: NfSkeleton(radius: NfRadii.l),
                ),
              ),
              const SizedBox(height: 18),
              ConstrainedBox(
                constraints: const BoxConstraints(maxWidth: 520),
                child: words,
              ),
            ],
          ),
        );
      }
      final width = constraints.maxWidth;
      return Padding(
        padding: EdgeInsets.fromLTRB(gutter, top + 72, gutter, 0),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              width: (width * 0.2).clamp(180.0, 290.0),
              child: const AspectRatio(
                aspectRatio: 2 / 3,
                child: NfSkeleton(radius: NfRadii.l),
              ),
            ),
            SizedBox(width: (width * 0.04).clamp(24.0, 56.0)),
            Expanded(
              child: Align(
                alignment: Alignment.topLeft,
                child: ConstrainedBox(
                  constraints: const BoxConstraints(maxWidth: 640),
                  child: words,
                ),
              ),
            ),
          ],
        ),
      );
    },
  );
}

class _Layout extends StatelessWidget {
  const _Layout({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    return LayoutBuilder(
      builder: (context, constraints) {
        if (constraints.maxWidth < 760) {
          return ListView(
            padding: EdgeInsets.zero,
            children: [
              _Summary(controller: controller, work: work),
              _Body(controller: controller, work: work),
              const SizedBox(height: 40),
            ],
          );
        }
        // A poster beside the text would put the hinge through the text, so an
        // open book keeps one pane to each side of it.
        if (context.fold?.isVertical ?? false) {
          final pad = MediaQuery.paddingOf(context).top + 56;
          return AdaptivePanes(
            primaryFraction: 0.42,
            primary: ListView(
              padding: const EdgeInsets.only(bottom: 32),
              children: [_Summary(controller: controller, work: work)],
            ),
            secondary: ListView(
              padding: EdgeInsets.only(top: pad, bottom: 40),
              children: [_Body(controller: controller, work: work)],
            ),
          );
        }
        return _Wide(
          controller: controller,
          work: work,
          width: constraints.maxWidth,
          height: constraints.maxHeight,
        );
      },
    );
  }
}

/// The poster beside the text under a banner across the whole window, with the
/// rest of the title below, as on the web.
class _Wide extends StatelessWidget {
  const _Wide({
    required this.controller,
    required this.work,
    required this.width,
    required this.height,
  });

  final WorkDetailController controller;
  final WorkSummary work;
  final double width;
  final double height;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final posterWidth = (width * 0.2).clamp(180.0, 290.0);
    final gap = (width * 0.04).clamp(24.0, 56.0);
    final bannerHeight = (height * 0.78).clamp(0.0, 820.0);
    return SingleChildScrollView(
      child: Stack(
        // A short page mustn't cut off the banner's fade.
        clipBehavior: Clip.none,
        children: [
          Positioned(
            top: 0,
            left: 0,
            right: 0,
            height: bannerHeight,
            child: _Banner(work: work),
          ),
          Padding(
            padding: EdgeInsets.fromLTRB(
              gutter,
              MediaQuery.paddingOf(context).top + 72,
              gutter,
              40,
            ),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                _Crumbs(controller: controller),
                Row(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    SizedBox(
                      width: posterWidth,
                      child: _Poster(work: work, flight: controller.flight),
                    ),
                    SizedBox(width: gap),
                    Expanded(
                      child: Align(
                        alignment: Alignment.topLeft,
                        child: ConstrainedBox(
                          constraints: const BoxConstraints(maxWidth: 860),
                          child: _Info(
                            controller: controller,
                            work: work,
                            withVersions: true,
                          ),
                        ),
                      ),
                    ),
                  ],
                ),
                _Body(
                  controller: controller,
                  work: work,
                  inset: false,
                  withVersions: false,
                ),
              ],
            ),
          ),
        ],
      ),
    );
  }
}

class _Banner extends StatelessWidget {
  const _Banner({required this.work});
  final WorkSummary work;

  @override
  Widget build(BuildContext context) => ShaderMask(
    shaderCallback: (rect) => const LinearGradient(
      begin: Alignment.topCenter,
      end: Alignment.bottomCenter,
      stops: [0, 0.3, 1],
      colors: [Colors.white, Colors.white, Colors.transparent],
    ).createShader(rect),
    blendMode: BlendMode.dstIn,
    child: Stack(
      fit: StackFit.expand,
      children: [
        Opacity(
          opacity: 0.55,
          child: Artwork(work: work, kind: ArtKind.backdrop, radius: 0),
        ),
        DecoratedBox(
          decoration: BoxDecoration(
            gradient: LinearGradient(
              stops: const [0, 0.45, 1],
              colors: [
                NfColors.bg.withValues(alpha: 0.92),
                NfColors.bg.withValues(alpha: 0.5),
                NfColors.bg.withValues(alpha: 0.2),
              ],
            ),
          ),
        ),
      ],
    ),
  );
}

/// An episode's picture is a wide frame from it; anything else has a poster.
class _Poster extends StatelessWidget {
  const _Poster({required this.work, required this.flight});
  final WorkSummary work;
  final PosterFlight? flight;

  @override
  Widget build(BuildContext context) => AspectRatio(
    aspectRatio: work.isEpisode ? 16 / 9 : 2 / 3,
    child: PosterHero(
      tag: flight?.tag,
      work: work,
      kind: work.isEpisode ? ArtKind.thumb : ArtKind.poster,
      radius: NfRadii.l,
      previewWidth: flight?.width,
    ),
  );
}

class _Summary extends StatelessWidget {
  const _Summary({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final topInset = MediaQuery.paddingOf(context).top;
    return Stack(
      children: [
        SizedBox(
          height: 300 + topInset,
          width: double.infinity,
          child: ShaderMask(
            shaderCallback: (rect) => const LinearGradient(
              begin: Alignment.topCenter,
              end: Alignment.bottomCenter,
              colors: [Color(0x99FFFFFF), Colors.transparent],
            ).createShader(rect),
            blendMode: BlendMode.dstIn,
            child: Artwork(work: work, kind: ArtKind.backdrop, radius: 0),
          ),
        ),
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, topInset + 64, gutter, 0),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SizedBox(
                width: work.isEpisode ? 240 : 150,
                child: _Poster(work: work, flight: controller.flight),
              ),
              const SizedBox(height: 18),
              _Crumbs(controller: controller),
              _Info(controller: controller, work: work),
            ],
          ),
        ),
      ],
    );
  }
}

class _Info extends StatelessWidget {
  const _Info({
    required this.controller,
    required this.work,
    this.withVersions = false,
  });

  final WorkDetailController controller;
  final WorkSummary work;
  final bool withVersions;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      _Eyebrow(controller: controller, work: work),
      const SizedBox(height: 6),
      if (pickImage(work.images, ArtKind.logo) != null)
        SizedBox(
          height: 76,
          width: 300,
          child: Artwork(
            work: work,
            kind: ArtKind.logo,
            fit: BoxFit.contain,
            radius: 0,
          ),
        )
      else
        Text(work.title, style: NfType.display),
      const SizedBox(height: 10),
      _Meta(controller: controller, work: work),
      _Overview(controller: controller),
      const SizedBox(height: 16),
      _Actions(controller: controller, work: work),
      const SizedBox(height: 16),
      _Tracks(controller: controller),
      if (withVersions) _Versions(controller: controller),
    ],
  );
}

class _Eyebrow extends SignalWidget {
  const _Eyebrow({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final unconfirmed =
        controller.query.data.value?.work?.metadataStatus ==
            GMetadataStatus.UNCONFIRMED &&
        work.indexing == null;
    return Text.rich(
      TextSpan(
        text: titleCase(work.kind).toUpperCase(),
        children: [
          if (unconfirmed)
            TextSpan(
              text: ' · UNCONFIRMED MATCH',
              style: NfType.eyebrow.copyWith(color: NfColors.warning),
            ),
        ],
      ),
      style: NfType.eyebrow,
    );
  }
}

class _Crumbs extends SignalWidget {
  const _Crumbs({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final crumbs = controller.crumbs.value;
    if (crumbs.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.only(bottom: 8),
      child: Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        spacing: 4,
        children: [
          for (final crumb in crumbs) ...[
            InkWell(
              onTap: () => getIt<NavService>().push(
                WorkDetailScreen(
                  workId: crumb.id,
                  server: controller.server,
                  seed: crumb,
                ),
              ),
              child: Text(
                crumb.title,
                style: nfText(13.5, weight: 550, color: NfColors.text2),
              ),
            ),
            const Icon(
              PhosphorIconsRegular.caretRight,
              size: 13,
              color: NfColors.text3,
            ),
          ],
        ],
      ),
    );
  }
}

class _Meta extends SignalWidget {
  const _Meta({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final detail = controller.query.data.value?.work;
    final runtimeMs = controller.edition.value?.runtimeMs ?? work.runtimeMs;
    final tags = detail?.tags.toList() ?? const [];
    final parental = tags
        .where((tag) => tag.namespace == 'parental')
        .firstOrNull
        ?.display;
    final genres = tags
        .where((tag) => tag.namespace == 'genre')
        .map((tag) => tag.display)
        .toList();
    final version = controller.version.value;
    final parts = [
      if (work.subtitle != work.year?.toString()) work.subtitle,
      work.year?.toString() ?? '',
      runtime(runtimeMs),
    ].where((part) => part.isNotEmpty).toList();
    // A film or an episode with a file plays on from where the viewer left
    // it; what it ends at counts from there.
    final watch = getIt<WatchStateService>().of(work);
    final playable =
        (work.kind == GWorkKind.MOVIE.name || work.isEpisode) &&
        controller.edition.value != null;
    final remainingMs = playable && runtimeMs != null
        ? runtimeMs - (watch.played ? 0 : watch.positionMs ?? 0)
        : null;
    final use24Hour = MediaQuery.alwaysUse24HourFormatOf(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Wrap(
          spacing: 12,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            if (work.communityRating != null)
              Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  const Icon(
                    PhosphorIconsFill.star,
                    size: 14,
                    color: NfColors.warning,
                  ),
                  const SizedBox(width: 4),
                  Text(
                    work.communityRating!.toStringAsFixed(1),
                    style: nfText(14, weight: 600, color: NfColors.warning),
                  ),
                ],
              ),
            if (parts.isNotEmpty)
              ClockBuilder(
                every: const Duration(seconds: 30),
                builder: (context, now) => Text(
                  [
                    ...parts,
                    endsAt(remainingMs, now, use24Hour: use24Hour),
                  ].where((part) => part.isNotEmpty).join(' · '),
                  style: nfText(14, weight: 550, color: NfColors.text2),
                ),
              ),
            if (parental != null)
              NfChip(
                parental,
                shape: NfChipShape.square,
                look: NfChipLook.outline,
              ),
          ],
        ),
        if (genres.isNotEmpty) ...[
          const SizedBox(height: 6),
          Text(genres.join(' · '), style: nfText(13.5, color: NfColors.text3)),
        ],
        if (!work.isContainer && version != null) ...[
          const SizedBox(height: 10),
          Wrap(
            spacing: 6,
            runSpacing: 6,
            children: [
              for (final badge in version.probe.techBadges(
                controller.chosenAudio.value,
              ))
                NfChip(
                  badge,
                  shape: NfChipShape.square,
                  look: NfChipLook.outline,
                ),
            ],
          ),
        ],
      ],
    );
  }
}

class _Overview extends SignalWidget {
  const _Overview({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final detail = controller.query.data.value?.work;
    final overview = detail?.overview;
    final tagline = detail?.tagline;
    final expanded = controller.overviewExpanded.value;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (tagline != null && tagline.isNotEmpty) ...[
          const SizedBox(height: 12),
          Text(
            tagline,
            style: nfText(
              15.5,
              color: NfColors.text2,
              fontStyle: FontStyle.italic,
            ),
          ),
        ],
        if (overview != null && overview.isNotEmpty) ...[
          const SizedBox(height: 10),
          InkWell(
            onTap: () => controller.overviewExpanded.value = !expanded,
            child: AnimatedSize(
              duration: NfMotion.base,
              alignment: Alignment.topCenter,
              child: Text(
                overview,
                maxLines: expanded ? null : 4,
                overflow: expanded
                    ? TextOverflow.visible
                    : TextOverflow.ellipsis,
                style: NfType.bodyMuted,
              ),
            ),
          ),
        ],
      ],
    );
  }
}

class _Actions extends SignalWidget {
  const _Actions({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final playback = getIt<PlaybackService>();
    final watch = getIt<WatchStateService>().of(work);
    final up = controller.upNext.value;
    final seriesDownloads = seriesDownloadLabel(
      work,
      downloadsAllowed: controller.downloadsAllowed.value,
    );
    final isContainer = work.isContainer;
    final resumeMs = !watch.played ? watch.positionMs ?? 0 : 0;
    final length = controller.edition.value?.runtimeMs ?? work.runtimeMs ?? 0;
    final progress = length > 0 && resumeMs > 0
        ? (resumeMs / length).clamp(0.0, 1.0)
        : 0.0;
    return Wrap(
      spacing: 10,
      runSpacing: 10,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        if (up != null)
          NfButton(
            label:
                '${up.rewatch
                    ? 'Watch again'
                    : up.resume
                    ? 'Resume'
                    : 'Play'}'
                '${up.work.subtitle.isNotEmpty ? ' ${up.work.subtitle}' : ''}',
            icon: const Icon(PhosphorIconsFill.play),
            style: NfButtonStyle.light,
            size: NfButtonSize.large,
            busy: playback.preparing.value == up.work.id,
            onPressed: () => playback.playWork(up.work),
          ),
        if (!isContainer)
          Column(
            mainAxisSize: MainAxisSize.min,
            children: [
              NfButton(
                label: resumeMs > 30000
                    ? 'Resume from ${timecode(resumeMs)}'
                    : 'Play',
                icon: const Icon(PhosphorIconsFill.play),
                style: NfButtonStyle.light,
                size: NfButtonSize.large,
                busy: playback.preparing.value == work.id,
                onPressed: controller.version.value == null && !_hasOffline
                    ? null
                    : () => controller.play(),
              ),
              if (progress > 0)
                Padding(
                  padding: const EdgeInsets.only(top: 6),
                  child: SizedBox(
                    width: 130,
                    child: NfProgressBar(value: progress, height: 3),
                  ),
                ),
            ],
          ),
        if (seriesDownloads != null)
          NfButton(
            label: seriesDownloads,
            icon: const Icon(PhosphorIconsRegular.downloadSimple),
            style: NfButtonStyle.glass,
            size: NfButtonSize.large,
            onPressed: () => openSeriesDownloadsFor(work),
          ),
        if (!isContainer && resumeMs > 30000)
          NfIconButton.glass(
            icon: PhosphorIconsRegular.clockCounterClockwise,
            label: 'Play from the beginning',
            onPressed: () => controller.play(fromStart: true),
          ),
        if (!isContainer) const ConnectButton(),
        NfIconButton.glass(
          icon: watch.favorite
              ? PhosphorIconsFill.heart
              : PhosphorIconsRegular.heart,
          label: watch.favorite ? 'Remove from favorites' : 'Add to favorites',
          color: watch.favorite ? NfColors.heart : NfColors.text,
          onPressed: controller.toggleFavorite,
        ),
        NfIconButton.glass(
          icon: watch.played
              ? PhosphorIconsFill.checkCircle
              : PhosphorIconsRegular.check,
          label: watch.played ? 'Mark unwatched' : 'Mark watched',
          color: watch.played ? NfColors.accent : NfColors.text,
          onPressed: controller.togglePlayed,
        ),
        if (watchable(work)) _WatchlistButton(work: work),
        if (!isContainer && (controller.downloadsAllowed.value || _isOnDevice))
          _DownloadButton(controller: controller, work: work),
      ],
    );
  }

  bool get _hasOffline =>
      getIt<DownloadsService>().completedFor(work.id) != null;

  bool get _isOnDevice =>
      getIt<DownloadsService>().itemsFor(work.id).isNotEmpty;
}

class _WatchlistButton extends SignalWidget {
  const _WatchlistButton({required this.work});
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final requests = getIt<RequestsService>()..ensureWatchlist();
    final saved = requests.workSaved(work);
    return NfIconButton.glass(
      icon: saved
          ? PhosphorIconsFill.bookmarkSimple
          : PhosphorIconsRegular.bookmarkSimple,
      label: saved ? 'Remove from watchlist' : 'Add to watchlist',
      color: saved ? NfColors.accent : NfColors.text,
      onPressed: () => unawaited(requests.toggleWork(work)),
    );
  }
}

class _DownloadButton extends SignalWidget {
  const _DownloadButton({required this.controller, required this.work});

  final WorkDetailController controller;
  final WorkSummary work;

  Future<void> _start() async {
    final version = controller.version.value;
    final edition = controller.edition.value;
    if (version == null || edition == null) return;
    await downloadVersion(work, version, editionId: edition.id);
  }

  @override
  Widget build(BuildContext context) {
    final items = getIt<DownloadsService>().itemsFor(work.id);
    final item = items.isEmpty ? null : items.first;
    if (item == null) {
      return NfIconButton.glass(
        icon: PhosphorIconsRegular.downloadSimple,
        label: 'Download',
        onPressed: controller.version.value == null ? null : _start,
      );
    }
    if (item.isFinished && item.origin == OfflineOrigin.subscription) {
      return NfIconButton.glass(
        icon: PhosphorIconsRegular.downloadSimple,
        label: 'Automatic download options',
        onPressed: () => openSeriesDownloadItemMenu(item),
      );
    }
    if (item.isFinished) {
      return NfIconButton.glass(
        icon: PhosphorIconsFill.checkCircle,
        color: NfColors.success,
        label: 'Downloaded. Tap to remove.',
        onPressed: () async {
          final confirmed = await confirmAction(
            title: 'Remove this download?',
            message: 'It’ll need downloading again to watch offline.',
            confirmLabel: 'Remove',
            danger: true,
          );
          if (confirmed) await getIt<DownloadsService>().remove(item);
        },
      );
    }
    return SizedBox.square(
      dimension: 50,
      child: Stack(
        alignment: Alignment.center,
        children: [
          CircularProgressIndicator(
            value: item.status == OfflineStatus.downloading
                ? item.progress
                : null,
            strokeWidth: 2.5,
            color: NfColors.accent,
            backgroundColor: NfColors.surface3,
          ),
          const Icon(
            PhosphorIconsRegular.downloadSimple,
            size: 18,
            color: NfColors.text2,
          ),
        ],
      ),
    );
  }
}

class _Tracks extends SignalWidget {
  const _Tracks({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    if (controller.isContainer.value) return const SizedBox.shrink();
    final audio = controller.audioStreams.value;
    final subtitles = controller.subtitleTracks.value;
    if (audio.length < 2 && subtitles.isEmpty) return const SizedBox.shrink();
    final chosenSubtitle = controller.subtitleChoice.value;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        if (audio.length > 1)
          NfChip(
            _audioLabel(controller.chosenAudio.value),
            icon: PhosphorIconsRegular.speakerHigh,
            onTap: () async {
              final choice = await pickOption<int>(
                title: 'Audio',
                selected: controller.audioChoice.value,
                options: [
                  for (final stream in audio)
                    NfOption(
                      stream.index,
                      _audioLabel(stream),
                      detail: stream.format,
                    ),
                ],
              );
              if (choice != null) controller.audioChoice.value = choice;
            },
            size: NfChipSize.regular,
          ),
        if (subtitles.isNotEmpty)
          NfChip(
            chosenSubtitle == null
                ? 'No subtitles'
                : subtitles
                          .where((t) => t.index == chosenSubtitle)
                          .firstOrNull
                          ?.label ??
                      'Subtitles',
            icon: PhosphorIconsRegular.closedCaptioning,
            onTap: () async {
              const off = -1;
              final choice = await pickOption<int>(
                title: 'Subtitles',
                selected: chosenSubtitle ?? off,
                options: [
                  const NfOption(off, 'Off'),
                  for (final track in subtitles)
                    NfOption(
                      track.index,
                      track.label,
                      detail: track.forced ? 'Forced' : null,
                    ),
                ],
              );
              if (choice != null) {
                controller.subtitleChoice.value = choice == off ? null : choice;
              }
            },
            size: NfChipSize.regular,
          ),
      ],
    );
  }

  static String _audioLabel(AudioProbe? stream) {
    if (stream == null) return 'Audio';
    final name = languageName(stream.language);
    return name.isNotEmpty
        ? name
        : (stream.title ?? 'Track ${stream.index + 1}');
  }
}

class _Body extends StatelessWidget {
  const _Body({
    required this.controller,
    required this.work,
    this.inset = true,
    this.withVersions = true,
  });

  final WorkDetailController controller;
  final WorkSummary work;

  /// Whether this brings its own gutters, rather than sitting inside a page's.
  final bool inset;
  final bool withVersions;

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.fromLTRB(
      inset ? context.gutter : 0,
      12,
      inset ? context.gutter : 0,
      0,
    ),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (withVersions) _Versions(controller: controller),
        if (work.isContainer) _Children(controller: controller),
        _Missing(controller: controller, work: work),
        _Credits(controller: controller),
        _Collection(controller: controller),
        _Ratings(controller: controller, work: work),
        if (!work.isContainer) _TechSpecs(controller: controller),
        _Attributions(controller: controller),
      ],
    ),
  );
}

/// Editions and versions, each marked with how this device would decode it.
class _Versions extends SignalWidget {
  const _Versions({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    if (controller.isContainer.value) return const SizedBox.shrink();
    final editions = controller.editions.value;
    final versions = controller.versions.value;
    final multiPart = controller.multiPart.value;
    final profile = getIt<DecoderProbeService>().profile.value;
    if (editions.length < 2 && versions.length < 2) {
      final failure = controller.query.error.value;
      if (editions.isEmpty &&
          !controller.query.loading.value &&
          failure == null) {
        return Padding(
          padding: const EdgeInsets.only(top: 14),
          child: Text(
            'No playable files are attached to this title yet.',
            style: NfType.small,
          ),
        );
      }
      return const SizedBox.shrink();
    }
    return Padding(
      padding: const EdgeInsets.only(top: 14),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (editions.length > 1) ...[
            Text('EDITION', style: NfType.eyebrow),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final edition in editions)
                  NfChip(
                    edition.name,
                    detail: runtime(edition.runtimeMs).isEmpty
                        ? null
                        : runtime(edition.runtimeMs),
                    selected: controller.edition.value?.id == edition.id,
                    onTap: () => controller.chooseEdition(edition.id),
                    size: NfChipSize.regular,
                  ),
              ],
            ),
            const SizedBox(height: 16),
          ],
          if (versions.length > 1) ...[
            Text(multiPart ? 'PART' : 'VERSION', style: NfType.eyebrow),
            const SizedBox(height: 8),
            Wrap(
              spacing: 8,
              runSpacing: 8,
              children: [
                for (final version in versions)
                  NfChip(
                    [
                      if (multiPart) 'Part ${version.partIndex + 1}',
                      version.label ?? version.fileName,
                    ].join(' · '),
                    detail: bytes(version.sizeBytes),
                    selected: controller.version.value?.id == version.id,
                    leading: _tierIcon(version, profile),
                    onTap: () => controller.chooseVersion(version.id),
                    size: NfChipSize.regular,
                  ),
              ],
            ),
          ],
        ],
      ),
    );
  }

  static Widget? _tierIcon(MediaVersion version, DecoderProfile? profile) {
    final video = version.probe.video;
    if (video == null || profile == null) return null;
    return profile.tierOf(video) == DecodeTier.hardware
        ? const Tooltip(
            message: 'Plays in hardware on this device',
            child: Icon(PhosphorIconsFill.lightning),
          )
        : null;
  }
}

class _Children extends SignalWidget {
  const _Children({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final seasons = controller.seasons.value;
    final episodes = controller.episodes.value;
    final selected = controller.selectedSeason.value;
    return Padding(
      padding: const EdgeInsets.only(top: 18),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (seasons.length > 1) ...[
            SizedBox(
              height: 38,
              child: Rollout(
                child: ListView(
                  scrollDirection: Axis.horizontal,
                  children: [
                    for (final (index, season) in seasons.indexed)
                      RolloutItem(
                        index: index,
                        child: Padding(
                          padding: const EdgeInsets.only(right: 8),
                          child: NfChip(
                            season.title,
                            selected: selected?.id == season.id,
                            onTap: () => controller.chooseSeason(season),
                            size: NfChipSize.regular,
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
            const SizedBox(height: 12),
          ] else if (selected != null) ...[
            NfSectionHead(selected.title),
            const SizedBox(height: 10),
          ],
          if (selected != null &&
              episodes.isNotEmpty &&
              !controller.loadingEpisodes.value) ...[
            Align(
              alignment: Alignment.centerRight,
              child: _MarkSeason(controller: controller),
            ),
            const SizedBox(height: 4),
          ],
          if (controller.loadingEpisodes.value)
            const _EpisodeSkeletons()
          else
            // Another season rolls out afresh.
            Rollout(
              key: ValueKey(selected?.id),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  for (final (index, episode) in episodes.indexed)
                    RolloutItem(
                      index: index,
                      child: _EpisodeRow(work: episode),
                    ),
                ],
              ),
            ),
        ],
      ),
    );
  }
}

class _MarkSeason extends SignalWidget {
  const _MarkSeason({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final watched = controller.seasonWatched();
    return NfButton(
      label: watched ? 'Mark season unwatched' : 'Mark season watched',
      style: NfButtonStyle.ghost,
      size: NfButtonSize.small,
      busy: controller.markingSeason.value,
      icon: Icon(
        watched ? PhosphorIconsFill.checkCircle : PhosphorIconsRegular.check,
        color: watched ? NfColors.accent : null,
      ),
      onPressed: controller.toggleSeasonPlayed,
    );
  }
}

double _episodeThumbWidth(BuildContext context) {
  final windowWidth = MediaQuery.sizeOf(context).width;
  return windowWidth < 760 ? 132.0 : (windowWidth * 0.18).clamp(150.0, 240.0);
}

/// Episodes while a season loads, row for row as they'll be drawn.
class _EpisodeSkeletons extends StatelessWidget {
  const _EpisodeSkeletons();

  @override
  Widget build(BuildContext context) {
    final thumbWidth = _episodeThumbWidth(context);
    return Column(
      children: [
        for (var i = 0; i < 4; i++)
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 8),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SizedBox(
                  width: thumbWidth,
                  child: const AspectRatio(
                    aspectRatio: 16 / 9,
                    child: NfSkeleton(radius: NfRadii.s),
                  ),
                ),
                const SizedBox(width: 12),
                const Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      SizedBox(height: 2),
                      FractionallySizedBox(
                        widthFactor: 0.55,
                        child: NfSkeleton(height: 14, radius: NfRadii.xs),
                      ),
                      SizedBox(height: 8),
                      NfSkeleton(width: 48, height: 11, radius: NfRadii.xs),
                      SizedBox(height: 10),
                      NfSkeleton(height: 11, radius: NfRadii.xs),
                      SizedBox(height: 6),
                      FractionallySizedBox(
                        widthFactor: 0.7,
                        child: NfSkeleton(height: 11, radius: NfRadii.xs),
                      ),
                    ],
                  ),
                ),
              ],
            ),
          ),
      ],
    );
  }
}

class _EpisodeRow extends SignalWidget {
  const _EpisodeRow({required this.work});
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final playback = getIt<PlaybackService>();
    final data = getIt<WatchStateService>().of(work);
    final downloads = getIt<DownloadsService>().itemsFor(work.id);
    final position = data.positionMs ?? 0;
    final length = work.runtimeMs ?? 0;
    final progress = !data.played && position > 0 && length > 0
        ? (position / length).clamp(0.0, 1.0)
        : null;
    final isPlayable = !work.isContainer;
    final thumbWidth = _episodeThumbWidth(context);
    return InkWell(
      borderRadius: BorderRadius.circular(NfRadii.m),
      onTap: () => isPlayable
          ? playback.playWork(work)
          : getIt<NavService>().push(
              WorkDetailScreen(
                workId: work.id,
                server: work.server,
                seed: work,
              ),
            ),
      onLongPress: () => openWorkMenu(work),
      onSecondaryTap: () => openWorkMenu(work),
      child: Padding(
        padding: const EdgeInsets.symmetric(vertical: 8),
        child: Row(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            SizedBox(
              width: thumbWidth,
              child: AspectRatio(
                aspectRatio: 16 / 9,
                child: Stack(
                  fit: StackFit.expand,
                  children: [
                    Artwork(work: work, kind: ArtKind.thumb, radius: NfRadii.s),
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
                    if (progress != null)
                      Positioned(
                        left: 6,
                        right: 6,
                        bottom: 6,
                        child: NfProgressBar(value: progress, height: 3),
                      ),
                    if (playback.preparing.value == work.id)
                      const Center(
                        child: SizedBox.square(
                          dimension: 22,
                          child: CircularProgressIndicator(
                            strokeWidth: 2.5,
                            color: NfColors.text,
                          ),
                        ),
                      ),
                  ],
                ),
              ),
            ),
            const SizedBox(width: 12),
            Expanded(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Text(
                    work.indexNumber != null
                        ? '${work.indexNumber}. ${work.title}'
                        : work.title,
                    maxLines: 2,
                    overflow: TextOverflow.ellipsis,
                    style: nfText(14.5, weight: 600),
                  ),
                  if (runtime(work.runtimeMs).isNotEmpty) ...[
                    const SizedBox(height: 2),
                    Text(runtime(work.runtimeMs), style: NfType.caption),
                  ],
                  if (work.overview != null && work.overview!.isNotEmpty) ...[
                    const SizedBox(height: 4),
                    Text(
                      work.overview!,
                      maxLines: 2,
                      overflow: TextOverflow.ellipsis,
                      style: NfType.small,
                    ),
                  ],
                ],
              ),
            ),
            if (downloads.any((item) => item.isFinished))
              const Padding(
                padding: EdgeInsets.only(left: 8, top: 2),
                child: Icon(
                  PhosphorIconsFill.checkCircle,
                  size: 16,
                  color: NfColors.success,
                ),
              ),
            // In sight on touch too: a long press is there, but nothing says so.
            Transform.translate(
              offset: const Offset(6, -8),
              child: NfIconButton(
                icon: PhosphorIconsBold.dotsThreeVertical,
                label: 'More actions',
                size: 40,
                iconSize: 18,
                color: NfColors.text2,
                onPressed: () => openWorkMenu(work),
              ),
            ),
          ],
        ),
      ),
    );
  }
}

class _Attributions extends SignalWidget {
  const _Attributions({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) => WorkAttributions(
    credits:
        controller.query.data.value?.work?.attributions.toList() ?? const [],
    server: controller.server?.origin,
  );
}

/// Each source's rating on its own scale, as the web's title page shows them,
/// and the parental rating beside them.
class _Ratings extends SignalWidget {
  const _Ratings({required this.controller, required this.work});
  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final detail = controller.query.data.value?.work;
    final ratings = detail?.ratings.toList() ?? const [];
    final parental = detail?.tags
        .where((tag) => tag.namespace == 'parental')
        .firstOrNull
        ?.display;
    final rating = work.communityRating;
    if (ratings.isEmpty && rating == null && parental == null) {
      return const SizedBox.shrink();
    }
    return Padding(
      padding: const EdgeInsets.only(top: 26),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const NfSectionHead('Ratings'),
          const SizedBox(height: 10),
          Wrap(
            spacing: 12,
            runSpacing: 12,
            children: [
              for (final rating in ratings)
                _Score(
                  value: rating.display,
                  outOf: rating.outOf,
                  meter: rating.normalized / 10,
                  label: [
                    rating.name,
                    if (rating.votes case final votes? when votes > 0)
                      '${compactCount(votes)} votes',
                  ].join(' · '),
                ),
              if (ratings.isEmpty && rating != null)
                _Score(
                  value: rating.toStringAsFixed(1),
                  outOf: '/10',
                  meter: rating / 10,
                  label: 'Community score',
                ),
              if (parental != null)
                _Score(value: parental, label: 'Parental rating'),
            ],
          ),
        ],
      ),
    );
  }
}

class _Score extends StatelessWidget {
  const _Score({
    required this.value,
    required this.label,
    this.outOf,
    this.meter,
  });

  final String value;
  final String? outOf;
  final String label;

  /// How full the bar under the value is, 0 to 1; no bar without one.
  final double? meter;

  @override
  Widget build(BuildContext context) {
    final meter = this.meter;
    return Container(
      constraints: const BoxConstraints(minWidth: 150),
      padding: const EdgeInsets.symmetric(horizontal: 18, vertical: 14),
      decoration: BoxDecoration(
        color: NfColors.surface,
        border: Border.all(color: NfColors.line),
        borderRadius: BorderRadius.circular(NfRadii.l),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Semantics(
            label: '$value${outOf ?? ''}',
            excludeSemantics: true,
            child: Text.rich(
              TextSpan(
                text: value,
                style: nfText(26, weight: 700, height: 1.1),
                children: [
                  if (outOf != null)
                    TextSpan(
                      text: outOf,
                      style: nfText(13.5, weight: 550, color: NfColors.text3),
                    ),
                ],
              ),
            ),
          ),
          if (meter != null) ...[
            const SizedBox(height: 6),
            Container(
              width: 112,
              height: 4,
              clipBehavior: Clip.antiAlias,
              alignment: Alignment.centerLeft,
              decoration: BoxDecoration(
                color: NfColors.surface3,
                borderRadius: BorderRadius.circular(NfRadii.pill),
              ),
              child: FractionallySizedBox(
                widthFactor: meter.clamp(0, 1),
                heightFactor: 1,
                child: const ColoredBox(color: NfColors.warning),
              ),
            ),
          ],
          const SizedBox(height: 6),
          Text(label, style: nfText(13, color: NfColors.text3)),
        ],
      ),
    );
  }
}

/// A series' seasons the library lacks some of, to request.
class _Missing extends SignalWidget {
  const _Missing({required this.controller, required this.work});
  final WorkDetailController controller;
  final WorkSummary work;

  @override
  Widget build(BuildContext context) {
    final outside = controller.outside.value;
    if (outside == null || work.kind != 'SERIES') {
      return const SizedBox.shrink();
    }
    return DiscoverSeasons(
      item: Discovered.from(outside.item).alsoKnownBy(work.externalIds),
      seasons: outside.seasons.toList(),
      missing: true,
      inset: false,
    );
  }
}

/// A film's collection, every part marked as in the library or not.
class _Collection extends SignalWidget {
  const _Collection({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final collection = controller.outside.value?.collection;
    if (collection == null) return const SizedBox.shrink();
    return Franchise(
      name: collection.name,
      parts: collection.parts.map(Discovered.from).toList(),
      inset: false,
    );
  }
}

class _Credits extends SignalWidget {
  const _Credits({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final credits =
        controller.query.data.value?.work?.credits.toList() ?? const [];
    if (credits.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.only(top: 26),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          const NfSectionHead('Cast & crew'),
          const SizedBox(height: 10),
          SizedBox(
            height: 128,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              itemCount: credits.length,
              separatorBuilder: (_, _) => const SizedBox(width: 10),
              itemBuilder: (_, index) {
                final credit = credits[index];
                return SizedBox(
                  width: 96,
                  child: InkWell(
                    borderRadius: BorderRadius.circular(NfRadii.m),
                    // A linked server's people aren't this one's tags.
                    onTap: controller.server != null
                        ? null
                        : () => openPerson(
                            tagId: credit.personId,
                            name: credit.name,
                          ),
                    child: Column(
                      children: [
                        PersonPhoto(
                          name: credit.name,
                          url: credit.photo?.url,
                          size: 76,
                          server: controller.server?.origin,
                        ),
                        const SizedBox(height: 8),
                        Text(
                          credit.name,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          textAlign: TextAlign.center,
                          style: nfText(13.5, weight: 600),
                        ),
                        Text(
                          credit.character ?? titleCase(credit.role ?? ''),
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          textAlign: TextAlign.center,
                          style: NfType.caption,
                        ),
                      ],
                    ),
                  ),
                );
              },
            ),
          ),
        ],
      ),
    );
  }
}

class _TechSpecs extends SignalWidget {
  const _TechSpecs({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final edition = controller.edition.value;
    final version = controller.version.value;
    final video = version?.probe.video;
    final profile = getIt<DecoderProbeService>().profile.value;
    final trick = edition?.trickplay;
    final cues = trick?.chapterCues.toList() ?? const [];
    final chapters = edition?.chapters.toList() ?? const [];
    final facts = <(String, String)>[
      if (video != null) ...[
        (
          'Video',
          [
            codecName(video.codec),
            profileName(video.profile),
            levelName(video.codec, video.level),
          ].whereType<String>().where((s) => s.isNotEmpty).join(' · '),
        ),
        (
          'Resolution',
          '${video.width} × ${video.height}${video.frameRate != null ? ' @ ${video.frameRate!.toStringAsFixed(3).replaceFirst(RegExp(r'\.?0+$'), '')} fps' : ''}',
        ),
        (
          'Dynamic range',
          video.dynamicRange.isEmpty ? 'SDR' : video.dynamicRange,
        ),
        if (video.bitDepth != null) ('Bit depth', '${video.bitDepth}-bit'),
        if (profile != null)
          (
            'On this device',
            switch (profile.tierOf(video)) {
              DecodeTier.hardware => 'Plays in hardware',
              DecodeTier.software => 'Plays in software',
              DecodeTier.server => 'The server will convert it',
            },
          ),
      ],
      if (controller.chosenAudio.value != null)
        ('Audio', controller.chosenAudio.value!.format),
      if (version?.container != null)
        ('Container', version!.container!.toUpperCase()),
      if (version != null) ('File size', bytes(version.sizeBytes)),
    ];
    if (facts.isEmpty && cues.isEmpty && chapters.isEmpty) {
      return const SizedBox.shrink();
    }

    Widget chapterAt(int index) {
      if (cues.isNotEmpty) {
        final cue = cues[index];
        return InkWell(
          onTap: () => controller.play(positionMs: cue.positionMs),
          child: SizedBox(
            width: 176,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SpriteThumb(
                  url: cue.sheetUrl,
                  server: controller.server?.origin,
                  x: cue.x,
                  y: cue.y,
                  width: cue.width,
                  height: cue.height,
                  // A cue's frame sits on the trickplay's own
                  // sheets, which scale with it.
                  sheetWidth: trick == null
                      ? null
                      : trick.tileColumns * trick.thumbWidth,
                  sheetHeight: trick == null
                      ? null
                      : trick.tileRows * trick.thumbHeight,
                  displayWidth: 176,
                ),
                const SizedBox(height: 6),
                Text(
                  cue.title ?? 'Chapter ${index + 1}',
                  maxLines: 1,
                  overflow: TextOverflow.ellipsis,
                  style: nfText(13, weight: 600),
                ),
                Text(timecode(cue.positionMs), style: NfType.caption),
              ],
            ),
          ),
        );
      }
      final chapter = chapters[index];
      return NfChip(
        chapter.title ?? 'Chapter ${index + 1}',
        detail: timecode(chapter.positionMs),
        onTap: () => controller.play(positionMs: chapter.positionMs),
        size: NfChipSize.regular,
      );
    }

    return Padding(
      padding: const EdgeInsets.only(top: 26),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (cues.isNotEmpty || chapters.isNotEmpty) ...[
            const NfSectionHead('Chapters'),
            const SizedBox(height: 10),
            SizedBox(
              height: cues.isNotEmpty ? 150 : 56,
              child: Rollout(
                child: ListView.separated(
                  scrollDirection: Axis.horizontal,
                  itemCount: cues.isNotEmpty ? cues.length : chapters.length,
                  separatorBuilder: (_, _) => const SizedBox(width: 12),
                  itemBuilder: (_, index) =>
                      RolloutItem(index: index, child: chapterAt(index)),
                ),
              ),
            ),
            const SizedBox(height: 24),
          ],
          const NfSectionHead('Technical'),
          const SizedBox(height: 10),
          Wrap(
            spacing: 28,
            runSpacing: 14,
            children: [
              for (final (term, value) in facts)
                SizedBox(
                  width: 170,
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(term.toUpperCase(), style: NfType.eyebrow),
                      const SizedBox(height: 3),
                      Text(value, style: nfText(14, weight: 550)),
                    ],
                  ),
                ),
            ],
          ),
        ],
      ),
    );
  }
}

class _MoreMenu extends SignalWidget {
  const _MoreMenu({required this.controller});
  final WorkDetailController controller;

  @override
  Widget build(BuildContext context) {
    final work = controller.work.value;
    if (work == null) return const SizedBox.shrink();
    return IconButton(
      tooltip: 'More actions',
      icon: const Icon(PhosphorIconsBold.dotsThree),
      onPressed: () async {
        const unwatch = 'unwatch';
        const playlist = 'playlist';
        const collection = 'collection';
        const room = 'room';
        const exportMp4 = 'mp4';
        const exportMkv = 'mkv';
        const manage = 'manage';
        const season = 'season';
        const show = 'show';
        const markDevices = 'mark';
        const markHere = 'mark-here';
        const report = 'report';
        // A linked server's rooms are that server's list.
        final linked = controller.server != null;
        final manageable = canManage(work);
        // A book is a file to keep as it is, and nothing to watch together.
        final book = isBookKind(work.kind);
        final exportable =
            !work.isContainer && !book && controller.downloadsAllowed.value;
        final data = await (canMarkForSmartTranscoding(work)
            ? smartMarksFor(work)
            : Future<GSmartMarksForWorkData?>.value());
        final marks = data == null ? null : SmartMarkOptions(data);
        final reportable = await canReportProblem(work);
        final place = placeOf(work);
        // Watched has its own button; a title in progress starts over here.
        final watch = getIt<WatchStateService>().of(work);
        final inProgress = !watch.played && touched(watch);
        final choice = await pickOption<String>(
          title: work.title,
          options: [
            if (inProgress)
              NfOption(
                unwatch,
                markWords(work.kind).undo,
                detail: 'Clears your progress',
                leading: const Icon(
                  PhosphorIconsRegular.arrowCounterClockwise,
                  size: 18,
                ),
              ),
            if (marks != null) ...[
              NfOption(
                markDevices,
                'Mark for smart transcoding',
                detail: marks.stateFor(here: false),
                leading: Icon(
                  marks.markedForDevices
                      ? PhosphorIconsBold.check
                      : PhosphorIconsRegular.sparkle,
                  size: 18,
                ),
              ),
              if (marks.thisDevice != null)
                NfOption(
                  markHere,
                  'Smart transcode for this device',
                  detail: marks.stateFor(here: true),
                  leading: Icon(
                    marks.markedForHere
                        ? PhosphorIconsBold.check
                        : PhosphorIconsRegular.sparkle,
                    size: 18,
                  ),
                ),
            ],
            const NfOption(
              playlist,
              'Add to playlist',
              leading: Icon(PhosphorIconsRegular.cardsThree, size: 18),
            ),
            if (manageable)
              const NfOption(
                collection,
                'Add to collection',
                leading: Icon(PhosphorIconsRegular.books, size: 18),
              ),
            if (!work.isContainer && !linked && !book)
              const NfOption(
                room,
                'Start a watch room',
                leading: Icon(PhosphorIconsRegular.broadcast, size: 18),
              ),
            if (exportable) ...[
              const NfOption(
                exportMp4,
                'Make an offline copy (MP4)',
                leading: Icon(PhosphorIconsRegular.downloadSimple, size: 18),
              ),
              const NfOption(
                exportMkv,
                'Make an offline copy (MKV)',
                leading: Icon(PhosphorIconsRegular.downloadSimple, size: 18),
              ),
            ],
            if (place.season != null)
              const NfOption(
                season,
                'Go to season',
                leading: Icon(PhosphorIconsRegular.listNumbers, size: 18),
              ),
            if (place.show != null)
              const NfOption(
                show,
                'Go to show',
                leading: Icon(PhosphorIconsRegular.television, size: 18),
              ),
            if (reportable)
              const NfOption(
                report,
                'Report a problem',
                leading: Icon(PhosphorIconsRegular.flag, size: 18),
              ),
            if (manageable)
              const NfOption(
                manage,
                'Edit, identify & manage…',
                leading: Icon(PhosphorIconsRegular.pencilSimple, size: 18),
              ),
          ],
        );
        // The breadcrumbs, once read, paint the page before it loads.
        void goTo(String id) => openWorkById(
          id,
          server: controller.server,
          seed: controller.crumbs.value.where((c) => c.id == id).firstOrNull,
        );

        Future<void> makeCopy(GExportFormat format) async {
          final edition = controller.edition.value;
          if (edition == null) return;
          await getIt<DownloadsService>().createExport(
            edition.id,
            server: controller.server,
            format: format,
          );
        }

        switch (choice) {
          case unwatch:
            await controller.markUnwatched();
          case playlist:
            await addToPlaylist(work);
          case collection:
            await addToCollection(work);
          case room:
            final edition = controller.edition.value;
            if (edition != null) await createWatchRoom(edition.id);
          case exportMp4:
            await makeCopy(GExportFormat.MP4);
          case exportMkv:
            await makeCopy(GExportFormat.MKV);
          case manage:
            await openManageSheet(controller);
          case report:
            final edition = controller.edition.value;
            await reportProblem(
              work,
              editionId: work.isContainer ? null : edition?.id,
              editionName: controller.editions.value.length > 1
                  ? edition?.name
                  : null,
              version: work.isContainer ? null : controller.version.value,
            );
          case season:
            goTo(place.season!);
          case show:
            goTo(place.show!);
          case markDevices:
            await toggleSmartMark(
              work,
              device: null,
              marked: marks!.markedForDevices,
              anyDeviceOn: marks.anyDeviceOn,
            );
          case markHere:
            await toggleSmartMark(
              work,
              device: marks!.thisDevice,
              marked: marks.markedForHere,
              anyDeviceOn: true,
            );
        }
      },
    );
  }
}
