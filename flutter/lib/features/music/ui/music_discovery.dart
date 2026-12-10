// SPDX-License-Identifier: AGPL-3.0-only
//
// Finding something to play: the mixes made from the listener's listening,
// library radio, deep cuts and random albums, stations by genre, mood,
// style and decade, Sonic Adventure (a journey
// between two tracks), Sonic Sage (music for a description) and the mix
// builder. Each starts
// a server queue; a station keeps itself going.

import 'dart:async';

import 'package:built_collection/built_collection.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/music_mixes.data.gql.dart';
import '../../../graphql/queries/__generated__/music_mixes.req.gql.dart';
import '../../../graphql/queries/__generated__/music_mixes.var.gql.dart';
import '../../../graphql/queries/__generated__/music_radio_facets.req.gql.dart';
import '../../../graphql/queries/__generated__/music_similar.data.gql.dart';
import '../../../graphql/queries/__generated__/music_similar.req.gql.dart';
import '../../../graphql/queries/__generated__/music_similar.var.gql.dart';
import '../../../graphql/queries/__generated__/music_track_search.req.gql.dart';
import '../../../graphql/query.dart';
import '../../../layout/window.dart';
import '../../../models/work.dart';
import '../../../services/graphql.dart';
import '../../../services/nav_service.dart';
import '../../../services/toast_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../../../widgets/nf_field.dart';
import '../../../widgets/nf_overlays.dart';
import '../music_models.dart';
import '../music_service.dart';
import '../offline/music_offline.dart';
import 'mix_builder.dart';
import 'music_widgets.dart';

/// One mix Home offers: a station, or a fixed list of tracks.
class MusicMix {
  const MusicMix({
    required this.key,
    required this.title,
    required this.subtitle,
    required this.artwork,
    this.radio,
    this.tracks = const [],
  });

  factory MusicMix.of(GMusicMixesData_musicMixes mix) => MusicMix(
    key: mix.key,
    title: mix.title,
    subtitle: mix.subtitle,
    artwork: [for (final work in mix.artwork) WorkSummary.fromCard(work)],
    radio: mix.radio == null
        ? null
        : radioSource(
            mix.radio!.kind,
            seed: mix.radio!.seed,
            value: mix.radio!.value,
            seeds: mix.radio!.seeds?.toList(),
          ),
    tracks: mix.tracks.toList(),
  );

  final String key;
  final String title;
  final String subtitle;
  final List<WorkSummary> artwork;

  /// The station it plays; null for [tracks].
  final GPlayQueueSourceInput? radio;
  final List<String> tracks;

  GPlayQueueSourceInput get source => radio ?? worksSource(tracks);
}

/// Mixes for the listener, freshest first, as a rail of covers.
class MixesRail extends StatefulWidget {
  const MixesRail({super.key});

  @override
  State<MixesRail> createState() => _MixesRailState();
}

class _MixesRailState extends State<MixesRail> {
  late final _query = Query<GMusicMixesData, GMusicMixesVars>(
    getIt<GraphqlService>().client,
    GMusicMixesReq((b) => b..fetchPolicy = FetchPolicy.CacheAndNetwork),
  );

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final mixes = [
        for (final mix in [...?_query.data.value?.musicMixes])
          if (mix.radio != null || mix.tracks.isNotEmpty) MusicMix.of(mix),
      ];
      if (mixes.isEmpty) return const SizedBox.shrink();
      return MusicRail(
        title: 'Mixes for you',
        children: [for (final mix in mixes) MixCard(mix: mix)],
      );
    },
  );
}

class MixCard extends StatelessWidget {
  const MixCard({super.key, required this.mix});
  final MusicMix mix;

  @override
  Widget build(BuildContext context) {
    final music = getIt<MusicService>();
    return MusicCard(
      work: mix.artwork.firstOrNull ?? _blank,
      art: MixArt(works: mix.artwork),
      playing: false,
      title: mix.title,
      subtitle: mix.subtitle,
      onTap: () => unawaited(music.playSource(mix.source, label: mix.key)),
      onMenu: () => unawaited(_mixMenu(mix)),
    );
  }
}

