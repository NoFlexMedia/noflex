// SPDX-License-Identifier: AGPL-3.0-only
//
// An album: its art over the art-tinted ambient, title, artist, year, type
// and format, Play and Shuffle, its description, then its tracks by disc.
// Wide windows put the art and words in a pane beside the tracks.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/queries/__generated__/music_album_page.data.gql.dart';
import '../../../graphql/queries/__generated__/music_album_page.req.gql.dart';
import '../../../graphql/queries/__generated__/music_album_page.var.gql.dart';
import '../../../graphql/queries/__generated__/track_editions.req.gql.dart';
import '../../../graphql/queries/__generated__/track_media.req.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../utils/format.dart';
import '../../../utils/images.dart';
import '../../../widgets/source_credit.dart';
import '../../../widgets/ambient_glow.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_state.dart';
import '../music_format.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_browse.dart';
import 'music_discovery.dart';
import 'music_menu.dart';
import 'music_widgets.dart';
import 'music_motion.dart';
import 'track_row.dart';

/// Wider than this, the album's head sits beside its tracks.
const _paneWidth = 860.0;

class AlbumPage extends StatefulWidget {
  const AlbumPage({super.key, required this.albumId, this.seed});
  final String albumId;
  final WorkSummary? seed;

  @override
  State<AlbumPage> createState() => _AlbumPageState();
}

class _AlbumPageState extends State<AlbumPage> {
  late final Query<GMusicAlbumPageData, GMusicAlbumPageVars> _query = Query(
    getIt<GraphqlService>().client,
    GMusicAlbumPageReq((b) => b..vars.id = widget.albumId),
  );

  /// The first track's file, as a badge.
  final _badge = signal<String?>(null);
  var _badgeAsked = false;

  Future<void> _readBadge(String trackId) async {
    _badgeAsked = true;
    try {
      final graphql = getIt<GraphqlService>();
      final editions = await graphql.run(
        GTrackEditionsReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.id = trackId,
        ),
      );
      final edition = editions.editions.firstOrNull;
      if (edition == null) return;
      final media = await graphql.run(
        GTrackMediaReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.edition = edition.id,
        ),
      );
      final file = media.mediaFiles.firstOrNull;
      if (mounted && file != null) {
        _badge.value = badgeFromProbe(file.probe.value);
      }
    } on Exception {
      // The page reads fine without it.
    }
  }

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    extendBodyBehindAppBar: true,
    appBar: AppBar(
      backgroundColor: Colors.transparent,
      surfaceTintColor: Colors.transparent,
      foregroundColor: NfColors.text,
    ),
    body: SignalBuilder(
      builder: (context) {
        final data = _query.data.value;
        final work = data?.work;
        final album = work == null ? null : MusicAlbum.of(work);
        final seed = album?.work ?? widget.seed;
        final tracks = [
          for (final node in [...?data?.works.nodes]) MusicTrack.of(node),
        ];
        if (!_badgeAsked && tracks.isNotEmpty) {
          unawaited(_readBadge(tracks.first.id));
        }
        final art = seed == null
            ? null
            : pickImage(seed.images, ArtKind.poster);
        final Widget body;
        if (album == null) {
          body = _query.waiting.value
              ? const MusicPageSkeleton()
              : NfState.error(
                  title: 'Couldn’t open this album',
                  message: _query.error.value?.toString(),
                  retry: _query.refetch,
                );
        } else {
          body = _Layout(
            album: album,
            tracks: tracks,
            genres: [
              for (final tag in [...?work?.tags]) tag.display,
            ],
            label: work?.musicAlbum?.label,
            editions: [
              for (final node in [...?work?.musicAlbum?.otherEditions])
                MusicAlbum.of(node),
            ],
            badge: _badge.value,
            overview: work?.overview,
            source: switch (work?.overviewSource) {
              final source? => QuotedSource(
                name: source.name,
                url: source.url,
                license: source.license,
                licenseUrl: source.licenseUrl,
              ),
              null => null,
            },
          );
        }
        return Stack(
          fit: StackFit.expand,
          children: [
            AmbientGlow(url: art),
            body,
          ],
        );
      },
    ),
  );
}

class _Layout extends StatelessWidget {
  const _Layout({
    required this.album,
    required this.tracks,
    required this.genres,
    this.label,
    this.badge,
    this.overview,
    this.source,
    this.editions = const [],
  });

  final MusicAlbum album;
  final List<MusicTrack> tracks;
  final List<String> genres;
  final String? label;
  final String? badge;
  final String? overview;
  final QuotedSource? source;
  final List<MusicAlbum> editions;

  @override
  Widget build(BuildContext context) {
    final top = MediaQuery.paddingOf(context).top + kToolbarHeight;
    final gutter = context.gutter;
    final head = _Head(
      album: album,
      tracks: tracks,
      badge: badge,
      overview: overview,
      source: source,
    );
    final list = _Tracks(
      album: album,
      tracks: tracks,
      label: label,
      genres: genres,
      editions: editions,
    );
    return LayoutBuilder(
      builder: (context, constraints) {
        if (constraints.maxWidth >= _paneWidth) {
          return AdaptivePanes(
            minWidth: _paneWidth,
            primaryFraction: 0.38,
            splitOnFlatFold: false,
            primary: SingleChildScrollView(
              padding: EdgeInsets.fromLTRB(gutter, top, gutter / 2, 32),
              child: head,
            ),
            secondary: SingleChildScrollView(
              padding: EdgeInsets.fromLTRB(gutter / 2, top, gutter, 120),
              child: list,
            ),
          );
        }
        return SingleChildScrollView(
          padding: EdgeInsets.fromLTRB(gutter, top, gutter, 120),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [head, const SizedBox(height: 18), list],
          ),
        );
      },
    );
  }
}

