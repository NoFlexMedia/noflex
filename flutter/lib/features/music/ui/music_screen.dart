// SPDX-License-Identifier: AGPL-3.0-only
//
// Music, the destination: Home (resume, recently played and added), Artists,
// Albums, Tracks, Browse and Playlists, each a tab of one page. Artists,
// Albums and Tracks order and filter alike; Albums also by release type.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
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
import '../offline/music_offline.dart';
import 'listening_page.dart';
import 'music_browse.dart';
import 'music_discovery.dart';
import 'music_playlists.dart';
import 'offline_music.dart';
import 'music_widgets.dart';
import 'music_motion.dart';
import 'track_row.dart';

enum MusicTab { home, artists, albums, tracks, browse, playlists }

const _tabLabels = {
  MusicTab.home: 'Home',
  MusicTab.artists: 'Artists',
  MusicTab.albums: 'Albums',
  MusicTab.tracks: 'Tracks',
  MusicTab.browse: 'Browse',
  MusicTab.playlists: 'Playlists',
};

/// The Albums tab's release types, as `ALBUM_TYPE` slugs; empty for all.
const _releaseTypes = [
  (label: 'All types', types: <String>[]),
  (label: 'Albums', types: ['album']),
  (label: 'EPs and singles', types: ['ep', 'single']),
  (label: 'Live', types: ['live']),
  (label: 'Compilations', types: ['compilation']),
];

/// What the Artists, Albums and Tracks tabs show: all, or only what the
/// listener has hearted, or only what they've never played.
enum _Only { all, favorites, unplayed }

const _onlyLabels = {
  _Only.all: 'All',
  _Only.favorites: 'Favorites',
  _Only.unplayed: 'Not played yet',
};

