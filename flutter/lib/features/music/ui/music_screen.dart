// SPDX-License-Identifier: AGPL-3.0-only
//
// Music, the destination: Home (resume, recently played and added), Artists,
// Albums, Tracks and Playlists, each a tab of one page.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/music_albums.req.gql.dart';
import '../../../graphql/queries/__generated__/music_artists.req.gql.dart';
import '../../../graphql/queries/__generated__/music_home.data.gql.dart';
import '../../../graphql/queries/__generated__/music_home.req.gql.dart';
import '../../../graphql/queries/__generated__/music_home.var.gql.dart';
import '../../../graphql/queries/__generated__/music_tracks.req.gql.dart';
import '../../../graphql/queries/__generated__/playlist_shelves.req.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_overlays.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_widgets.dart';
import 'track_row.dart';

enum MusicTab { home, artists, albums, tracks, playlists }

const _tabLabels = {
  MusicTab.home: 'Home',
  MusicTab.artists: 'Artists',
  MusicTab.albums: 'Albums',
  MusicTab.tracks: 'Tracks',
  MusicTab.playlists: 'Playlists',
};

const _sorts = {
  GSortOrder.TITLE_ASC: 'Title',
  GSortOrder.DATE_ADDED_DESC: 'Recently added',
  GSortOrder.YEAR_DESC: 'Newest',
  GSortOrder.RANDOM: 'Random',
};

/// The tab last open, for coming back to it.
final _lastTab = signal(MusicTab.home);

class MusicScreen extends StatefulWidget {
  const MusicScreen({super.key, this.title = 'Music'});
  final String title;

  @override
  State<MusicScreen> createState() => _MusicScreenState();
}

