// SPDX-License-Identifier: AGPL-3.0-only
//
// The mix builder: a station blended from the artists, albums and tracks
// the listener picks and the music that sounds like them (the server's
// `RadioKind.MIX`). Picks gather in [mixSeeds], here and from every track,
// album and artist's menu (Add to mix), so a mix can be built while
// browsing. The server's mix is made from its seeds alone: a mood, style,
// genre or decade can't narrow it, so none is offered here.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/music_seed_search.req.gql.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../utils/images.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_state.dart';
import '../../browse/work_browser.dart';
import '../music_models.dart';
import '../music_service.dart';
import '../offline/music_offline.dart';
import 'music_widgets.dart';

/// What the mix is made from, in the order picked.
final mixSeeds = signal<List<WorkSummary>>(const []);

/// The builder is on screen, so Add to mix needn't open it again.
final _showing = signal(false);

/// What [MusicService.playSource] is told while a mix starts, for the
/// button's spinner.
const _mixLabel = 'mix';

/// The station [seeds] blend into.
GPlayQueueSourceInput mixSource(List<WorkSummary> seeds) =>
    radioSource(GRadioKind.MIX, seeds: [for (final seed in seeds) seed.id]);

/// The mix's name, as the server names it on "playing from": the first
/// three, and "and more" past them.
String mixTitle(List<WorkSummary> seeds) {
  final names = [for (final seed in seeds.take(3)) seed.title];
  if (names.isEmpty) return 'Mix';
  return seeds.length > names.length
      ? '${names.join(', ')} and more'
      : names.join(', ');
}

/// Adds [work] to the mix, or takes it out if it's in.
void toggleSeed(WorkSummary work) {
  final seeds = mixSeeds.peek();
  mixSeeds.value = seeds.any((seed) => seed.id == work.id)
      ? [
          for (final seed in seeds)
            if (seed.id != work.id) seed,
        ]
      : [...seeds, work];
}

/// The menu's Add to mix: in it goes, and the builder opens to show it.
void addToMix(WorkSummary work) {
  if (!mixSeeds.peek().any((seed) => seed.id == work.id)) toggleSeed(work);
  if (_showing.peek()) {
    getIt<ToastService>().show('Added “${work.title}” to your mix');
  } else {
    unawaited(openMixBuilder());
  }
}

Future<void> openMixBuilder() =>
    getIt<NavService>().push<void>(const MixBuilderPage());

typedef _Found = ({
  List<WorkSummary> artists,
  List<MusicAlbum> albums,
  List<MusicTrack> tracks,
});

class MixBuilderPage extends StatefulWidget {
  const MixBuilderPage({super.key});

  @override
  State<MixBuilderPage> createState() => _MixBuilderPageState();
}

class _MixBuilderPageState extends State<MixBuilderPage> {
  final _search = TextEditingController();
  final _found = signal<_Found?>(null);
  final _searching = signal(false);
  Timer? _debounce;
  var _asked = 0;

  @override
  void initState() {
    super.initState();
    _showing.value = true;
  }

  @override
  void dispose() {
    _showing.value = false;
    _debounce?.cancel();
    _search.dispose();
    super.dispose();
  }

