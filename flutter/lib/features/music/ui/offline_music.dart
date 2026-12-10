// SPDX-License-Identifier: AGPL-3.0-only
//
// Music on the device, browsed and searched without the server: the
// downloaded albums, artists, playlists and tracks, laid out as Music's
// tabs lay out the library, and a station made from them. It's what Music
// shows while the server can't be reached, and what its Downloaded filter
// shows when it can.

import 'dart:async';
import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/nav_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_field.dart';
import '../../downloads/downloads_service.dart';
import '../music_service.dart';
import '../offline/music_manifest.dart';
import '../offline/music_offline.dart';
import 'music_widgets.dart';
import 'track_row.dart';

enum OfflineTab { albums, artists, playlists, tracks }

const _labels = {
  OfflineTab.albums: 'Albums',
  OfflineTab.artists: 'Artists',
  OfflineTab.playlists: 'Playlists',
  OfflineTab.tracks: 'Tracks',
};

/// The cover of a downloaded track, from the device.
String? offlineArtPath(String trackId) {
  final downloads = getIt<DownloadsService>();
  final item = downloads.completedFor(trackId);
  return item == null ? null : downloads.localPosterPath(item);
}

/// A downloaded track's cover, square; a note where there's none.
class OfflineArt extends StatelessWidget {
  const OfflineArt({
    super.key,
    required this.trackId,
    this.size,
    this.radius = NfRadii.m,
    this.circle = false,
  });

  final String? trackId;
  final double? size;
  final double radius;
  final bool circle;

  @override
  Widget build(BuildContext context) {
    final path = trackId == null ? null : offlineArtPath(trackId!);
    Widget art = path == null
        ? const ColoredBox(
            color: NfColors.surface2,
            child: Center(
              child: Icon(
                PhosphorIconsRegular.musicNotes,
                color: NfColors.text3,
              ),
            ),
          )
        : Image.file(File(path), fit: BoxFit.cover);
    art = circle
        ? ClipOval(child: art)
        : ClipRRect(borderRadius: BorderRadius.circular(radius), child: art);
    final square = AspectRatio(aspectRatio: 1, child: art);
    return size == null
        ? square
        : SizedBox.square(dimension: size, child: square);
  }
}

class OfflineMusicView extends StatefulWidget {
  const OfflineMusicView({super.key, this.away = true});

  /// The server can't be reached, as opposed to the listener filtering.
  final bool away;

  @override
  State<OfflineMusicView> createState() => _OfflineMusicViewState();
}

class _OfflineMusicViewState extends State<OfflineMusicView> {
  final _tab = signal(OfflineTab.albums);
  final _query = signal('');
  final _search = TextEditingController();

  @override
  void dispose() {
    _search.dispose();
    super.dispose();
  }

