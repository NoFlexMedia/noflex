// SPDX-License-Identifier: AGPL-3.0-only
//
// A title outside the library, laid out as a library title's page is: the
// backdrop, poster, what it is, its cast and seasons, with Request in place
// of Play. A series' seasons, and a film's collection, are drawn here for a
// library title's page too, to show what's missing.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/discover_list.req.gql.dart';
import '../../graphql/queries/__generated__/discover_season.data.gql.dart';
import '../../graphql/queries/__generated__/discover_season.req.gql.dart';
import '../../graphql/queries/__generated__/discover_title.data.gql.dart';
import '../../graphql/queries/__generated__/discover_title.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/discover_season_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/provider_credits.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../utils/images.dart';
import '../../widgets/ambient_glow.dart';
import '../../widgets/artwork.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/person_photo.dart';
import '../../widgets/poster_flight.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import '../detail/attributions.dart';
import 'discover_widgets.dart';
import 'person_screen.dart';
import 'requests.dart';

typedef DiscoverTitle = GDiscoverTitleData_discoverTitle;

const _wideWidth = 760.0;

class DiscoverTitleScreen extends StatefulWidget {
  const DiscoverTitleScreen({super.key, required this.seed, this.flight});

  /// What the card that opened it knew, drawn until the page arrives.
  final Discovered seed;
  final PosterFlight? flight;

  @override
  State<DiscoverTitleScreen> createState() => _DiscoverTitleScreenState();
}

class _DiscoverTitleScreenState extends State<DiscoverTitleScreen> {
  late final Query<GDiscoverTitleData, dynamic> _query;
  final _similar = signal<List<Discovered>>(const []);
  final _expanded = signal(false);
  late final void Function() _stopSimilar;

  @override
  void initState() {
    super.initState();
    _query = Query(
      getIt<GraphqlService>().client,
      GDiscoverTitleReq(
        (b) => b.vars
          ..kind = widget.seed.kind
          ..ids = idInputs(widget.seed.externalIds),
      ),
    );
    getIt<RequestsService>().ensureWatchlist();
    // Like this, from the provider: read once the page is up, not before.
    var asked = false;
    _stopSimilar = effect(() {
      final title = _query.data.value?.discoverTitle;
      if (title == null || asked) return;
      asked = true;
      // The page's own ids, which may be more than the card that opened it
      // knew.
      final ids = externalIdsOf(title.item.externalIds);
      untracked(() => unawaited(_loadSimilar(ids)));
    });
  }

  Future<void> _loadSimilar(List<ExternalId> ids) async {
    try {
      final data = await getIt<GraphqlService>().run(
        GDiscoverListReq(
          (b) => b.vars
            ..kind = widget.seed.kind
            ..list = GDiscoverList.RECOMMENDED
            ..input.ids = idInputs(ids)
            ..page = 1,
        ),
      );
      if (mounted) {
        _similar.value = data.discover.items.map(Discovered.from).toList();
      }
    } on Exception {
      // A page without its recommendations is still the page.
    }
  }

  @override
  void dispose() {
    _stopSimilar();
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
        final title = _query.data.value?.discoverTitle;
        final item = title == null ? widget.seed : Discovered.from(title.item);
        final art = item.art;
        return Stack(
          fit: StackFit.expand,
          children: [
            AmbientGlow(url: pickImage(art.images, ArtKind.backdrop)),
            if (title == null)
              _query.error.value != null && !_query.loading.value
                  ? _failed()
                  : _TitleSkeleton(seed: widget.seed, flight: widget.flight)
            else
              _Page(
                title: title,
                item: item,
                flight: widget.flight,
                similar: _similar.value,
                expanded: _expanded,
              ),
          ],
        );
      },
    ),
  );

  Widget _failed() {
    final requests = getIt<RequestsService>();
    if (requests.status.value != null && !requests.enabled.value) {
      return NfState(
        icon: PhosphorIconsRegular.compass,
        title: 'Discover is off',
        message: 'Titles outside the library show only while an administrator has Discover turned on.',
        actionLabel: 'Go home',
        onAction: () => getIt<NavService>().selectTab(ShellTab.home),
      );
    }
    return NfState.error(
      title: 'Couldn’t open this title',
      message: _query.error.value.toString(),
      retry: _query.refetch,
    );
  }
}

