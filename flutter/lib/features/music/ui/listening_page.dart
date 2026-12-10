// SPDX-License-Identifier: AGPL-3.0-only
//
// Your listening: how long and how often the listener listened over a period
// they pick, day by day, and what they played most, each a tap from playing
// again (DESIGN.md Music).

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/my_listening.data.gql.dart';
import '../../../graphql/queries/__generated__/my_listening.req.gql.dart';
import '../../../graphql/queries/__generated__/my_listening.var.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_state.dart';
import '../../admin/admin_widgets.dart';
import '../../browse/work_browser.dart';
import '../listening_stats.dart';
import '../music_models.dart';
import '../music_service.dart';
import 'music_menu.dart';
import 'music_motion.dart';
import 'music_widgets.dart';
import 'track_row.dart';

Future<void> openListening() =>
    getIt<NavService>().push<void>(const ListeningPage());

class ListeningPage extends StatefulWidget {
  const ListeningPage({super.key});

  @override
  State<ListeningPage> createState() => _ListeningPageState();
}

class _ListeningPageState extends State<ListeningPage> {
  final _period = signal(GStatsRange.LAST_30_DAYS);
  final _query = signal<Query<GMyListeningData, GMyListeningVars>?>(null);
  // The server's days start at the listener's midnight.
  final _offset = DateTime.now().timeZoneOffset.inMinutes;
  late final void Function() _stop;

  @override
  void initState() {
    super.initState();
    final client = getIt<GraphqlService>().client;
    _stop = effect(() {
      final period = _period.value;
      untracked(() {
        _query.value?.dispose();
        _query.value = Query(
          client,
          GMyListeningReq(
            (b) => b.vars
              ..period = period
              ..offset = _offset,
          ),
        );
      });
    });
  }

  @override
  void dispose() {
    _stop();
    _query.peek()?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: const NfPageBar(title: 'Your listening'),
    body: SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final query = _query.value;
        final stats = query?.data.value?.myListeningStats;
        final error = query?.error.value;
        final period = listeningPeriods.firstWhere(
          (each) => each.range == _period.value,
        );
        return ListView(
          padding: const EdgeInsets.only(bottom: 120),
          children: [
            Padding(
              padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 0),
              child: Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  for (final each in listeningPeriods)
                    NfChip(
                      each.label,
                      size: NfChipSize.regular,
                      selected: each.range == period.range,
                      onTap: () => _period.value = each.range,
                    ),
                ],
              ),
            ),
            if (stats == null && error != null)
              NfState.error(
                title: 'Your listening didn’t load',
                message: error.toString(),
                retry: () => query?.refetch(),
              )
            else if (stats == null)
              const _Skeleton()
            else if (stats.listens == 0)
              NfState(
                icon: PhosphorIconsRegular.headphones,
                title: period.range == GStatsRange.ALL_TIME
                    ? 'Nothing heard yet'
                    : 'Nothing heard in ${period.long}',
                message:
                    'Tracks you listen to the end of show here: how long you '
                    'listened, and what you played most.',
              )
            else
              _Stats(stats: stats, period: period.long),
          ],
        );
      },
    ),
  );
}

class _Skeleton extends StatelessWidget {
  const _Skeleton();

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 18, gutter, 0),
          child: const NfSkeleton(height: 84, radius: NfRadii.m),
        ),
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 14, gutter, 0),
          child: const NfSkeleton(height: 240, radius: NfRadii.l),
        ),
        MusicRailSkeleton(inset: gutter),
      ],
    );
  }
}