const _blank = WorkSummary(id: '', kind: 'ALBUM', libraryId: '', title: '');

enum _MixAct { play, download }

Future<void> _mixMenu(MusicMix mix) async {
  final choice = await pickOption<_MixAct>(
    title: mix.title,
    subtitle: mix.subtitle,
    options: [
      const NfOption(
        _MixAct.play,
        'Play',
        leading: Icon(PhosphorIconsFill.play, size: 18),
      ),
      NfOption(
        _MixAct.download,
        mix.radio != null ? 'Download hours of it' : 'Download',
        leading: const Icon(PhosphorIconsRegular.downloadSimple, size: 18),
      ),
    ],
  );
  switch (choice) {
    case null:
      return;
    case _MixAct.play:
      await getIt<MusicService>().playSource(mix.source, label: mix.key);
    case _MixAct.download:
      final offline = getIt<MusicOffline>();
      if (mix.radio != null) {
        await offline.downloadStationPicking(mix.radio!, mix.title);
      } else {
        await offline.keepWorks(mix.tracks, title: mix.title, key: mix.key);
      }
  }
}

/// Up to four covers, two by two; one fills the square.
class MixArt extends StatelessWidget {
  const MixArt({super.key, required this.works});
  final List<WorkSummary> works;

  @override
  Widget build(BuildContext context) {
    if (works.length < 4) {
      return works.isEmpty
          ? const AspectRatio(
              aspectRatio: 1,
              child: ColoredBox(
                color: NfColors.surface2,
                child: Icon(
                  PhosphorIconsRegular.radio,
                  color: NfColors.text3,
                  size: 36,
                ),
              ),
            )
          : MusicArt(work: works.first, radius: NfRadii.m);
    }
    return ClipRRect(
      borderRadius: BorderRadius.circular(NfRadii.m),
      child: AspectRatio(
        aspectRatio: 1,
        child: Column(
          children: [
            for (final row in [works.sublist(0, 2), works.sublist(2, 4)])
              Expanded(
                child: Row(
                  children: [
                    for (final work in row)
                      Expanded(child: MusicArt(work: work, radius: 0)),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

// ---- sounds like ----------------------------------------------------------------

/// What sounds most like an album ("More like this") or an artist
/// ("Similar artists"), as the sonic analysis hears it; nothing until it
/// has.
class SimilarRail extends StatefulWidget {
  const SimilarRail({
    super.key,
    required this.workId,
    required this.title,
    this.inset,
  });
  final String workId;
  final String title;
  final double? inset;

  @override
  State<SimilarRail> createState() => _SimilarRailState();
}

class _SimilarRailState extends State<SimilarRail> {
  late final _query = Query<GMusicSimilarData, GMusicSimilarVars>(
    getIt<GraphqlService>().client,
    GMusicSimilarReq((b) => b..vars.id = widget.workId),
  );

  @override
  void dispose() {
    _query.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final similar = [...?_query.data.value?.work?.similar];
      if (similar.isEmpty) return const SizedBox.shrink();
      return MusicRail(
        title: widget.title,
        inset: widget.inset,
        children: [
          for (final node in similar)
            if (node.kind == GWorkKind.ARTIST)
              ArtistCard(artist: WorkSummary.fromCard(node))
            else
              AlbumCard(album: MusicAlbum.of(node)),
        ],
      );
    },
  );
}

/// Keeps a work on the device, or lets it go: the pages' Download button.
class DownloadButton extends StatelessWidget {
  const DownloadButton({super.key, required this.work, this.label});
  final WorkSummary work;
  final String? label;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final offline = getIt<MusicOffline>();
      final source = offline.sourceFor(work.id);
      final busy = offline.keeping.value.any((key) => key.endsWith(work.id));
      if (source == null) {
        return NfButton(
          label: label ?? 'Download',
          busy: busy,
          icon: const Icon(PhosphorIconsRegular.downloadSimple, size: 16),
          onPressed: offline.online.value
              ? () => unawaited(offline.keepWork(work))
              : null,
        );
      }
      final progress = offline.progressOf(source.key);
      final done = progress.done >= progress.total;
      return NfButton(
        label: done
            ? 'Downloaded'
            : 'Downloading ${progress.done}/${progress.total}',
        icon: Icon(
          done
              ? PhosphorIconsFill.checkCircle
              : PhosphorIconsRegular.downloadSimple,
          size: 16,
        ),
        onPressed: () => unawaited(() async {
          final sure = await confirmAction(
            title: 'Remove “${work.title}” from this device?',
            message: 'It stays in your library to stream.',
            confirmLabel: 'Remove',
          );
          if (sure) await offline.removeSource(source.key);
        }()),
      );
    },
  );
}

// ---- radio ------------------------------------------------------------------

/// Stations to start, and the two sonic journeys: Home's Radio section.
class RadioSection extends StatelessWidget {
  const RadioSection({super.key});

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final music = getIt<MusicService>();
    Widget chip(String label, IconData icon, VoidCallback onTap) => Padding(
      padding: const EdgeInsets.only(right: 8, bottom: 8),
      child: NfChip(label, icon: icon, size: NfChipSize.regular, onTap: onTap),
    );
    return Padding(
      padding: EdgeInsets.fromLTRB(gutter, 22, gutter, 0),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text('Radio', style: nfText(18, weight: 650)),
          const SizedBox(height: 10),
          Wrap(
            children: [
              chip(
                'Library radio',
                PhosphorIconsRegular.radio,
                () => unawaited(
                  music.playSource(
                    radioSource(GRadioKind.LIBRARY),
                    label: 'radio:library',
                  ),
                ),
              ),
              chip(
                'Deep cuts',
                PhosphorIconsRegular.shovel,
                () => unawaited(
                  music.playSource(
                    radioSource(GRadioKind.DEEP_CUTS),
                    label: 'radio:deep-cuts',
                  ),
                ),
              ),
              chip(
                'Random albums',
                PhosphorIconsRegular.vinylRecord,
                () => unawaited(
                  music.playSource(
                    radioSource(GRadioKind.RANDOM_ALBUM),
                    label: 'radio:random-album',
                  ),
                ),
              ),
              chip(
                'Genres',
                PhosphorIconsRegular.guitar,
                () => unawaited(_pickStation(GWorkFacet.GENRE)),
              ),
              chip(
                'Moods',
                PhosphorIconsRegular.smiley,
                () => unawaited(_pickStation(GWorkFacet.MOOD)),
              ),
              chip(
                'Styles',
                PhosphorIconsRegular.sparkle,
                () => unawaited(_pickStation(GWorkFacet.STYLE)),
              ),
              chip(
                'Decades',
                PhosphorIconsRegular.calendarBlank,
                () => unawaited(_pickDecade()),
              ),
              chip(
                'Time travel',
                PhosphorIconsRegular.clockCounterClockwise,
                () => unawaited(
                  music.playSource(
                    radioSource(GRadioKind.TIME_TRAVEL),
                    label: 'radio:time',
                  ),
                ),
              ),
            ],
          ),
          const SizedBox(height: 6),
          Wrap(
            spacing: 10,
            runSpacing: 10,
            children: [
              NfButton(
                label: 'Sonic Adventure',
                icon: const Icon(PhosphorIconsRegular.path, size: 16),
                onPressed: () => unawaited(openSonicAdventure()),
              ),
              NfButton(
                label: 'Sonic Sage',
                icon: const Icon(PhosphorIconsRegular.magicWand, size: 16),
                onPressed: () => unawaited(openSonicSage()),
              ),
              NfButton(
                label: 'Mix builder',
                icon: const Icon(
                  PhosphorIconsRegular.circlesThreePlus,
                  size: 16,
                ),
                onPressed: () => unawaited(openMixBuilder()),
              ),
            ],
          ),
        ],
      ),
    );
  }
}

GRadioKind _kindFor(GWorkFacet facet) => switch (facet) {
  GWorkFacet.MOOD => GRadioKind.MOOD,
  GWorkFacet.STYLE => GRadioKind.STYLE,
  _ => GRadioKind.GENRE,
};

String _facetTitle(GWorkFacet facet) => switch (facet) {
  GWorkFacet.MOOD => 'Mood radio',
  GWorkFacet.STYLE => 'Style radio',
  _ => 'Genre radio',
};

/// The values [facet] takes in the music libraries, most common first.
Future<List<({String value, String label})>> musicFacetValues(
  GWorkFacet facet,
) async {
  final data = await getIt<GraphqlService>().run(
    GMusicRadioFacetsReq((b) => b..fetchPolicy = FetchPolicy.CacheFirst),
  );
  final found = data.workFacets.where((f) => f.facet == facet).firstOrNull;
  return [
    for (final value in [...?found?.Gvalues])
      (value: value.value, label: value.label),
  ];
}

Future<void> _pickStation(GWorkFacet facet) async {
  final values = await getIt<ToastService>().attempt(
    () => musicFacetValues(facet),
  );
  if (values == null) return;
  if (values.isEmpty) {
    getIt<ToastService>().show('Nothing in your music is tagged that way yet.');
    return;
  }
  final choice = await pickOption<String>(
    title: _facetTitle(facet),
    options: [
      for (final value in values.take(60)) NfOption(value.value, value.label),
    ],
  );
  if (choice == null) return;
  await getIt<MusicService>().playSource(
    radioSource(_kindFor(facet), value: choice),
    label: 'radio:$choice',
  );
}

Future<void> _pickDecade() async {
  final now = DateTime.now().year;
  final decades = [for (var d = now ~/ 10 * 10; d >= 1950; d -= 10) d];
  final choice = await pickOption<int>(
    title: 'Decade radio',
    options: [for (final decade in decades) NfOption(decade, '${decade}s')],
  );
  if (choice == null) return;
  await getIt<MusicService>().playSource(
    radioSource(GRadioKind.DECADE, value: '$choice'),
    label: 'radio:$choice',
  );
}

// ---- Sonic Sage ---------------------------------------------------------------

/// "Describe what you want to hear": a queue from the words.
Future<void> openSonicSage() =>
    getIt<NavService>().openSheet<void>((_) => const _SageSheet());

class _SageSheet extends StatefulWidget {
  const _SageSheet();

  @override
  State<_SageSheet> createState() => _SageSheetState();
}

class _SageSheetState extends State<_SageSheet> {
  final _text = TextEditingController();
  final _ready = signal(false);

  static const _ideas = [
    'Late-night 90s trip hop',
    'Bright acoustic songs for a Sunday morning',
    'Driving synthwave',
    'Quiet piano to read to',
  ];

  @override
  void dispose() {
    _text.dispose();
    super.dispose();
  }

  void _go(String text) {
    final words = text.trim();
    if (words.isEmpty) return;
    Navigator.of(context).pop();
    unawaited(
      getIt<MusicService>().playSource(sageSource(words), label: 'sage'),
    );
  }

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.only(
      bottom: context.windowClass.isCompact
          ? MediaQuery.viewInsetsOf(context).bottom
          : 0,
    ),
    child: SafeArea(
      top: false,
      child: SingleChildScrollView(
        padding: const EdgeInsets.all(22),
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            Text('Sonic Sage', style: NfType.sectionTitle),
            const SizedBox(height: 4),
            Text(
              'Describe what you want to hear, and Sage finds it in your '
              'music by how it sounds.',
              style: NfType.small,
            ),
            const SizedBox(height: 16),
            NfField(
              controller: _text,
              voice: true,
              hint: 'Describe what you want to hear',
              autofocus: true,
              maxLines: 2,
              textInputAction: TextInputAction.go,
              onChanged: (value) => _ready.value = value.trim().isNotEmpty,
              onSubmitted: _go,
            ),
            const SizedBox(height: 12),
            Wrap(
              spacing: 6,
              runSpacing: 6,
              children: [
                for (final idea in _ideas)
                  NfChip(
                    idea,
                    size: NfChipSize.regular,
                    onTap: () => _go(idea),
                  ),
              ],
            ),
            const SizedBox(height: 18),
            Align(
              alignment: Alignment.centerRight,
              child: SignalBuilder(
                builder: (context) => NfButton(
                  label: 'Play',
                  style: NfButtonStyle.primary,
                  icon: const Icon(PhosphorIconsFill.play, size: 14),
                  onPressed: _ready.value ? () => _go(_text.text) : null,
                ),
              ),
            ),
          ],
        ),
      ),
    ),
  );
}