/// The `works` rules for a tab's filters; null for none.
GWorkRuleGroupInput? _rulesFor(_Only only, {List<String> types = const []}) {
  final rules = [
    if (types.isNotEmpty)
      GWorkRuleInput(
        (r) => r
          ..facet = GWorkFacet.ALBUM_TYPE
          ..Gvalues = ListBuilder(types),
      ),
    if (only == _Only.favorites)
      GWorkRuleInput(
        (r) => r
          ..facet = GWorkFacet.FAVORITE
          ..Gvalues = ListBuilder(['yes']),
      ),
    if (only == _Only.unplayed)
      GWorkRuleInput(
        (r) => r
          ..facet = GWorkFacet.WATCH_STATE
          ..Gvalues = ListBuilder(['unwatched']),
      ),
  ];
  return rules.isEmpty
      ? null
      : GWorkRuleGroupInput((b) => b..rules = ListBuilder(rules));
}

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
  final _only = signal(_Only.all);
  final _releaseType = signal(0);

  /// Showing only what's downloaded.
  final _downloaded = signal(false);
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
          ..vars.sort = _sort.peek()
          ..vars.rules = _rulesFor(_only.peek())?.toBuilder(),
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
          ..vars.sort = _sort.peek()
          ..vars.rules = _rulesFor(
            _only.peek(),
            types: _releaseTypes[_releaseType.peek()].types,
          )?.toBuilder(),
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
          ..vars.sort = _sort.peek()
          ..vars.rules = _rulesFor(_only.peek())?.toBuilder(),
      ),
    );
    final info = data.works.pageInfo;
    return (
      [for (final node in data.works.nodes) MusicTrack.of(node)],
      info.hasNextPage ? info.endCursor : null,
    );
  });
  late final _playlists = musicPlaylistPager();

  Pager<Object>? _pagerOf(MusicTab tab) => switch (tab) {
    MusicTab.home => null,
    MusicTab.artists => _artists,
    MusicTab.albums => _albums,
    MusicTab.tracks => _tracks,
    MusicTab.browse => null,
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
    _reload([_artists, _albums, _tracks]);
  }

  /// Reads [pagers] again under the order and filters now: the one showing
  /// at once, the rest only if they've been read.
  void _reload(List<Pager<Object>> pagers) {
    final showing = _pagerOf(_lastTab.peek());
    for (final pager in pagers) {
      if (identical(pager, showing) || pager.items.peek().isNotEmpty) {
        unawaited(pager.refresh());
      }
    }
  }

  Future<void> _chooseOnly() async {
    final choice = await pickOption(
      title: 'Show',
      selected: _only.value,
      options: [
        for (final entry in _onlyLabels.entries)
          NfOption(entry.key, entry.value),
      ],
    );
    if (choice == null || choice == _only.value) return;
    _only.value = choice;
    _reload([_artists, _albums, _tracks]);
  }

  Future<void> _chooseReleaseType() async {
    final choice = await pickOption(
      title: 'Release type',
      selected: _releaseType.value,
      options: [
        for (final (index, type) in _releaseTypes.indexed)
          NfOption(index, type.label),
      ],
    );
    if (choice == null || choice == _releaseType.value) return;
    _releaseType.value = choice;
    _reload([_albums]);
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
        final offline = getIt<MusicOffline>();
        // With the server away, Music is what's on the device.
        if (!offline.online.value) return const OfflineMusicView();
        if (_downloaded.value) {
          return Column(
            children: [
              _tabRow(context, MusicTab.home, sortable: false),
              const Expanded(child: OfflineMusicView(away: false)),
            ],
          );
        }
        final tab = _lastTab.value;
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
                  child: _tabRow(context, tab, sortable: sortable),
                ),
                ...switch (tab) {
                  MusicTab.home => _homeSlivers(context),
                  MusicTab.artists => _gridSlivers(
                    context,
                    _artists,
                    (artist) => ArtistCard(artist: artist),
                    _only.value != _Only.all
                        ? 'No artists like that.'
                        : 'No artists yet.',
                  ),
                  MusicTab.albums => _gridSlivers(
                    context,
                    _albums,
                    (album) => AlbumCard(album: album),
                    _only.value != _Only.all || _releaseType.value != 0
                        ? 'No albums like that.'
                        : 'No albums yet.',
                  ),
                  MusicTab.tracks => _trackSlivers(context),
                  MusicTab.browse => const [
                    SliverToBoxAdapter(child: MusicBrowseView()),
                  ],
                  MusicTab.playlists => [
                    SliverToBoxAdapter(
                      child: PlaylistActions(
                        onChanged: () => unawaited(_playlists.refresh()),
                      ),
                    ),
                    ..._gridSlivers(
                      context,
                      _playlists,
                      (list) => MusicPlaylistCard(
                        list: list,
                        onChanged: () => unawaited(_playlists.refresh()),
                      ),
                      'No playlists yet. Make one here, or add tracks to '
                      'one from their menu.',
                    ),
                  ],
                },
                const SliverToBoxAdapter(child: SizedBox(height: 120)),
              ],
            ),
          ),
        );
      },
    ),
  );

  /// The tabs, the Downloaded filter, and the order where there is one.
  Widget _tabRow(BuildContext context, MusicTab tab, {required bool sortable}) {
    final gutter = context.gutter;
    final downloaded = _downloaded.value;
    return SizedBox(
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
                selected: !downloaded && tab == choice,
                onTap: () {
                  _downloaded.value = false;
                  _show(choice);
                },
                size: NfChipSize.regular,
              ),
            ),
          const SizedBox(width: 8),
          NfChip(
            'Downloaded',
            icon: PhosphorIconsRegular.downloadSimple,
            selected: downloaded,
            onTap: () => _downloaded.value = !downloaded,
            size: NfChipSize.regular,
          ),
          if (sortable && !downloaded) ...[
            const SizedBox(width: 8),
            NfChip(
              _sorts[_sort.value]!,
              icon: PhosphorIconsRegular.sortAscending,
              onTap: _chooseSort,
              size: NfChipSize.regular,
            ),
            const SizedBox(width: 8),
            NfChip(
              _onlyLabels[_only.value]!,
              icon: PhosphorIconsRegular.funnelSimple,
              selected: _only.value != _Only.all,
              onTap: _chooseOnly,
              size: NfChipSize.regular,
            ),
            if (tab == MusicTab.albums) ...[
              const SizedBox(width: 8),
              NfChip(
                _releaseTypes[_releaseType.value].label,
                icon: PhosphorIconsRegular.vinylRecord,
                selected: _releaseType.value != 0,
                onTap: _chooseReleaseType,
                size: NfChipSize.regular,
              ),
            ],
          ],
        ],
      ),
    );
  }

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
              ? Padding(
                  padding: EdgeInsets.symmetric(
                    horizontal: gutter,
                    vertical: 8,
                  ),
                  child: identical(pager, _tracks)
                      ? const TrackRowsSkeleton(art: true, count: 12)
                      : MusicGridSkeleton(circle: identical(pager, _artists)),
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
        _only.value != _Only.all ? 'No tracks like that.' : 'No tracks yet.',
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
              ? Column(
                  children: [
                    MusicRailSkeleton(inset: context.gutter),
                    MusicRailSkeleton(inset: context.gutter),
                  ],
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
      const SliverToBoxAdapter(child: MixesRail()),
      const SliverToBoxAdapter(child: RadioSection()),
      const SliverToBoxAdapter(child: ListeningLink()),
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
