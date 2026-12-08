// SPDX-License-Identifier: AGPL-3.0-only
//
// Which seasons of a series to ask for, and whether seasons still to come
// join them: the request sheet's, and an administrator's when changing one.

import 'package:material_ui/material_ui.dart';

import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/fragments/__generated__/discover_season_fields.data.gql.dart';
import '../../theme.dart';
import '../account/account_widgets.dart';
import '../admin/admin_widgets.dart';

/// One season as the picker lists it.
class SeasonChoice {
  const SeasonChoice({
    required this.number,
    this.title = '',
    this.episodeCount,
    this.airedEpisodeCount,
    this.episodesInLibrary = 0,
    this.availability = GLibraryAvailability.NONE,
  });

  SeasonChoice.of(GDiscoverSeasonFields season)
    : number = season.number,
      title = season.title,
      episodeCount = season.episodeCount,
      airedEpisodeCount = season.airedEpisodeCount,
      episodesInLibrary = season.episodesInLibrary,
      availability = season.availability;

  final int number;
  final String title;

  /// Null for a season the catalogue doesn't list.
  final int? episodeCount;

  /// How many have aired, when known: what having it all is counted against.
  final int? airedEpisodeCount;
  final int episodesInLibrary;
  final GLibraryAvailability availability;

  bool get inLibrary => availability == GLibraryAvailability.FULL;
}

/// Seasons worth listing: specials only when there's something of them to
/// ask for.
List<SeasonChoice> listedSeasons(Iterable<SeasonChoice> seasons) => [
  for (final season in seasons)
    if (season.number > 0 || !season.inLibrary) season,
];

/// The listed seasons "all" stands for: those the library doesn't hold.
List<int> wantedSeasons(List<SeasonChoice> listed) => [
  for (final season in listed)
    if (!season.inLibrary) season.number,
];

/// The seasons, "All seasons" above them, and the "Future seasons" switch.
/// [picked] counts only while [all] is off.
class SeasonPicker extends StatelessWidget {
  const SeasonPicker({
    super.key,
    required this.seasons,
    required this.all,
    required this.picked,
    required this.future,
    required this.onSeasons,
    required this.onFuture,
  });

  /// As [listedSeasons] gives them.
  final List<SeasonChoice> seasons;
  final bool all;
  final List<int> picked;
  final bool future;
  final void Function(bool all, List<int> picked) onSeasons;
  final ValueChanged<bool> onFuture;

  void _toggle(int number, List<int> wanted) {
    final base = all ? wanted : picked;
    onSeasons(
      false,
      base.contains(number)
          ? [
              for (final other in base)
                if (other != number) other,
            ]
          : ([...base, number]..sort()),
    );
  }

  @override
  Widget build(BuildContext context) {
    final wanted = wantedSeasons(seasons);
    final checked = all ? wanted : picked;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Text('Seasons', style: nfText(13, weight: 600, color: NfColors.text2)),
        const SizedBox(height: 4),
        AdminCheck(
          label: 'All seasons',
          detail: wanted.isNotEmpty && wanted.length < seasons.length
              ? 'the ${wanted.length} not in your library'
              : null,
          value: all,
          onChanged: (value) => onSeasons(value, const []),
        ),
        if (seasons.isEmpty)
          Padding(
            padding: const EdgeInsets.fromLTRB(28, 4, 0, 4),
            child: Text('No seasons are listed yet.', style: NfType.caption),
          ),
        ConstrainedBox(
          constraints: const BoxConstraints(maxHeight: 260),
          child: ListView(
            shrinkWrap: true,
            padding: const EdgeInsets.only(left: 24),
            children: [
              for (final season in seasons)
                _SeasonCheck(
                  season: season,
                  checked: checked.contains(season.number),
                  onTap: () => _toggle(season.number, wanted),
                ),
            ],
          ),
        ),
        const SizedBox(height: 6),
        AccountToggle(
          title: 'Future seasons',
          detail: 'Keep watching for seasons still to come.',
          value: future,
          onChanged: onFuture,
        ),
      ],
    );
  }
}

class _SeasonCheck extends StatelessWidget {
  const _SeasonCheck({
    required this.season,
    required this.checked,
    required this.onTap,
  });

  final SeasonChoice season;
  final bool checked;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final have = season.inLibrary;
    final name = season.title.isNotEmpty
        ? season.title
        : season.number > 0
        ? 'Season ${season.number}'
        : 'Specials';
    final count = season.episodeCount;
    final note = have
        ? 'In your library'
        : season.availability == GLibraryAvailability.PARTIAL
        ? '${season.episodesInLibrary} of '
              '${season.airedEpisodeCount ?? count} in your library'
        : count == null
        ? null
        : '$count ${count == 1 ? 'episode' : 'episodes'}';
    return Opacity(
      opacity: have ? 0.6 : 1,
      child: AdminCheck(
        label: name,
        detail: note,
        value: have || checked,
        onChanged: have ? null : (_) => onTap(),
      ),
    );
  }
}