class _Stats extends StatelessWidget {
  const _Stats({required this.stats, required this.period});
  final GMyListeningData_myListeningStats stats;
  final String period;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final series = listeningSeries([
      for (final day in stats.days)
        (start: day.start, listens: day.listens, listenedMs: day.listenedMs),
    ]);
    final tracks = [
      for (final entry in stats.topTracks) MusicTrack.of(entry.work),
    ];
    final genres = [
      for (final entry in stats.topGenres)
        if (entry.tag case final tag?) (tag: tag, listens: entry.listens),
    ];
    final music = getIt<MusicService>();
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 18, gutter, 0),
          child: Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              _Tile(
                icon: PhosphorIconsRegular.clock,
                label: 'Time listened',
                value: listenedTime(stats.listenedMs),
                detail: 'over $period',
              ),
              _Tile(
                icon: PhosphorIconsRegular.headphones,
                label: 'Listens',
                value: grouped(stats.listens),
                detail: 'tracks heard to the end',
              ),
              if (stats.topArtists.firstOrNull case final top?)
                _Tile(
                  icon: PhosphorIconsRegular.chartBar,
                  label: 'Top artist',
                  value: top.work.title,
                  detail: listensLabel(top.listens),
                ),
            ],
          ),
        ),
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 14, gutter, 0),
          child: NfPanel(
            padding: const EdgeInsets.all(18),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text(
                  'Time listened per ${series.bucket.toLowerCase()}',
                  style: nfText(15.5, weight: 650),
                ),
                const SizedBox(height: 14),
                PlayChart(
                  points: [
                    for (final point in series.points)
                      (
                        start: point.start,
                        plays: point.listens,
                        watchedMs: point.listenedMs,
                      ),
                  ],
                  bucket: series.bucket,
                  showHours: true,
                  noun: 'listen',
                  label: 'Time listened over $period',
                ),
              ],
            ),
          ),
        ),
        if (stats.topArtists.isNotEmpty)
          MusicRail(
            title: 'Top artists',
            children: [
              for (final entry in stats.topArtists)
                _card(WorkSummary.fromCard(entry.work), entry.listens, true),
            ],
          ),
        if (stats.topAlbums.isNotEmpty)
          MusicRail(
            title: 'Top albums',
            children: [
              for (final entry in stats.topAlbums)
                _card(MusicAlbum.of(entry.work).work, entry.listens, false),
            ],
          ),
        if (tracks.isNotEmpty) ...[
          Padding(
            padding: EdgeInsets.fromLTRB(gutter, 22, gutter, 6),
            child: Row(
              children: [
                Expanded(
                  child: Text('Top tracks', style: nfText(18, weight: 650)),
                ),
                SignalBuilder(
                  builder: (context) => NfButton(
                    label: 'Play them',
                    size: NfButtonSize.small,
                    busy: music.preparing.value == 'listening:top',
                    icon: const Icon(PhosphorIconsFill.play),
                    onPressed: () => unawaited(_playTop(tracks, null)),
                  ),
                ),
              ],
            ),
          ),
          for (final (index, track) in tracks.indexed)
            Padding(
              padding: EdgeInsets.symmetric(horizontal: gutter - 4),
              child: TrackRow(
                track: track,
                showArt: true,
                leading: '${index + 1}',
                onTap: () => unawaited(_playTop(tracks, track.id)),
              ),
            ),
        ],
        if (genres.isNotEmpty)
          Padding(
            padding: EdgeInsets.fromLTRB(gutter, 22, gutter, 0),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text('Top genres', style: nfText(18, weight: 650)),
                const SizedBox(height: 10),
                Wrap(
                  spacing: 8,
                  runSpacing: 8,
                  children: [
                    for (final genre in genres)
                      NfChip(
                        genre.tag.display,
                        size: NfChipSize.regular,
                        look: NfChipLook.outline,
                        icon: PhosphorIconsRegular.radio,
                        detail: listensLabel(genre.listens),
                        fullLabel:
                            'Start ${genre.tag.display} radio, '
                            '${listensLabel(genre.listens)}',
                        onTap: () => unawaited(
                          music.playSource(
                            radioSource(
                              GRadioKind.GENRE,
                              value: genre.tag.slug,
                            ),
                            label: 'radio:${genre.tag.slug}',
                          ),
                        ),
                      ),
                  ],
                ),
              ],
            ),
          ),
      ],
    );
  }

  /// A top artist or album: a tap plays it, a long press opens its menu.
  Widget _card(WorkSummary work, int listens, bool circle) => MusicCard(
    work: work,
    title: work.title,
    subtitle: listensLabel(listens),
    circle: circle,
    onTap: () => unawaited(getIt<MusicService>().playWork(work)),
    onMenu: () => unawaited(openMusicMenu(work)),
  );

  Future<void> _playTop(List<MusicTrack> tracks, String? from) =>
      getIt<MusicService>().playSource(
        worksSource([for (final track in tracks) track.id]),
        startWorkId: from,
        label: 'listening:top',
      );
}

class _Tile extends StatelessWidget {
  const _Tile({
    required this.icon,
    required this.label,
    required this.value,
    required this.detail,
  });

  final IconData icon;
  final String label;
  final String value;
  final String detail;

  @override
  Widget build(BuildContext context) => ConstrainedBox(
    constraints: const BoxConstraints(minWidth: 150, maxWidth: 260),
    child: NfPanel(
      padding: const EdgeInsets.fromLTRB(14, 12, 14, 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        mainAxisSize: MainAxisSize.min,
        children: [
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              Icon(icon, size: 14, color: NfColors.text3),
              const SizedBox(width: 6),
              Text(
                label,
                style: nfText(12, weight: 600, color: NfColors.text3),
              ),
            ],
          ),
          const SizedBox(height: 4),
          Text(
            value,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            style: nfText(22, weight: 700, letterSpacing: -0.4),
          ),
          Text(detail, style: NfType.caption),
        ],
      ),
    ),
  );
}

/// Music Home's way in: a quiet row that opens [ListeningPage].
class ListeningLink extends StatelessWidget {
  const ListeningLink({super.key});

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return Padding(
      padding: EdgeInsets.fromLTRB(gutter, 18, gutter, 0),
      child: Align(
        alignment: Alignment.centerLeft,
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: NfPanel(
            padding: const EdgeInsets.fromLTRB(12, 10, 12, 10),
            onTap: () => unawaited(openListening()),
            child: Row(
              children: [
                Container(
                  width: 38,
                  height: 38,
                  decoration: BoxDecoration(
                    color: NfColors.accentSoft,
                    borderRadius: BorderRadius.circular(NfRadii.s),
                  ),
                  child: const Icon(
                    PhosphorIconsRegular.chartBar,
                    size: 19,
                    color: NfColors.accent,
                  ),
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text('Your listening', style: nfText(14.5, weight: 650)),
                      Text(
                        'How long you listened, and what you played most',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: NfType.caption,
                      ),
                    ],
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
      ),
    );
  }
}