  void _typed(String text) {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 280), () => _find(text));
  }

  Future<void> _find(String text) async {
    final words = text.trim();
    final asked = ++_asked;
    if (words.isEmpty) {
      batch(() {
        _found.value = null;
        _searching.value = false;
      });
      return;
    }
    _searching.value = true;
    try {
      final data = await getIt<GraphqlService>().run(
        GMusicSeedSearchReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.rules = (GWorkRuleGroupInputBuilder()
              ..rules = ListBuilder([
                GWorkRuleInput(
                  (r) => r
                    ..facet = GWorkFacet.TITLE
                    ..Gvalues = ListBuilder([words]),
                ),
              ])),
        ),
      );
      if (asked != _asked || !mounted) return;
      _found.value = (
        artists: [
          for (final node in data.artists.nodes) WorkSummary.fromCard(node),
        ],
        albums: [for (final node in data.albums.nodes) MusicAlbum.of(node)],
        tracks: [for (final node in data.tracks.nodes) MusicTrack.of(node)],
      );
    } on Exception {
      if (asked == _asked) _found.value = (artists: [], albums: [], tracks: []);
    } finally {
      if (asked == _asked) _searching.value = false;
    }
  }

  Future<void> _play() => getIt<MusicService>().playSource(
    mixSource(mixSeeds.peek()),
    label: _mixLabel,
  );

  Future<void> _download() => getIt<MusicOffline>().downloadStationPicking(
    mixSource(mixSeeds.peek()),
    mixTitle(mixSeeds.peek()),
  );

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: const NfPageBar(title: 'Mix builder'),
    // The shell's bars already sit under this page, and the keyboard covers
    // them; resizing for the keyboard too would hide the results beneath
    // the search, so the list scrolls clear of it instead.
    resizeToAvoidBottomInset: false,
    body: SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        if (!getIt<MusicOffline>().online.value) {
          return const NfState(
            icon: PhosphorIconsRegular.circlesThreePlus,
            title: 'Mixes come from your server',
            message:
                'Build one once it’s back. What’s downloaded plays in the '
                'meantime.',
          );
        }
        final found = _found.value;
        return ListView(
          padding: EdgeInsets.fromLTRB(
            gutter,
            8,
            gutter,
            120 + MediaQuery.viewInsetsOf(context).bottom,
          ),
          children: [
            Text(
              'Pick artists, albums and tracks to blend. The mix plays them '
              'and the music that sounds like them, and keeps going.',
              style: NfType.small,
            ),
            const SizedBox(height: 16),
            const _Seeds(),
            const SizedBox(height: 14),
            _Actions(onPlay: _play, onDownload: _download),
            const SizedBox(height: 22),
            NfField(
              controller: _search,
              voice: true,
              hint: 'Search artists, albums and tracks',
              textInputAction: TextInputAction.search,
              prefixIcon: const Icon(
                PhosphorIconsRegular.magnifyingGlass,
                size: 18,
                color: NfColors.text3,
              ),
              onChanged: _typed,
            ),
            const SizedBox(height: 8),
            if (found == null)
              const SizedBox.shrink()
            else if (found.artists.isEmpty &&
                found.albums.isEmpty &&
                found.tracks.isEmpty &&
                !_searching.value)
              const MusicEmpty('Nothing in your music goes by that name.')
            else ...[
              if (found.artists.isNotEmpty) const _Heading('Artists'),
              for (final artist in found.artists)
                _Result(work: artist, line: 'Artist', circle: true),
              if (found.albums.isNotEmpty) const _Heading('Albums'),
              for (final album in found.albums)
                _Result(work: album.work, line: albumLine(album)),
              if (found.tracks.isNotEmpty) const _Heading('Tracks'),
              for (final track in found.tracks)
                _Result(work: track.work, line: track.artistCredit),
            ],
          ],
        );
      },
    ),
  );
}

/// What's picked, each a chip with its art that takes itself out.
class _Seeds extends StatelessWidget {
  const _Seeds();

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final seeds = mixSeeds.value;
      return AnimatedSize(
        duration: MediaQuery.disableAnimationsOf(context)
            ? Duration.zero
            : NfMotion.base,
        curve: NfMotion.easeOut,
        alignment: Alignment.topLeft,
        child: seeds.isEmpty
            ? Container(
                width: double.infinity,
                padding: const EdgeInsets.symmetric(
                  vertical: 18,
                  horizontal: 16,
                ),
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(NfRadii.m),
                  border: Border.all(color: NfColors.lineStrong),
                ),
                child: Text(
                  'Nothing picked yet. Search below, or choose Add to mix '
                  'from any track’s, album’s or artist’s menu.',
                  style: NfType.small,
                ),
              )
            : Wrap(
                spacing: 8,
                runSpacing: 8,
                children: [
                  for (final seed in seeds)
                    NfChip(
                      seed.title,
                      key: ValueKey(seed.id),
                      size: NfChipSize.regular,
                      fullLabel: 'Remove ${seed.title}',
                      // Without art of its own, a kind's icon says what it is.
                      icon: _hasArt(seed) ? null : _kindIcon(seed),
                      leading: _hasArt(seed) ? _SeedArt(work: seed) : null,
                      onRemove: () => toggleSeed(seed),
                    ),
                ],
              ),
      );
    },
  );
}