/// The poster and the shape of the words to come.
class _TitleSkeleton extends StatelessWidget {
  const _TitleSkeleton({required this.seed, required this.flight});
  final Discovered seed;
  final PosterFlight? flight;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final wide = MediaQuery.sizeOf(context).width >= _wideWidth;
    final poster = SizedBox(
      width: wide ? 240 : 150,
      child: AspectRatio(
        aspectRatio: 2 / 3,
        child: PosterHero(
          tag: flight?.tag,
          work: seed.art,
          kind: ArtKind.poster,
          radius: NfRadii.l,
          previewWidth: flight?.width,
        ),
      ),
    );
    const lines = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        NfSkeleton(width: 120, height: 11, radius: NfRadii.xs),
        SizedBox(height: 14),
        NfSkeleton(width: 320, height: 34, radius: NfRadii.s),
        SizedBox(height: 14),
        NfSkeleton(width: 220, height: 14, radius: NfRadii.xs),
        SizedBox(height: 18),
        NfSkeleton(height: 60, radius: NfRadii.s),
        SizedBox(height: 18),
        NfSkeleton(width: 160, height: 50, radius: NfRadii.pill),
      ],
    );
    return ListView(
      physics: const NeverScrollableScrollPhysics(),
      padding: EdgeInsets.fromLTRB(
        gutter,
        MediaQuery.paddingOf(context).top + 72,
        gutter,
        0,
      ),
      children: [
        if (wide)
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              poster,
              const SizedBox(width: 40),
              const Expanded(child: lines),
            ],
          )
        else ...[
          poster,
          const SizedBox(height: 18),
          lines,
        ],
      ],
    );
  }
}

class _Page extends StatelessWidget {
  const _Page({
    required this.title,
    required this.item,
    required this.flight,
    required this.similar,
    required this.expanded,
  });