// ---- Sonic Adventure ------------------------------------------------------------

/// Pick a start and an end track; the server finds the way between them.
Future<void> openSonicAdventure({MusicTrack? from}) => getIt<NavService>()
    .openSheet<void>((_) => _AdventureSheet(from: from), wide: true);

class _AdventureSheet extends StatefulWidget {
  const _AdventureSheet({this.from});
  final MusicTrack? from;

  @override
  State<_AdventureSheet> createState() => _AdventureSheetState();
}

enum _End { from, to }

class _AdventureSheetState extends State<_AdventureSheet> {
  late final _from = signal<MusicTrack?>(widget.from);
  final _to = signal<MusicTrack?>(null);
  final _picking = signal<_End?>(null);
  final _steps = signal(12.0);
  final _results = signal<List<MusicTrack>>(const []);
  final _searching = signal(false);
  final _search = TextEditingController();
  Timer? _debounce;
  var _asked = 0;

  @override
  void initState() {
    super.initState();
    _picking.value = widget.from == null ? _End.from : _End.to;
  }

  @override
  void dispose() {
    _debounce?.cancel();
    _search.dispose();
    super.dispose();
  }

  void _typed(String text) {
    _debounce?.cancel();
    _debounce = Timer(const Duration(milliseconds: 300), () => _find(text));
  }