class _MusicScreenState extends State<MusicScreen> {
  final _sort = signal(GSortOrder.TITLE_ASC);
  late final _home = Query<GMusicHomeData, GMusicHomeVars>(
    getIt<GraphqlService>().client,
    GMusicHomeReq((b) => b..fetchPolicy = FetchPolicy.CacheAndNetwork),
  );
  late final _artists = Pager<WorkSummary>((after) async {
    final data = await getIt<GraphqlService>().run(
      GMusicArtistsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.after = after
          ..vars.sort = _sort.peek(),
      ),
    );
    final info = data.works.pageInfo;
    return (
      [for (final node in data.works.nodes) WorkSummary.fromCard(node)],
      info.hasNextPage ? info.endCursor : null,
    );
  });
  late final _albums = Pager<MusicAlbum>((after) async {
    final data = await getIt<GraphqlService>().run(
      GMusicAlbumsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.after = after
          ..vars.sort = _sort.peek(),
      ),
    );
    final info = data.works.pageInfo;
    return (
      [for (final node in data.works.nodes) MusicAlbum.of(node)],
      info.hasNextPage ? info.endCursor : null,
    );
  });
  late final _tracks = Pager<MusicTrack>((after) async {
    final data = await getIt<GraphqlService>().run(
      GMusicTracksReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.after = after
          ..vars.sort = _sort.peek(),
      ),
    );
    final info = data.works.pageInfo;
    return (
      [for (final node in data.works.nodes) MusicTrack.of(node)],
      info.hasNextPage ? info.endCursor : null,
    );
  });
  late final _playlists = Pager<_Playlist>((after) async {
    final data = await getIt<GraphqlService>().run(
      GPlaylistShelvesReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.after = after,
      ),
    );
    final info = data.playlists.pageInfo;
    return (
      [
        for (final list in data.playlists.nodes)
          if ([
                for (final item in list.items.nodes)
                  if (item.work case final work?
                      when isMusicKind(work.kind.name))
                    work,
              ]
              case final music when music.isNotEmpty)
            _Playlist(
              id: list.id,
              title: list.title,
              cover: WorkSummary.fromCard(music.first),
            ),
      ],
      info.hasNextPage ? info.endCursor : null,
    );
  });

  Pager<Object>? _pagerOf(MusicTab tab) => switch (tab) {
    MusicTab.home => null,
    MusicTab.artists => _artists,
    MusicTab.albums => _albums,
    MusicTab.tracks => _tracks,
    MusicTab.playlists => _playlists,
  };

  @override
  void initState() {
    super.initState();
    _show(_lastTab.peek());
  }

  @override
  void dispose() {
    _home.dispose();
    super.dispose();
  }

  void _show(MusicTab tab) {
    _lastTab.value = tab;
    final pager = _pagerOf(tab);
    if (pager != null && pager.items.peek().isEmpty && pager.hasMore.peek()) {
      unawaited(pager.refresh());
    }
  }

  Future<void> _chooseSort() async {
    final choice = await pickOption(
      title: 'Order by',
      selected: _sort.value,
      options: [
        for (final entry in _sorts.entries) NfOption(entry.key, entry.value),
      ],
    );
    if (choice == null || choice == _sort.value) return;
    _sort.value = choice;
    for (final pager in [_artists, _albums, _tracks]) {
      if (pager.items.peek().isNotEmpty) unawaited(pager.refresh());
    }
    final pager = _pagerOf(_lastTab.peek());
    if (pager != null) unawaited(pager.refresh());
  }

  Future<void> _refresh() async {
    final pager = _pagerOf(_lastTab.peek());
    if (pager == null) {
      _home.refetch();
      return;
    }
    await pager.refresh();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: NfPageBar(title: widget.title),
    body: SignalBuilder(
      builder: (context) {
        final tab = _lastTab.value;
        final gutter = context.gutter;
        final sortable =
            tab == MusicTab.artists ||
            tab == MusicTab.albums ||
            tab == MusicTab.tracks;
        return RefreshIndicator(
          onRefresh: _refresh,
          child: NotificationListener<ScrollNotification>(
            onNotification: (note) {
              final pager = _pagerOf(tab);
              if (pager != null &&
                  note.metrics.extentAfter < 600 &&
                  pager.hasMore.peek() &&
                  !pager.loading.peek()) {
                unawaited(pager.loadMore());
              }
              return false;
            },
            child: CustomScrollView(
              slivers: [
                SliverToBoxAdapter(
                  child: SizedBox(
                    height: 52,
                    child: ListView(
                      scrollDirection: Axis.horizontal,
                      padding: EdgeInsets.fromLTRB(gutter, 6, gutter, 8),
                      children: [
                        for (final choice in MusicTab.values)
                          Padding(
                            padding: const EdgeInsets.only(right: 8),
                            child: NfChip(
                              _tabLabels[choice]!,
                              selected: tab == choice,
                              onTap: () => _show(choice),
                              size: NfChipSize.regular,
                            ),
                          ),
                        if (sortable) ...[
                          const SizedBox(width: 8),
                          NfChip(
                            _sorts[_sort.value]!,
                            icon: PhosphorIconsRegular.sortAscending,
                            onTap: _chooseSort,
                            size: NfChipSize.regular,
                          ),
                        ],
                      ],
                    ),
                  ),
                ),
                ...switch (tab) {
                  MusicTab.home => _homeSlivers(context),
                  MusicTab.artists => _gridSlivers(
                    context,
                    _artists,
                    (artist) => ArtistCard(artist: artist),
                    'No artists yet.',
                  ),
                  MusicTab.albums => _gridSlivers(
                    context,
                    _albums,
                    (album) => AlbumCard(album: album),
                    'No albums yet.',
                  ),
                  MusicTab.tracks => _trackSlivers(context),
                  MusicTab.playlists => _gridSlivers(
                    context,
                    _playlists,
                    (list) => _PlaylistCard(list: list),
                    'No playlists with music yet. Add tracks to one from '
                    'their menu.',
                  ),
                },
                const SliverToBoxAdapter(child: SizedBox(height: 120)),
              ],
            ),
          ),
        );
      },
    ),
  );

  List<Widget> _gridSlivers<T extends Object>(
    BuildContext context,
    Pager<T> pager,
    Widget Function(T item) card,
    String empty,
  ) {
    final items = pager.items.value;
    final gutter = context.gutter;
    if (items.isEmpty) {
      return [
        SliverToBoxAdapter(
          child: pager.loading.value
              ? const Padding(
                  padding: EdgeInsets.all(48),
                  child: Center(child: CircularProgressIndicator()),
                )
              : pager.error.value != null
              ? NfState.error(
                  title: 'Couldn’t load your music',
                  message: pager.error.value.toString(),
                  retry: () => unawaited(pager.refresh()),
                )
              : MusicEmpty(empty),
        ),
      ];
    }
    return [
      SliverPadding(
        padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 8),
        sliver: SliverGrid.builder(
          gridDelegate: musicGrid(MediaQuery.sizeOf(context).width),
          itemCount: items.length,
          itemBuilder: (context, index) => card(items[index]),
        ),
      ),
    ];
  }

  List<Widget> _trackSlivers(BuildContext context) {
    final items = _tracks.items.value;
    if (items.isEmpty) {
      return _gridSlivers(
        context,
        _tracks,
        (_) => const SizedBox(),
        'No tracks yet.',
      );
    }
    final gutter = context.gutter;
    final music = getIt<MusicService>();
    return [
      SliverPadding(
        padding: EdgeInsets.symmetric(horizontal: gutter - 4),
        sliver: SliverList.builder(
          itemCount: items.length,
          itemBuilder: (context, index) {
            final track = items[index];
            return TrackRow(
              track: track,
              showArt: true,
              onTap: () => unawaited(music.playWork(track.work)),
            );
          },
        ),
      ),
    ];
  }

  List<Widget> _homeSlivers(BuildContext context) {
    final data = _home.data.value;
    if (data == null) {
      return [
        SliverToBoxAdapter(
          child: _home.waiting.value
              ? const Padding(
                  padding: EdgeInsets.all(48),
                  child: Center(child: CircularProgressIndicator()),
                )
              : NfState.error(
                  title: 'Couldn’t load your music',
                  message: _home.error.value?.toString(),
                  retry: _home.refetch,
                ),
        ),
      ];
    }
    // Each play makes a queue; the latest of each source is the one to
    // pick up.
    final seen = <String>{};
    final queues = [
      for (final queue in data.myPlayQueues)
        if (queue.length > 0 && seen.add('${queue.source.value}'))
          PlayQueueState.head(queue),
    ];
    final played = <String, MusicTrack>{};
    for (final node in data.recentlyPlayed.nodes) {
      if (node.kind != GWorkKind.TRACK) continue;
      final track = MusicTrack.of(node);
      played.putIfAbsent(track.id, () => track);
    }
    final added = [for (final node in data.added.nodes) MusicAlbum.of(node)];
    final music = getIt<MusicService>();
    if (queues.isEmpty && played.isEmpty && added.isEmpty) {
      return [const SliverToBoxAdapter(child: MusicEmpty('No music yet.'))];
    }
    return [
      if (queues.isNotEmpty)
        SliverToBoxAdapter(child: _ResumeRow(queues: queues)),
      if (played.isNotEmpty)
        SliverToBoxAdapter(
          child: MusicRail(
            title: 'Recently played',
            children: [
              for (final track in played.values.take(20))
                MusicCard(
                  work: track.work,
                  title: track.title,
                  subtitle: track.artistCredit,
                  onTap: () => unawaited(music.playWork(track.work)),
                  onMenu: () => openMusicWork(track.work),
                ),
            ],
          ),
        ),
      if (added.isNotEmpty)
        SliverToBoxAdapter(
          child: MusicRail(
            title: 'Recently added',
            children: [for (final album in added) AlbumCard(album: album)],
          ),
        ),
    ];
  }
}