class _Head extends StatelessWidget {
  const _Head({
    required this.album,
    required this.tracks,
    this.badge,
    this.overview,
    this.source,
  });
  final MusicAlbum album;
  final List<MusicTrack> tracks;
  final String? badge;
  final String? overview;
  final QuotedSource? source;

  @override
  Widget build(BuildContext context) {
    final work = album.work;
    final type = albumTypeLabel(album.type);
    final totalMs = tracks.fold<int>(0, (sum, track) => sum + track.durationMs);
    final music = getIt<MusicService>();
    final artistId = work.parentId;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 360),
          child: MusicArt(work: work, radius: NfRadii.l),
        ),
        const SizedBox(height: 20),
        Text(work.title, style: NfType.pageTitle),
        const SizedBox(height: 6),
        if (album.artistCredit.isNotEmpty)
          InkWell(
            onTap: artistId == null ? null : () => openArtist(artistId),
            borderRadius: BorderRadius.circular(NfRadii.xs),
            child: Text(
              album.artistCredit,
              style: nfText(16, weight: 600, color: NfColors.text),
            ),
          ),
        const SizedBox(height: 6),
        Wrap(
          spacing: 8,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            Text(
              [
                if (album.year != null) '${album.year}',
                ?type,
                if (tracks.isNotEmpty)
                  '${tracks.length} ${tracks.length == 1 ? 'track' : 'tracks'}',
                if (totalMs > 0) runtime(totalMs),
              ].join(' · '),
              style: NfType.small,
            ),
            if (badge != null)
              NfChip(
                badge!,
                shape: NfChipShape.square,
                look: NfChipLook.outline,
              ),
          ],
        ),
        const SizedBox(height: 18),
        SignalBuilder(
          builder: (context) {
            final busy = music.preparing.value == work.id;
            return Wrap(
              spacing: 10,
              runSpacing: 10,
              children: [
                NfButton(
                  label: 'Play',
                  style: NfButtonStyle.primary,
                  busy: busy,
                  icon: const Icon(PhosphorIconsFill.play, size: 16),
                  onPressed: () => unawaited(music.playWork(work)),
                ),
                NfButton(
                  label: 'Shuffle',
                  icon: const Icon(PhosphorIconsRegular.shuffle, size: 16),
                  onPressed: () =>
                      unawaited(music.playWork(work, shuffle: true)),
                ),
                DownloadButton(work: work),
                NfIconButton(
                  icon: PhosphorIconsRegular.dotsThree,
                  label: 'More for ${work.title}',
                  onPressed: () => unawaited(openMusicMenu(work)),
                ),
              ],
            );
          },
        ),
        if (overview case final text? when text.trim().isNotEmpty) ...[
          const SizedBox(height: 18),
          MusicAbout(
            text: text.trim(),
            label: 'About this album',
            source: source,
          ),
        ],
      ],
    );
  }
}

class _Tracks extends StatelessWidget {
  const _Tracks({
    required this.album,
    required this.tracks,
    required this.genres,
    this.label,
    this.editions = const [],
  });

  final MusicAlbum album;
  final List<MusicTrack> tracks;
  final List<String> genres;
  final String? label;
  final List<MusicAlbum> editions;

  @override
  Widget build(BuildContext context) {
    final discs = <int, List<MusicTrack>>{};
    for (final track in tracks) {
      (discs[track.disc ?? 1] ??= []).add(track);
    }
    final several = discs.length > 1;
    final music = getIt<MusicService>();
    void play(MusicTrack track) => unawaited(
      music.playSource(albumSource(album.work.id), startWorkId: track.id),
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        for (final entry in discs.entries) ...[
          if (several)
            Padding(
              padding: const EdgeInsets.fromLTRB(4, 16, 4, 6),
              child: Text('Disc ${entry.key}', style: NfType.eyebrow),
            ),
          for (final track in entry.value)
            TrackRow(
              track: track,
              albumArtist: album.artistCredit,
              onTap: () => play(track),
            ),
        ],
        if (tracks.isEmpty) const MusicEmpty('No tracks on this album yet.'),
        if (label != null || genres.isNotEmpty) ...[
          const SizedBox(height: 18),
          Wrap(
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              if (label case final label?)
                InkWell(
                  onTap: () => openBrowseValue(BrowseKey.label, label),
                  borderRadius: BorderRadius.circular(NfRadii.xs),
                  child: Text(label, style: NfType.caption),
                ),
              if (genres.isNotEmpty)
                Text(
                  [if (label != null) '', ...genres].join(' · '),
                  style: NfType.caption,
                ),
            ],
          ),
        ],
        if (editions.isNotEmpty)
          MusicRail(
            title: 'Other versions',
            inset: 0,
            children: [
              for (final edition in editions) AlbumCard(album: edition),
            ],
          ),
        SimilarRail(workId: album.work.id, title: 'More like this', inset: 0),
      ],
    );
  }
}