  Future<void> _find(String text) async {
    final words = text.trim();
    final asked = ++_asked;
    if (words.isEmpty) {
      _results.value = const [];
      return;
    }
    _searching.value = true;
    try {
      final data = await getIt<GraphqlService>().run(
        GMusicTrackSearchReq(
          (b) =>
              b.vars.rules = GWorkRuleGroupInputBuilder()
                ..rules = ListBuilder([
                  GWorkRuleInput(
                    (r) => r
                      ..facet = GWorkFacet.TITLE
                      ..Gvalues = ListBuilder([words]),
                  ),
                ]),
        ),
      );
      if (asked != _asked || !mounted) return;
      _results.value = [
        for (final node in data.works.nodes) MusicTrack.of(node),
      ];
    } on Exception {
      if (asked == _asked) _results.value = const [];
    } finally {
      if (asked == _asked) _searching.value = false;
    }
  }

  void _choose(MusicTrack track) {
    batch(() {
      if (_picking.value == _End.from) {
        _from.value = track;
        _picking.value = _to.value == null ? _End.to : null;
      } else {
        _to.value = track;
        _picking.value = _from.value == null ? _End.from : null;
      }
      _results.value = const [];
    });
    _search.clear();
  }

  void _go() {
    final from = _from.value;
    final to = _to.value;
    if (from == null || to == null) return;
    Navigator.of(context).pop();
    unawaited(
      getIt<MusicService>().playSource(
        adventureSource(from.id, to.id, steps: _steps.value.round()),
        label: 'adventure',
      ),
    );
  }