  void _play(List<StoredTrack> tracks, {int start = 0, required String title}) {
    if (tracks.isEmpty) return;
    unawaited(
      getIt<MusicService>().playLocal(
        [for (final track in tracks) track.track],
        title: title,
        start: start,
      ),
    );
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final offline = getIt<MusicOffline>();
      final all = offline.library.value;
      final query = _query.value;
      final lib = all.search(query);
      final gutter = context.gutter;
      final tab = _tab.value;
      final searching = query.trim().isNotEmpty;
      return CustomScrollView(
        slivers: [
          if (widget.away)
            SliverToBoxAdapter(
              child: Padding(
                padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 4),
                child: Row(
                  children: [
                    const Icon(
                      PhosphorIconsRegular.cloudSlash,
                      size: 18,
                      color: NfColors.warning,
                    ),
                    const SizedBox(width: 10),
                    Expanded(
                      child: Text(
                        'Can’t reach your server. Your downloaded music '
                        'still plays.',
                        style: nfText(13.5),
                      ),
                    ),
                  ],
                ),
              ),
            ),
          SliverToBoxAdapter(
            child: Padding(
              padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 4),
              child: NfField(
                controller: _search,
                voice: true,
                hint: 'Search downloaded music',
                prefixIcon: const Icon(
                  PhosphorIconsRegular.magnifyingGlass,
                  size: 18,
                ),
                onChanged: (text) => _query.value = text,
              ),
            ),
          ),
          if (!searching)
            SliverToBoxAdapter(
              child: SizedBox(
                height: 50,
                child: ListView(
                  scrollDirection: Axis.horizontal,
                  padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 8),
                  children: [
                    for (final choice in OfflineTab.values)
                      Padding(
                        padding: const EdgeInsets.only(right: 8),
                        child: NfChip(
                          _labels[choice]!,
                          selected: tab == choice,
                          size: NfChipSize.regular,
                          onTap: () => _tab.value = choice,
                        ),
                      ),
                  ],
                ),
              ),
            ),
          if (!searching && all.tracks.isNotEmpty)
            SliverToBoxAdapter(
              child: Padding(
                padding: EdgeInsets.fromLTRB(gutter, 2, gutter, 6),
                child: Align(
                  alignment: Alignment.centerLeft,
                  child: NfButton(
                    label: 'Downloads radio',
                    icon: const Icon(PhosphorIconsRegular.radio, size: 16),
                    onPressed: () {
                      final radio = offlineRadio(all);
                      unawaited(
                        getIt<MusicService>().playLocal(
                          radio.tracks,
                          title: radio.title,
                        ),
                      );
                    },
                  ),
                ),
              ),
            ),
          if (all.tracks.isEmpty)
            const SliverToBoxAdapter(
              child: MusicEmpty(
                'No music downloaded yet. Download albums, artists and '
                'playlists from their menus to play them anywhere.',
              ),
            )
          else if (searching)
            ..._searchSlivers(context, lib)
          else
            ...switch (tab) {
              OfflineTab.albums => _albumSlivers(context, lib.albums),
              OfflineTab.artists => _artistSlivers(context, lib.artists),
              OfflineTab.playlists => _playlistSlivers(context, lib),
              OfflineTab.tracks => _trackSlivers(context, lib.tracks),
            },
          const SliverToBoxAdapter(child: SizedBox(height: 120)),
        ],
      );
    },
  );

  List<Widget> _searchSlivers(BuildContext context, OfflineLibrary lib) {
    if (lib.tracks.isEmpty && lib.albums.isEmpty && lib.artists.isEmpty) {
      return const [
        SliverToBoxAdapter(child: MusicEmpty('Nothing downloaded matches.')),
      ];
    }
    final gutter = context.gutter;
    return [
      if (lib.artists.isNotEmpty) ...[
        _head(context, 'Artists'),
        ..._artistSlivers(context, lib.artists),
      ],
      if (lib.albums.isNotEmpty) ...[
        _head(context, 'Albums'),
        ..._albumSlivers(context, lib.albums),
      ],
      if (lib.tracks.isNotEmpty) ...[
        _head(context, 'Tracks'),
        ..._trackSlivers(context, lib.tracks),
      ],
      SliverToBoxAdapter(child: SizedBox(height: gutter)),
    ];
  }

  Widget _head(BuildContext context, String title) => SliverToBoxAdapter(
    child: Padding(
      padding: EdgeInsets.fromLTRB(context.gutter, 18, context.gutter, 6),
      child: Text(title, style: nfText(17, weight: 650)),
    ),
  );

  List<Widget> _albumSlivers(BuildContext context, List<OfflineAlbum> albums) {
    final gutter = context.gutter;
    return [
      SliverPadding(
        padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 8),
        sliver: SliverGrid.builder(
          gridDelegate: musicGrid(MediaQuery.sizeOf(context).width),
          itemCount: albums.length,
          itemBuilder: (context, index) {
            final album = albums[index];
            return MusicCard(
              work: album.cover.track.work,
              art: OfflineArt(trackId: album.cover.id),
              title: album.title,
              subtitle: [
                album.artist,
                if (album.year != null) '${album.year}',
              ].where((s) => s.isNotEmpty).join(' · '),
              onTap: () => unawaited(
                getIt<NavService>().push(
                  _OfflineTracksPage(
                    title: album.title,
                    subtitle: album.artist,
                    tracks: album.tracks,
                    numbered: true,
                  ),
                ),
              ),
              onMenu: () => _play(album.tracks, title: album.title),
            );
          },
        ),
      ),
    ];
  }

  List<Widget> _artistSlivers(
    BuildContext context,
    List<OfflineArtist> artists,
  ) {
    final gutter = context.gutter;
    return [
      SliverPadding(
        padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 8),
        sliver: SliverGrid.builder(
          gridDelegate: musicGrid(MediaQuery.sizeOf(context).width),
          itemCount: artists.length,
          itemBuilder: (context, index) {
            final artist = artists[index];
            final tracks = [for (final album in artist.albums) ...album.tracks];
            return MusicCard(
              work: tracks.first.track.work,
              circle: true,
              art: OfflineArt(trackId: tracks.first.id, circle: true),
              title: artist.name,
              subtitle:
                  '${artist.albums.length} '
                  '${artist.albums.length == 1 ? 'album' : 'albums'}',
              onTap: () => unawaited(
                getIt<NavService>().push(
                  _OfflineTracksPage(
                    title: artist.name,
                    subtitle: 'Downloaded',
                    tracks: tracks,
                  ),
                ),
              ),
              onMenu: () => _play(tracks, title: artist.name),
            );
          },
        ),
      ),
    ];
  }

  List<Widget> _playlistSlivers(BuildContext context, OfflineLibrary lib) {
    final gutter = context.gutter;
    if (lib.playlists.isEmpty) {
      return const [
        SliverToBoxAdapter(
          child: MusicEmpty('No playlists or stations downloaded yet.'),
        ),
      ];
    }
    return [
      SliverPadding(
        padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 8),
        sliver: SliverGrid.builder(
          gridDelegate: musicGrid(MediaQuery.sizeOf(context).width),
          itemCount: lib.playlists.length,
          itemBuilder: (context, index) {
            final list = lib.playlists[index];
            final tracks = lib.tracksOf(list);
            return MusicCard(
              work:
                  tracks.firstOrNull?.track.work ??
                  const WorkSummary(
                    id: '',
                    kind: 'TRACK',
                    libraryId: '',
                    title: '',
                  ),
              art: OfflineArt(trackId: list.cover ?? tracks.firstOrNull?.id),
              title: list.title,
              subtitle: list.subtitle,
              onTap: () => unawaited(
                getIt<NavService>().push(
                  _OfflineTracksPage(
                    title: list.title,
                    subtitle: list.subtitle,
                    tracks: tracks,
                  ),
                ),
              ),
              onMenu: () => _play(tracks, title: list.title),
            );
          },
        ),
      ),
    ];
  }

  List<Widget> _trackSlivers(BuildContext context, List<StoredTrack> tracks) {
    final gutter = context.gutter;
    return [
      SliverPadding(
        padding: EdgeInsets.symmetric(horizontal: gutter - 4),
        sliver: SliverList.builder(
          itemCount: tracks.length,
          itemBuilder: (context, index) => TrackRow(
            track: tracks[index].track,
            showArt: true,
            onTap: () => _play(tracks, start: index, title: 'Downloads'),
          ),
        ),
      ),
    ];
  }
}