  final DiscoverTitle title;
  final Discovered item;
  final PosterFlight? flight;
  final List<Discovered> similar;
  final Signal<bool> expanded;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final gutter = context.gutter;
      final wide = constraints.maxWidth >= _wideWidth;
      final width = constraints.maxWidth;
      final poster = AspectRatio(
        aspectRatio: 2 / 3,
        child: PosterHero(
          tag: flight?.tag,
          work: item.art,
          kind: ArtKind.poster,
          radius: NfRadii.l,
          previewWidth: flight?.width,
        ),
      );
      final info = _Info(title: title, item: item, expanded: expanded);
      final credits = getIt<ProviderCredits>()..ensure();
      final credit = credits.byProvider.value[item.provider];
      final body = Rollout(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (item.isSeries)
              DiscoverSeasons(item: item, seasons: title.seasons.toList()),
            if (title.cast.isNotEmpty) _Cast(title: title),
            if (title.collection case final collection?)
              Franchise(
                name: collection.name,
                parts: collection.parts.map(Discovered.from).toList(),
              ),
            if (similar.isNotEmpty)
              DiscoverRail(title: 'More like this', items: similar),
            Padding(
              padding: EdgeInsets.symmetric(horizontal: gutter),
              child: WorkAttributions(credits: [?credit]),
            ),
          ],
        ),
      );
      if (!wide) {
        final top = MediaQuery.paddingOf(context).top;
        return ListView(
          padding: const EdgeInsets.only(bottom: 40),
          children: [
            Stack(
              children: [
                SizedBox(
                  height: 300 + top,
                  width: double.infinity,
                  child: ShaderMask(
                    shaderCallback: (rect) => const LinearGradient(
                      begin: Alignment.topCenter,
                      end: Alignment.bottomCenter,
                      colors: [Color(0x99FFFFFF), Colors.transparent],
                    ).createShader(rect),
                    blendMode: BlendMode.dstIn,
                    child: Artwork(
                      work: item.art,
                      kind: ArtKind.backdrop,
                      radius: 0,
                    ),
                  ),
                ),
                Padding(
                  padding: EdgeInsets.fromLTRB(gutter, top + 64, gutter, 0),
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      SizedBox(width: 150, child: poster),
                      const SizedBox(height: 18),
                      info,
                    ],
                  ),
                ),
              ],
            ),
            body,
          ],
        );
      }
      final posterWidth = (width * 0.2).clamp(180.0, 290.0);
      return SingleChildScrollView(
        child: Stack(
          clipBehavior: Clip.none,
          children: [
            Positioned(
              top: 0,
              left: 0,
              right: 0,
              height: (constraints.maxHeight * 0.78).clamp(0.0, 820.0),
              child: _Banner(item: item),
            ),
            Padding(
              padding: EdgeInsets.only(
                top: MediaQuery.paddingOf(context).top + 72,
                bottom: 40,
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  Padding(
                    padding: EdgeInsets.symmetric(horizontal: gutter),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        SizedBox(width: posterWidth, child: poster),
                        SizedBox(width: (width * 0.04).clamp(24.0, 56.0)),
                        Expanded(
                          child: Align(
                            alignment: Alignment.topLeft,
                            child: ConstrainedBox(
                              constraints: const BoxConstraints(maxWidth: 860),
                              child: info,
                            ),
                          ),
                        ),
                      ],
                    ),
                  ),
                  body,
                ],
              ),
            ),
          ],
        ),
      );
    },
  );
}

class _Banner extends StatelessWidget {
  const _Banner({required this.item});
  final Discovered item;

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
          child: Artwork(work: item.art, kind: ArtKind.backdrop, radius: 0),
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

const _holding = {
  GLibraryAvailability.FULL: 'In your library',
  GLibraryAvailability.PARTIAL: 'Partly in your library',
  GLibraryAvailability.NONE: 'Not in your library',
};

class _Info extends StatelessWidget {
  const _Info({
    required this.title,
    required this.item,
    required this.expanded,
  });

  final DiscoverTitle title;
  final Discovered item;
  final Signal<bool> expanded;