  Widget _end(_End end, String label, MusicTrack? track) => SignalBuilder(
    builder: (context) {
      final on = _picking.value == end;
      return Material(
        color: on ? NfColors.accentSoft : NfColors.surface2,
        borderRadius: BorderRadius.circular(NfRadii.m),
        child: InkWell(
          borderRadius: BorderRadius.circular(NfRadii.m),
          onTap: () => _picking.value = end,
          child: Padding(
            padding: const EdgeInsets.all(10),
            child: Row(
              children: [
                if (track != null)
                  MusicArt(work: track.work, size: 40, radius: NfRadii.xs)
                else
                  const SizedBox.square(
                    dimension: 40,
                    child: Icon(
                      PhosphorIconsRegular.musicNote,
                      color: NfColors.text3,
                    ),
                  ),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(label, style: NfType.caption),
                      Text(
                        track?.title ?? 'Choose a track',
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(14, weight: 600),
                      ),
                      if (track != null && track.artistCredit.isNotEmpty)
                        Text(
                          track.artistCredit,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: NfType.caption,
                        ),
                    ],
                  ),
                ),
              ],
            ),
          ),
        ),
      );
    },
  );

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.only(
      bottom: context.windowClass.isCompact
          ? MediaQuery.viewInsetsOf(context).bottom
          : 0,
    ),
    child: SafeArea(
      top: false,
      child: SignalBuilder(
        builder: (context) {
          final picking = _picking.value;
          final results = _results.value;
          return SingleChildScrollView(
            padding: const EdgeInsets.all(22),
            child: Column(
              mainAxisSize: MainAxisSize.min,
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Text('Sonic Adventure', style: NfType.sectionTitle),
                const SizedBox(height: 4),
                Text(
                  'A journey from one track to another, through the music '
                  'that sounds like the way between them.',
                  style: NfType.small,
                ),
                const SizedBox(height: 16),
                _end(_End.from, 'From', _from.value),
                const SizedBox(height: 8),
                _end(_End.to, 'To', _to.value),
                if (picking != null) ...[
                  const SizedBox(height: 12),
                  NfField(
                    controller: _search,
                    voice: true,
                    autofocus: true,
                    hint: picking == _End.from
                        ? 'Find the first track'
                        : 'Find the last track',
                    prefixIcon: const Icon(
                      PhosphorIconsRegular.magnifyingGlass,
                      size: 18,
                    ),
                    onChanged: _typed,
                  ),
                  if (_searching.value && results.isEmpty)
                    const Padding(
                      padding: EdgeInsets.all(16),
                      child: Center(child: CircularProgressIndicator()),
                    ),
                  for (final track in results.take(8))
                    ListTile(
                      contentPadding: EdgeInsets.zero,
                      leading: MusicArt(
                        work: track.work,
                        size: 40,
                        radius: NfRadii.xs,
                      ),
                      title: Text(
                        track.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                      ),
                      subtitle: Text(
                        track.artistCredit,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: NfType.caption,
                      ),
                      onTap: () => _choose(track),
                    ),
                ],
                const SizedBox(height: 16),
                Text(
                  '${_steps.value.round()} tracks',
                  style: nfText(13.5, weight: 550),
                ),
                Slider(
                  value: _steps.value,
                  min: 5,
                  max: 30,
                  divisions: 25,
                  onChanged: (value) => _steps.value = value,
                ),
                const SizedBox(height: 8),
                Align(
                  alignment: Alignment.centerRight,
                  child: NfButton(
                    label: 'Start the journey',
                    style: NfButtonStyle.primary,
                    icon: const Icon(PhosphorIconsRegular.path, size: 16),
                    onPressed: _from.value != null && _to.value != null
                        ? _go
                        : null,
                  ),
                ),
              ],
            ),
          );
        },
      ),
    ),
  );
}