/// An album's, an artist's or a playlist's downloaded tracks.
class _OfflineTracksPage extends StatelessWidget {
  const _OfflineTracksPage({
    required this.title,
    required this.subtitle,
    required this.tracks,
    this.numbered = false,
  });

  final String title;
  final String subtitle;
  final List<StoredTrack> tracks;
  final bool numbered;

  void _play({int start = 0, bool shuffle = false}) => unawaited(
    getIt<MusicService>().playLocal(
      [for (final track in tracks) track.track],
      title: title,
      start: start,
      shuffle: shuffle,
    ),
  );

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return Scaffold(
      appBar: AppBar(
        backgroundColor: Colors.transparent,
        surfaceTintColor: Colors.transparent,
        foregroundColor: NfColors.text,
      ),
      body: ListView(
        padding: EdgeInsets.fromLTRB(gutter, 0, gutter, 120),
        children: [
          Row(
            children: [
              OfflineArt(trackId: tracks.firstOrNull?.id, size: 120),
              const SizedBox(width: 18),
              Expanded(
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text(title, style: NfType.pageTitle),
                    if (subtitle.isNotEmpty)
                      Text(subtitle, style: NfType.small),
                    const SizedBox(height: 6),
                    NfChip(
                      '${tracks.length} '
                      '${tracks.length == 1 ? 'track' : 'tracks'} downloaded',
                      icon: PhosphorIconsRegular.downloadSimple,
                    ),
                  ],
                ),
              ),
            ],
          ),
          const SizedBox(height: 16),
          Wrap(
            spacing: 10,
            children: [
              NfButton(
                label: 'Play',
                style: NfButtonStyle.primary,
                icon: const Icon(PhosphorIconsFill.play, size: 16),
                onPressed: () => _play(),
              ),
              NfButton(
                label: 'Shuffle',
                icon: const Icon(PhosphorIconsRegular.shuffle, size: 16),
                onPressed: () => _play(shuffle: true),
              ),
            ],
          ),
          const SizedBox(height: 12),
          for (final (index, track) in tracks.indexed)
            TrackRow(
              track: track.track,
              showArt: !numbered,
              onTap: () => _play(start: index),
            ),
        ],
      ),
    );
  }
}