  @override
  Widget build(BuildContext context) {
    final series = item.isSeries;
    final seasons = title.seasons.where((s) => s.number > 0).length;
    final parts = [
      if (item.year != null) '${item.year}',
      runtime(title.runtimeMs),
      if (series && seasons > 0)
        '$seasons ${seasons == 1 ? 'season' : 'seasons'}',
      ?title.status,
    ].where((part) => part.isNotEmpty).join(' · ');
    // A creator who also directs is credited twice; name them once.
    final directors = <String, List<ExternalId>>{
      for (final person in title.crew)
        if (person.role == 'Director' || person.role == 'Creator')
          person.name: externalIdsOf(person.externalIds),
    };
    final held = title.availability;
    final heldColor = switch (held) {
      GLibraryAvailability.FULL => NfColors.success,
      GLibraryAvailability.PARTIAL => NfColors.accent,
      _ => NfColors.text3,
    };
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text.rich(
          TextSpan(
            style: NfType.eyebrow,
            children: [
              TextSpan(text: '${series ? 'SERIES' : 'FILM'} · '),
              TextSpan(
                text: (_holding[held] ?? '').toUpperCase(),
                style: NfType.eyebrow.copyWith(color: heldColor),
              ),
            ],
          ),
        ),
        const SizedBox(height: 8),
        Text(item.title, style: NfType.display),
        if (item.originalTitle case final original?
            when original != item.title) ...[
          const SizedBox(height: 4),
          Text(original, style: nfText(15, color: NfColors.text3)),
        ],
        const SizedBox(height: 10),
        Wrap(
          spacing: 12,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            if (item.rating case final rating? when rating > 0)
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
                    rating.toStringAsFixed(1),
                    style: nfText(14, weight: 600, color: NfColors.warning),
                  ),
                ],
              ),
            if (parts.isNotEmpty)
              Text(
                parts,
                style: nfText(14, weight: 550, color: NfColors.text2),
              ),
            if (title.certification case final rating? when rating.isNotEmpty)
              NfChip(
                rating,
                shape: NfChipShape.square,
                look: NfChipLook.outline,
              ),
          ],
        ),
        if (item.genres.isNotEmpty) ...[
          const SizedBox(height: 6),
          Text(
            item.genres.join(' · '),
            style: nfText(13.5, color: NfColors.text3),
          ),
        ],
        if (title.tagline case final tagline? when tagline.isNotEmpty) ...[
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
        if (item.overview case final overview? when overview.isNotEmpty) ...[
          const SizedBox(height: 10),
          SignalBuilder(
            builder: (context) => InkWell(
              onTap: () => expanded.value = !expanded.value,
              child: AnimatedSize(
                duration: MediaQuery.disableAnimationsOf(context)
                    ? Duration.zero
                    : NfMotion.base,
                alignment: Alignment.topCenter,
                child: Text(
                  overview,
                  maxLines: expanded.value ? null : 4,
                  overflow: expanded.value
                      ? TextOverflow.visible
                      : TextOverflow.ellipsis,
                  style: NfType.bodyMuted,
                ),
              ),
            ),
          ),
        ],
        if (directors.isNotEmpty) ...[
          const SizedBox(height: 10),
          Wrap(
            children: [
              Text(
                series ? 'Created by ' : 'Directed by ',
                style: nfText(14, color: NfColors.text3),
              ),
              for (final (index, MapEntry(key: name, value: ids))
                  in directors.entries.indexed) ...[
                if (index > 0)
                  Text(', ', style: nfText(14, color: NfColors.text3)),
                if (ids.isEmpty)
                  Text(name, style: nfText(14, color: NfColors.text2))
                else
                  InkWell(
                    onTap: () => openPerson(ids: ids, name: name),
                    child: Text(
                      name,
                      style: nfText(14, weight: 550, color: NfColors.text),
                    ),
                  ),
              ],
            ],
          ),
        ],
        const SizedBox(height: 18),
        _Actions(title: title, item: item),
        if (title.nextAirDate case final next?) ...[
          const SizedBox(height: 14),
          Text(
            'Next episode ${formatDate(DateTime.tryParse(next))}',
            style: NfType.caption,
          ),
        ],
        if (title.studios.isNotEmpty) ...[
          const SizedBox(height: 6),
          Text(title.studios.join(' · '), style: NfType.caption),
        ],
      ],
    );
  }
}

class _Actions extends SignalWidget {
  const _Actions({required this.title, required this.item});
  final DiscoverTitle title;
  final Discovered item;

  /// Where the request came from, in My requests' words.
  static String _asked(Request request) {
    if (!request.mine) return 'Someone asked for this';
    if (request.onBehalf) return 'Requested for you by an administrator';
    if (request.origin == GRequestOrigin.WATCHLIST) {
      return 'From your Watchlist';
    }
    return 'You asked for this';
  }

  Future<void> _copyTrailer(String url) async {
    await Clipboard.setData(ClipboardData(text: url));
    getIt<ToastService>().show('Trailer link copied');
  }

