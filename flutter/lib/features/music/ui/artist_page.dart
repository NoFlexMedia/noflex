// SPDX-License-Identifier: AGPL-3.0-only
//
// An artist: a circular portrait over the ambient, Play and Shuffle, the
// biography, then top tracks (five, expandable), albums grouped by type (a
// release's editions once), and what else they appear on.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/music_artist_page.data.gql.dart';
import '../../../graphql/queries/__generated__/music_artist_page.req.gql.dart';
import '../../../graphql/queries/__generated__/music_artist_page.var.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../utils/images.dart';
import '../../../widgets/source_credit.dart';
import '../../../widgets/ambient_glow.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_state.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_discovery.dart';
import 'music_menu.dart';
import 'music_widgets.dart';
import 'music_motion.dart';
import 'track_row.dart';

/// How an artist's albums are grouped, in the order they're shown.
const _groups = [
  ('Albums', {GAlbumType.ALBUM, GAlbumType.SOUNDTRACK, GAlbumType.OTHER}),
  ('EPs and singles', {GAlbumType.EP, GAlbumType.SINGLE}),
  ('Live', {GAlbumType.LIVE}),
  ('Compilations', {GAlbumType.COMPILATION, GAlbumType.REMIX}),
];

class ArtistPage extends StatefulWidget {
  const ArtistPage({super.key, required this.artistId, this.seed});
  final String artistId;
  final WorkSummary? seed;

  @override
  State<ArtistPage> createState() => _ArtistPageState();
}

class _ArtistPageState extends State<ArtistPage> {
  late final Query<GMusicArtistPageData, GMusicArtistPageVars> _query = Query(
    getIt<GraphqlService>().client,
    GMusicArtistPageReq((b) => b..vars.id = widget.artistId),
  );
  final _allTop = signal(false);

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
        final node = data?.work;
        final artist = node == null ? widget.seed : WorkSummary.fromCard(node);
        final art = artist == null
            ? null
            : pickImage(artist.images, ArtKind.poster);
        if (artist == null || node == null) {
          return Stack(
            fit: StackFit.expand,
            children: [
              AmbientGlow(url: art),
              if (_query.waiting.value)
                const MusicPageSkeleton(artist: true)
              else
                NfState.error(
                  title: 'Couldn’t open this artist',
                  message: _query.error.value?.toString(),
                  retry: _query.refetch,
                ),
            ],
          );
        }
        final top = [for (final track in node.topTracks) MusicTrack.of(track)];
        // A release's editions show once, the earliest standing for them.
        final groups = editionGroups([
          for (final album in [...?data?.works.nodes]) MusicAlbum.of(album),
        ]);
        final albums = [for (final group in groups) group.album];
        final versions = {
          for (final group in groups)
            group.album.work.id: group.versions.length,
        };
        final appears = [
          for (final album in node.appearsOn) MusicAlbum.of(album),
        ];
        final shownTop = _allTop.value ? top : top.take(5).toList();
        final gutter = context.gutter;
        final music = getIt<MusicService>();
        return Stack(
          fit: StackFit.expand,
          children: [
            AmbientGlow(url: art),
            ListView(
              padding: EdgeInsets.fromLTRB(
                gutter,
                MediaQuery.paddingOf(context).top + kToolbarHeight,
                gutter,
                120,
              ),
              children: [
                Center(child: MusicArt(work: artist, size: 180, circle: true)),
                const SizedBox(height: 16),
                Text(
                  artist.title,
                  textAlign: TextAlign.center,
                  style: NfType.pageTitle,
                ),
                const SizedBox(height: 16),
                Center(
                  child: SignalBuilder(
                    builder: (context) => Wrap(
                      spacing: 10,
                      children: [
                        NfButton(
                          label: 'Play',
                          style: NfButtonStyle.primary,
                          busy: music.preparing.value == artist.id,
                          icon: const Icon(PhosphorIconsFill.play, size: 16),
                          onPressed: () => unawaited(music.playWork(artist)),
                        ),
                        NfButton(
                          label: 'Radio',
                          busy: music.preparing.value == 'radio:${artist.id}',
                          icon: const Icon(
                            PhosphorIconsRegular.radio,
                            size: 16,
                          ),
                          onPressed: () => unawaited(music.startRadio(artist)),
                        ),
                        NfButton(
                          label: 'Shuffle',
                          icon: const Icon(
                            PhosphorIconsRegular.shuffle,
                            size: 16,
                          ),
                          onPressed: () =>
                              unawaited(music.playWork(artist, shuffle: true)),
                        ),
                        DownloadButton(
                          work: artist,
                          label: 'Download discography',
                        ),
                        NfIconButton(
                          icon: PhosphorIconsRegular.dotsThree,
                          label: 'More for ${artist.title}',
                          onPressed: () => unawaited(openMusicMenu(artist)),
                        ),
                      ],
                    ),
                  ),
                ),
                if (node.overview case final text?
                    when text.trim().isNotEmpty) ...[
                  const SizedBox(height: 20),
                  MusicAbout(
                    text: text.trim(),
                    label: 'Biography',
                    centered: true,
                    source: switch (node.overviewSource) {
                      final source? => QuotedSource(
                        name: source.name,
                        url: source.url,
                        license: source.license,
                        licenseUrl: source.licenseUrl,
                      ),
                      null => null,
                    },
                  ),
                ],
                if (top.isNotEmpty) ...[
                  MusicSectionHead(
                    'Top tracks',
                    action: top.length > 5
                        ? (_allTop.value ? 'Fewer' : 'More')
                        : null,
                    onAction: () => _allTop.value = !_allTop.value,
                  ),
                  for (final (index, track) in shownTop.indexed)
                    TrackRow(
                      track: track,
                      showArt: true,
                      leading: '${index + 1}',
                      albumArtist: artist.title,
                      onTap: () => unawaited(
                        music.playSource(
                          worksSource([for (final t in top) t.id]),
                          startWorkId: track.id,
                        ),
                      ),
                    ),
                ],
                for (final (title, types) in _groups)
                  if (albums.where((a) => types.contains(a.type)).toList()
                      case final group when group.isNotEmpty) ...[
                    MusicSectionHead(title),
                    _AlbumGrid(
                      albums: group,
                      showArtist: false,
                      versions: versions,
                    ),
                  ],
                if (appears.isNotEmpty) ...[
                  const MusicSectionHead('Appears on'),
                  _AlbumGrid(albums: appears),
                ],
                SimilarRail(
                  workId: artist.id,
                  title: 'Similar artists',
                  inset: 0,
                ),
              ],
            ),
          ],
        );
      },
    ),
  );
}

class _AlbumGrid extends StatelessWidget {
  const _AlbumGrid({
    required this.albums,
    this.showArtist = true,
    this.versions = const {},
  });
  final List<MusicAlbum> albums;
  final bool showArtist;

  /// How many editions each album stands for, by its id.
  final Map<String, int> versions;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final columns = (constraints.maxWidth / 190).ceil().clamp(2, 8);
      final width = (constraints.maxWidth - (columns - 1) * 14) / columns;
      return Wrap(
        spacing: 14,
        runSpacing: 18,
        children: [
          for (final album in albums)
            SizedBox(
              width: width,
              child: AlbumCard(
                album: album,
                showArtist: showArtist,
                note: switch (versions[album.work.id]) {
                  final count? when count > 1 => '$count versions',
                  _ => null,
                },
              ),
            ),
        ],
      );
    },
  );
}