/// The listener's queues, as they were left, to pick up again.
class _ResumeRow extends StatelessWidget {
  const _ResumeRow({required this.queues});
  final List<PlayQueueState> queues;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final music = getIt<MusicService>();
    return Padding(
      padding: EdgeInsets.fromLTRB(gutter, 14, gutter, 0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('Resume', style: nfText(18, weight: 650)),
          const SizedBox(height: 10),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              for (final queue in queues.take(4))
                NfButton(
                  label: queue.title,
                  icon: const Icon(PhosphorIconsFill.play, size: 14),
                  trailing: Text(
                    '${queue.length} ${queue.length == 1 ? 'track' : 'tracks'}',
                    style: NfType.caption,
                  ),
                  onPressed: () => unawaited(music.resumeQueue(queue.id)),
                ),
            ],
          ),
        ],
      ),
    );
  }
}

class _Playlist {
  const _Playlist({required this.id, required this.title, this.cover});
  final String id;
  final String title;
  final WorkSummary? cover;
}

class _PlaylistCard extends StatelessWidget {
  const _PlaylistCard({required this.list});
  final _Playlist list;

  @override
  Widget build(BuildContext context) {
    final cover = list.cover;
    final music = getIt<MusicService>();
    void play() =>
        unawaited(music.playSource(playlistSource(list.id), label: list.id));
    if (cover == null) {
      return InkWell(
        onTap: play,
        child: Center(child: Text(list.title, style: NfType.label)),
      );
    }
    return MusicCard(
      work: cover,
      title: list.title,
      subtitle: 'Playlist',
      onTap: play,
    );
  }
}