  @override
  Widget build(BuildContext context) {
    final requests = getIt<RequestsService>();
    final request = requests.requestFor(item);
    final saved = requests.discoveredSaved(item);
    final series = item.isSeries;
    final work = item.work;
    final requestable =
        requests.canRequest(item.kind) &&
        title.availability != GLibraryAvailability.FULL;
    final available =
        request?.status == GRequestStatus.AVAILABLE ||
        request?.status == GRequestStatus.PARTIALLY_AVAILABLE;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        if (request != null) ...[
          Wrap(
            spacing: 10,
            runSpacing: 8,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              NfStatusChip.request(
                request.status.name,
                progress: request.progress,
                size: NfChipSize.regular,
              ),
              Text(
                '${_asked(request)}'
                '${available ? '. It plays in your library now.' : '. We’ll let you know when it’s ready.'}',
                style: NfType.small,
              ),
              if (request.canCancel)
                NfButton(
                  label: 'Withdraw',
                  style: NfButtonStyle.ghost,
                  size: NfButtonSize.small,
                  onPressed: () => unawaited(requests.cancel(request)),
                ),
            ],
          ),
          const SizedBox(height: 14),
        ],
        Wrap(
          spacing: 10,
          runSpacing: 10,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            if (work != null)
              NfButton(
                label: 'Watch in your library',
                style: NfButtonStyle.light,
                size: NfButtonSize.large,
                icon: const Icon(PhosphorIconsFill.play),
                onPressed: () => openWork(work),
              ),
            if (request != null && series && requestable)
              NfButton(
                label: 'Request more',
                style: NfButtonStyle.glass,
                icon: const Icon(PhosphorIconsBold.plus),
                onPressed: () => unawaited(requests.openRequest(item)),
              )
            else if (request == null && requestable)
              NfButton(
                label: 'Request',
                style: NfButtonStyle.primary,
                size: NfButtonSize.large,
                icon: const Icon(PhosphorIconsBold.plus),
                onPressed: () => unawaited(requests.openRequest(item)),
              ),
            NfIconButton.glass(
              icon: saved
                  ? PhosphorIconsFill.bookmarkSimple
                  : PhosphorIconsRegular.bookmarkSimple,
              color: saved ? NfColors.accent : NfColors.text,
              label: saved ? 'Remove from watchlist' : 'Add to watchlist',
              onPressed: () => unawaited(requests.toggleDiscovered(item)),
            ),
            if (title.trailerUrl case final trailer?)
              NfButton(
                label: 'Copy trailer link',
                style: NfButtonStyle.ghost,
                icon: const Icon(PhosphorIconsRegular.filmSlate),
                onPressed: () => unawaited(_copyTrailer(trailer)),
              ),
          ],
        ),
        if (request == null && work == null && !requests.canRequest(item.kind))
          Padding(
            padding: const EdgeInsets.only(top: 10),
            child: Text(
              requests.status.value?.acquisition ?? false
                  ? 'You can’t request ${series ? 'series' : 'films'} here.'
                  : 'Requests aren’t set up on this server.',
              style: NfType.caption,
            ),
          ),
      ],
    );
  }
}