/// A track's art is its album's, which [MusicArt] finds.
bool _hasArt(WorkSummary work) =>
    work.kind == GWorkKind.TRACK.name ||
    pickImage(work.images, ArtKind.poster) != null;

IconData _kindIcon(WorkSummary work) => switch (work.kind) {
  'ARTIST' => PhosphorIconsRegular.user,
  'ALBUM' => PhosphorIconsRegular.vinylRecord,
  _ => PhosphorIconsRegular.musicNote,
};

/// A seed's cover (an artist's portrait, round) at the chip's line height,
/// so the chip stays its size.
class _SeedArt extends StatelessWidget {
  const _SeedArt({required this.work});
  final WorkSummary work;

  @override
  Widget build(BuildContext context) => MusicArt(
    work: work,
    size: NfChipMetrics.regular.line,
    radius: 3,
    circle: work.kind == GWorkKind.ARTIST.name,
  );
}

class _Actions extends StatelessWidget {
  const _Actions({required this.onPlay, required this.onDownload});
  final Future<void> Function() onPlay;
  final Future<void> Function() onDownload;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final seeds = mixSeeds.value;
      final music = getIt<MusicService>();
      final ready = seeds.isNotEmpty;
      return Wrap(
        spacing: 10,
        runSpacing: 10,
        children: [
          NfButton(
            label: 'Play mix',
            style: NfButtonStyle.primary,
            busy: music.preparing.value == _mixLabel,
            icon: const Icon(PhosphorIconsFill.play, size: 16),
            onPressed: ready ? () => unawaited(onPlay()) : null,
          ),
          NfButton(
            label: 'Download hours of it',
            icon: const Icon(PhosphorIconsRegular.downloadSimple, size: 16),
            onPressed: ready ? () => unawaited(onDownload()) : null,
          ),
          if (ready)
            NfButton(
              label: 'Clear',
              style: NfButtonStyle.ghost,
              onPressed: () => mixSeeds.value = const [],
            ),
        ],
      );
    },
  );
}

class _Heading extends StatelessWidget {
  const _Heading(this.title);
  final String title;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.fromLTRB(0, 18, 0, 6),
    child: Text(title, style: nfText(14, weight: 650, color: NfColors.text2)),
  );
}

/// A search result: pressing it adds it to the mix, or takes it out.
class _Result extends StatelessWidget {
  const _Result({required this.work, required this.line, this.circle = false});
  final WorkSummary work;
  final String line;
  final bool circle;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final picked = mixSeeds.value.any((seed) => seed.id == work.id);
      return Semantics(
        button: true,
        selected: picked,
        label: picked
            ? 'Remove ${work.title} from the mix'
            : 'Add ${work.title} to the mix',
        excludeSemantics: true,
        child: InkWell(
          onTap: () => toggleSeed(work),
          borderRadius: BorderRadius.circular(NfRadii.s),
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 6, horizontal: 4),
            child: Row(
              children: [
                MusicArt(
                  work: work,
                  size: 44,
                  radius: NfRadii.xs,
                  circle: circle,
                ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        work.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(
                          14.5,
                          weight: 550,
                          color: picked ? NfColors.accent : NfColors.text,
                        ),
                      ),
                      if (line.isNotEmpty)
                        Text(
                          line,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: NfType.caption,
                        ),
                    ],
                  ),
                ),
                AnimatedSwitcher(
                  duration: MediaQuery.disableAnimationsOf(context)
                      ? Duration.zero
                      : NfMotion.fast,
                  transitionBuilder: (child, animation) =>
                      ScaleTransition(scale: animation, child: child),
                  child: Icon(
                    picked
                        ? PhosphorIconsFill.checkCircle
                        : PhosphorIconsRegular.plusCircle,
                    key: ValueKey(picked),
                    size: 22,
                    color: picked ? NfColors.accent : NfColors.text2,
                  ),
                ),
                const SizedBox(width: 6),
              ],
            ),
          ),
        ),
      );
    },
  );
}