class _Cast extends StatelessWidget {
  const _Cast({required this.title});
  final DiscoverTitle title;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final cast = title.cast.take(30).toList();
    return Padding(
      padding: const EdgeInsets.only(top: 28),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Padding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            child: const NfSectionHead('Cast'),
          ),
          const SizedBox(height: 10),
          SizedBox(
            height: 132,
            child: ListView.separated(
              scrollDirection: Axis.horizontal,
              padding: EdgeInsets.symmetric(horizontal: gutter),
              itemCount: cast.length,
              separatorBuilder: (_, _) => const SizedBox(width: 10),
              itemBuilder: (_, index) {
                final person = cast[index];
                final ids = externalIdsOf(person.externalIds);
                return SizedBox(
                  width: 96,
                  child: RolloutItem(
                    index: index,
                    child: InkWell(
                      borderRadius: BorderRadius.circular(NfRadii.m),
                      onTap: ids.isEmpty
                          ? null
                          : () => openPerson(ids: ids, name: person.name),
                      child: Column(
                        children: [
                          PersonPhoto(
                            name: person.name,
                            url: person.photoUrl,
                            size: 76,
                          ),
                          const SizedBox(height: 8),
                          Text(
                            person.name,
                            maxLines: 1,
                            overflow: TextOverflow.ellipsis,
                            textAlign: TextAlign.center,
                            style: nfText(13.5, weight: 600),
                          ),
                          if (person.role case final role?)
                            Text(
                              role,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              textAlign: TextAlign.center,
                              style: NfType.caption,
                            ),
                        ],
                      ),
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

/// A film's collection, every part marked as in the library or not; nothing
/// for a collection of one.
class Franchise extends StatelessWidget {
  const Franchise({
    super.key,
    required this.name,
    required this.parts,
    this.inset = true,
  });

  final String name;
  final List<Discovered> parts;

  /// Whether it brings the window's gutter, rather than sitting in a page's.
  final bool inset;

  @override
  Widget build(BuildContext context) {
    if (parts.length < 2) return const SizedBox.shrink();
    final held = parts.where((part) => part.work != null).length;
    return DiscoverRail(
      inset: inset,
      title: name,
      eyebrow: held == parts.length
          ? 'All in your library'
          : '$held of ${parts.length} in your library',
      items: parts,
    );
  }
}

/// A series' seasons as its discovery provider lists them, each saying how
/// much of it the library holds, with Request for what's missing. [missing]
/// lists only seasons the library lacks some of, for a library series' page.
class DiscoverSeasons extends StatefulWidget {
  const DiscoverSeasons({
    super.key,
    required this.item,
    required this.seasons,
    this.missing = false,
    this.inset = true,
  });

  final Discovered item;
  final List<GDiscoverSeasonFields> seasons;
  final bool missing;

  /// Whether it brings the window's gutter, rather than sitting in a page's.
  final bool inset;

  @override
  State<DiscoverSeasons> createState() => _DiscoverSeasonsState();
}

typedef _Episodes = ({
  bool loading,
  List<GDiscoverSeasonData_discoverSeason_episodes> list,
  String? error,
});

class _DiscoverSeasonsState extends State<DiscoverSeasons> {
  final _open = signal<int?>(null);
  final _episodes = signal<Map<int, _Episodes>>(const {});

  Future<void> _toggle(GDiscoverSeasonFields season) async {
    final number = season.number;
    _open.value = _open.value == number ? null : number;
    if (_open.value == null || _episodes.value.containsKey(number)) return;
    final ids = widget.item.externalIds;
    if (ids.isEmpty) return;
    _episodes.value = {
      ..._episodes.value,
      number: (loading: true, list: const [], error: null),
    };
    try {
      final data = await getIt<GraphqlService>().run(
        GDiscoverSeasonReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.CacheFirst
            ..vars.series = idInputs(ids)
            ..vars.number = number,
        ),
      );
      if (!mounted) return;
      _episodes.value = {
        ..._episodes.value,
        number: (
          loading: false,
          list: data.discoverSeason.episodes.toList(),
          error: null,
        ),
      };
    } on Exception catch (cause) {
      if (!mounted) return;
      _episodes.value = {
        ..._episodes.value,
        number: (loading: false, list: const [], error: cause.toString()),
      };
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final requests = getIt<RequestsService>();
      final item = widget.item;
      final seasons = [
        for (final season in widget.seasons)
          if ((season.number > 0 || season.episodeCount > 0) &&
              (!widget.missing ||
                  season.availability != GLibraryAvailability.FULL))
            season,
      ];
      if (seasons.isEmpty) return const SizedBox.shrink();
      final request = requests.requestFor(item);
      // A whole-series request covers every season; one naming seasons
      // covers those.
      bool requested(int number) =>
          request != null &&
          (request.seasons.isEmpty || request.seasons.contains(number));
      final requestable = requests.canRequest(GWorkKind.SERIES);
      return Padding(
        padding: EdgeInsets.fromLTRB(
          widget.inset ? context.gutter : 0,
          28,
          widget.inset ? context.gutter : 0,
          0,
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            NfSectionHead(
              widget.missing ? 'Missing from your library' : 'Seasons',
              trailing: widget.missing && requestable && request == null
                  ? NfButton(
                      label: 'Request what’s missing',
                      size: NfButtonSize.small,
                      icon: const Icon(PhosphorIconsBold.plus),
                      onPressed: () => unawaited(
                        requests.openRequest(
                          item,
                          seasons: [for (final s in seasons) s.number],
                        ),
                      ),
                    )
                  : null,
            ),
            const SizedBox(height: 8),
            for (final (index, season) in seasons.indexed)
              RolloutItem(
                index: index,
                child: _SeasonRow(
                  season: season,
                  open: _open.value == season.number,
                  episodes: _episodes.value[season.number],
                  requested: requested(season.number),
                  requestable: requestable,
                  onToggle: () => unawaited(_toggle(season)),
                  onRequest: () => unawaited(
                    requests.openRequest(item, seasons: [season.number]),
                  ),
                ),
              ),
          ],
        ),
      );
    },
  );
}

class _SeasonRow extends StatelessWidget {
  const _SeasonRow({
    required this.season,
    required this.open,
    required this.episodes,
    required this.requested,
    required this.requestable,
    required this.onToggle,
    required this.onRequest,
  });

  final GDiscoverSeasonFields season;
  final bool open;
  final _Episodes? episodes;
  final bool requested;
  final bool requestable;
  final VoidCallback onToggle;
  final VoidCallback onRequest;

  String get _label => season.title.isNotEmpty
      ? season.title
      : season.number > 0
      ? 'Season ${season.number}'
      : 'Specials';

  /// How many episodes it takes to have it all: complete means every aired
  /// episode, so a season still airing can be whole.
  int get _whole => season.airedEpisodeCount ?? season.episodeCount;

  bool get _airing =>
      (season.airedEpisodeCount ?? season.episodeCount) < season.episodeCount;

  String get _holding {
    final count = season.episodeCount;
    final have = season.episodesInLibrary;
    return switch (season.availability) {
      GLibraryAvailability.FULL =>
        _airing ? 'All aired episodes in your library' : 'In your library',
      GLibraryAvailability.PARTIAL when _whole == 0 =>
        '$have ${have == 1 ? 'episode' : 'episodes'} in your library',
      GLibraryAvailability.PARTIAL =>
        '$have of $_whole ${_airing ? 'aired episodes' : 'episodes'} '
            'in your library',
      _ =>
        '$count ${count == 1 ? 'episode' : 'episodes'} · not in your library',
    };
  }

  @override
  Widget build(BuildContext context) {
    final have = season.availability == GLibraryAvailability.FULL;
    final year = DateTime.tryParse(season.airDate ?? '')?.year;
    final compact = context.windowClass.isCompact;
    final still = MediaQuery.disableAnimationsOf(context);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        InkWell(
          borderRadius: BorderRadius.circular(NfRadii.m),
          onTap: onToggle,
          child: Padding(
            padding: const EdgeInsets.symmetric(vertical: 8),
            child: Row(
              children: [
                if (!compact) ...[
                  SizedBox(
                    width: 48,
                    child: AspectRatio(
                      aspectRatio: 2 / 3,
                      child: Artwork(
                        work: WorkSummary(
                          id: 'season:${season.number}',
                          kind: 'SEASON',
                          libraryId: '',
                          title: _label,
                          images: [
                            if (season.posterUrl case final url?)
                              ArtImage('PRIMARY', url),
                          ],
                        ),
                        radius: NfRadii.s,
                      ),
                    ),
                  ),
                  const SizedBox(width: 14),
                ],
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text.rich(
                        TextSpan(
                          text: _label,
                          style: nfText(14.5, weight: 600),
                          children: [
                            if (year != null)
                              TextSpan(
                                text: ' · $year',
                                style: nfText(13, color: NfColors.text3),
                              ),
                          ],
                        ),
                      ),
                      const SizedBox(height: 2),
                      Row(
                        children: [
                          if (have) ...[
                            const Icon(
                              PhosphorIconsBold.check,
                              size: 12,
                              color: NfColors.success,
                            ),
                            const SizedBox(width: 4),
                          ],
                          Flexible(
                            child: Text(
                              _holding,
                              style: nfText(
                                12.5,
                                color: have ? NfColors.success : NfColors.text3,
                              ),
                            ),
                          ),
                        ],
                      ),
                      const SizedBox(height: 6),
                      SizedBox(
                        width: 160,
                        child: NfProgressBar(
                          value: _whole > 0
                              ? (season.episodesInLibrary / _whole).clamp(0, 1)
                              : 0,
                          height: 3,
                          color: have ? NfColors.success : NfColors.accent,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 8),
                if (!have && requested)
                  const NfChip('Requested', tone: ChipTone.progress)
                else if (!have && requestable)
                  NfButton(
                    label: 'Request',
                    size: NfButtonSize.small,
                    icon: const Icon(PhosphorIconsBold.plus),
                    onPressed: onRequest,
                  ),
                AnimatedRotation(
                  turns: open ? 0.5 : 0,
                  duration: still ? Duration.zero : NfMotion.base,
                  curve: NfMotion.easeOut,
                  child: NfIconButton(
                    icon: PhosphorIconsRegular.caretDown,
                    label: open
                        ? 'Hide episodes of $_label'
                        : 'Show episodes of $_label',
                    size: 36,
                    iconSize: 16,
                    onPressed: onToggle,
                  ),
                ),
              ],
            ),
          ),
        ),
        AnimatedSize(
          duration: still ? Duration.zero : NfMotion.base,
          curve: NfMotion.easeOut,
          alignment: Alignment.topCenter,
          child: open ? _episodeList() : const SizedBox(width: double.infinity),
        ),
      ],
    );
  }

  Widget _episodeList() {
    final shown = episodes;
    final children = <Widget>[];
    if (shown == null || shown.loading) {
      for (var i = 0; i < season.episodeCount.clamp(3, 4); i++) {
        children.add(
          const Padding(
            padding: EdgeInsets.only(bottom: 8),
            child: NfSkeleton(height: 36, radius: NfRadii.s),
          ),
        );
      }
    } else if (shown.error != null) {
      children.add(
        Text('Episodes didn’t load. ${shown.error}', style: NfType.caption),
      );
    } else {
      final now = DateTime.now();
      for (final episode in shown.list) {
        final aired = DateTime.tryParse(episode.airDate ?? '');
        final state = episode.inLibrary
            ? 'In your library'
            : aired == null || !aired.isAfter(now)
            ? 'Missing'
            : 'Not aired yet';
        children.add(
          Padding(
            padding: const EdgeInsets.symmetric(vertical: 6),
            child: Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                SizedBox(
                  width: 28,
                  child: Text(
                    '${episode.episode}',
                    style: nfText(
                      13,
                      color: NfColors.text3,
                      features: const [FontFeature.tabularFigures()],
                    ),
                  ),
                ),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Text(
                        episode.title,
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(
                          13.5,
                          weight: 550,
                          color: episode.inLibrary
                              ? NfColors.text
                              : NfColors.text2,
                        ),
                      ),
                      Text(
                        [
                          if (aired != null) formatDate(aired),
                          runtime(episode.runtimeMs),
                        ].where((p) => p.isNotEmpty).join(' · '),
                        style: NfType.caption,
                      ),
                    ],
                  ),
                ),
                const SizedBox(width: 8),
                Text(
                  state,
                  style: nfText(
                    12,
                    weight: 550,
                    color: episode.inLibrary
                        ? NfColors.success
                        : state == 'Missing'
                        ? NfColors.text2
                        : NfColors.text3,
                  ),
                ),
              ],
            ),
          ),
        );
      }
    }
    return Padding(
      padding: const EdgeInsets.fromLTRB(28, 2, 0, 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: children,
      ),
    );
  }
}
