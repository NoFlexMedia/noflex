// SPDX-License-Identifier: AGPL-3.0-only
//
// A person: who they are, and, with Discover on, everything they're credited
// on, each marked as in the library or not. Without it, what of theirs the
// library holds. A library person is their tag, which keeps who they are even
// with no provider left; one from a provider's cast is every id it knows them
// by.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/discover_person.data.gql.dart';
import '../../graphql/queries/__generated__/discover_person.req.gql.dart';
import '../../graphql/queries/__generated__/person_tag.data.gql.dart';
import '../../graphql/queries/__generated__/person_tag.req.gql.dart';
import '../../layout/window.dart';
import '../../models/work.dart';
import '../../utils/merge.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/provider_credits.dart';
import '../../theme.dart';
import '../../utils/format.dart';
import '../../widgets/nf_state.dart';
import '../../widgets/person_photo.dart';
import '../../widgets/rollout.dart';
import '../../widgets/work_card.dart';
import '../../widgets/work_grid.dart';
import '../admin/admin_widgets.dart';
import '../browse/work_browser.dart';
import '../detail/attributions.dart';
import 'discover_widgets.dart';
import 'requests.dart';

/// A person's page, from their library tag or the ids a provider knows them
/// by.
void openPerson({
  String? tagId,
  List<ExternalId> ids = const [],
  String? name,
}) => unawaited(
  getIt<NavService>().push(PersonScreen(tagId: tagId, ids: ids, name: name)),
);

enum _Show { all, here, away }

class PersonScreen extends StatefulWidget {
  const PersonScreen({super.key, this.tagId, this.ids = const [], this.name});

  final String? tagId;
  final List<ExternalId> ids;

  /// What to call them before anything arrives.
  final String? name;

  @override
  State<PersonScreen> createState() => _PersonScreenState();
}

class _PersonScreenState extends State<PersonScreen> {
  final _loading = signal(true);
  final _error = signal<String?>(null);
  final _tagName = signal<String?>(null);
  final _info = signal<GPersonTagData_tag_person?>(null);
  final _library = signal<List<WorkSummary>>(const []);
  final _person = signal<GDiscoverPersonData?>(null);
  final _show = signal(_Show.all);
  final _expanded = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    final graphql = getIt<GraphqlService>();
    final requests = getIt<RequestsService>();
    try {
      var ids = widget.ids;
      if (widget.tagId case final id?) {
        final data = await graphql.run(
          GPersonTagReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.CacheAndNetwork
              ..vars.id = id,
          ),
        );
        final tag = data.tag;
        if (!mounted) return;
        if (tag != null) {
          batch(() {
            _tagName.value = tag.display;
            _info.value = tag.person;
            _library.value = [
              for (final edge in tag.works.edges)
                WorkSummary.fromCard(edge.node),
            ];
          });
          if (ids.isEmpty) {
            ids = externalIdsOf(tag.person?.externalIds ?? const []);
          }
        }
      }
      // Their work beyond the library is Discover's to tell.
      if (ids.isNotEmpty && requests.enabled.value) {
        getIt<ProviderCredits>().ensure();
        final data = await graphql.run(
          GDiscoverPersonReq((b) => b.vars.ids = idInputs(ids)),
        );
        if (mounted) _person.value = data;
      }
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    } finally {
      if (mounted) _loading.value = false;
    }
  }

  @override
  Widget build(BuildContext context) => Scaffold(
    appBar: NfPageBar(title: widget.name ?? ''),
    body: SignalBuilder(
      builder: (context) {
        final person = _person.value;
        final library = _library.value;
        final gutter = context.gutter;
        if (_loading.value && person == null && library.isEmpty) {
          return _skeleton(gutter);
        }
        if (person == null && library.isEmpty && _tagName.value == null) {
          if (_error.value case final error?) {
            return NfState.error(
              title: 'Couldn’t open this person',
              message: error,
              retry: () {
                _error.value = null;
                _loading.value = true;
                unawaited(_load());
              },
            );
          }
          return const NfState(
            icon: PhosphorIconsRegular.userCircle,
            title: 'This person isn’t here',
            message: 'Nobody in your library goes by this link any more.',
          );
        }
        return CustomScrollView(
          slivers: [
            SliverPadding(
              padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 8),
              sliver: SliverToBoxAdapter(child: _header(person)),
            ),
            ..._works(person, library, gutter),
            const SliverToBoxAdapter(child: SizedBox(height: 40)),
          ],
        );
      },
    ),
  );

  Widget _skeleton(double gutter) => ListView(
    physics: const NeverScrollableScrollPhysics(),
    padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 0),
    children: const [
      Row(
        children: [
          NfSkeleton(width: 112, height: 112, radius: NfRadii.pill),
          SizedBox(width: 20),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                NfSkeleton(width: 90, height: 11, radius: NfRadii.xs),
                SizedBox(height: 12),
                NfSkeleton(width: 240, height: 30, radius: NfRadii.s),
                SizedBox(height: 12),
                NfSkeleton(width: 200, height: 13, radius: NfRadii.xs),
              ],
            ),
          ),
        ],
      ),
    ],
  );

  Widget _header(GDiscoverPersonData? person) {
    final details = person?.discoverPerson;
    // What the library keeps leads; a provider fills in what it lacks.
    final info = _info.value;
    final name = _tagName.value ?? details?.person.name ?? widget.name ?? '';
    final born = partialDate(info?.born ?? details?.birthday);
    final died = partialDate(info?.died ?? details?.deathday);
    final place = info?.birthplace ?? details?.placeOfBirth;
    final biography = info?.biography ?? details?.biography;
    final life = [
      if (born != null) 'Born $born${place == null ? '' : ' in $place'}',
      if (died != null) 'Died $died',
    ];
    final compact = context.windowClass.isCompact;
    final face = PersonPhoto(
      name: name.isEmpty ? '?' : name,
      // Discover's only stands in while the library has none of its own.
      url: info?.photo?.url ?? details?.person.photoUrl,
      size: compact ? 96 : 132,
    );
    final words = Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          (details?.knownFor ?? 'Person').toUpperCase(),
          style: NfType.eyebrow,
        ),
        const SizedBox(height: 6),
        Text(name, style: NfType.pageTitle),
        if (life.isNotEmpty) ...[
          const SizedBox(height: 6),
          Text(life.join(' · '), style: NfType.small),
        ],
      ],
    );
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Row(
          children: [
            face,
            const SizedBox(width: 20),
            Expanded(child: words),
          ],
        ),
        if (biography case final bio? when bio.isNotEmpty) ...[
          const SizedBox(height: 16),
          ConstrainedBox(
            constraints: const BoxConstraints(maxWidth: 760),
            child: InkWell(
              onTap: () => _expanded.value = !_expanded.value,
              child: AnimatedSize(
                duration: MediaQuery.disableAnimationsOf(context)
                    ? Duration.zero
                    : NfMotion.base,
                alignment: Alignment.topCenter,
                child: Text(
                  bio,
                  maxLines: _expanded.value ? null : 4,
                  overflow: _expanded.value
                      ? TextOverflow.visible
                      : TextOverflow.ellipsis,
                  style: NfType.bodyMuted,
                ),
              ),
            ),
          ),
        ],
      ],
    );
  }

  List<Widget> _works(
    GDiscoverPersonData? person,
    List<WorkSummary> library,
    double gutter,
  ) {
    if (person != null) {
      // The provider's credits, newest first; titles without a year at the
      // top, as they're still to come.
      final filmography = dedupeByIds(
        [...person.movies.items, ...person.series.items].map(Discovered.from),
        (item) => idKeys(item.kind.name, item.externalIds),
      )..sort((a, b) => (b.year ?? 9999).compareTo(a.year ?? 9999));
      final held = filmography.where((item) => item.work != null).length;
      final show = _show.value;
      final shown = [
        for (final item in filmography)
          if (show == _Show.all || (show == _Show.here) == (item.work != null))
            item,
      ];
      final provider =
          person.movies.items.firstOrNull?.provider ??
          person.series.items.firstOrNull?.provider;
      final credit = getIt<ProviderCredits>().byProvider.value[provider];
      return [
        SliverPadding(
          padding: EdgeInsets.fromLTRB(gutter, 24, gutter, 12),
          sliver: SliverToBoxAdapter(
            child: Wrap(
              spacing: 16,
              runSpacing: 10,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                Text.rich(
                  TextSpan(
                    text: 'Filmography',
                    style: NfType.sectionTitle,
                    children: [
                      TextSpan(
                        text:
                            ' · $held of ${filmography.length} in your library',
                        style: nfText(14, color: NfColors.text3),
                      ),
                    ],
                  ),
                ),
                if (held > 0 && held < filmography.length)
                  AdminSegments<_Show>(
                    items: const [
                      (_Show.all, 'All'),
                      (_Show.here, 'In your library'),
                      (_Show.away, 'Not in your library'),
                    ],
                    value: show,
                    onChanged: (value) => _show.value = value,
                  ),
              ],
            ),
          ),
        ),
        Rollout(
          key: ValueKey(show),
          child: SliverPadding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            sliver: SliverDiscoverGrid(
              items: shown,
              meta: (item) {
                final line = [
                  if (item.year != null) '${item.year}',
                  ?item.credit,
                ].join(' · ');
                return line.isEmpty ? null : line;
              },
            ),
          ),
        ),
        if (credit != null)
          SliverPadding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            sliver: SliverToBoxAdapter(
              child: WorkAttributions(credits: [credit]),
            ),
          ),
      ];
    }
    if (library.isNotEmpty) {
      return [
        SliverPadding(
          padding: EdgeInsets.fromLTRB(gutter, 24, gutter, 12),
          sliver: const SliverToBoxAdapter(
            child: NfSectionHead('In your library'),
          ),
        ),
        Rollout(
          child: SliverPadding(
            padding: EdgeInsets.symmetric(horizontal: gutter),
            sliver: SliverLayoutBuilder(
              builder: (context, constraints) {
                final columns = posterColumns(constraints.crossAxisExtent);
                return SliverGrid.builder(
                  gridDelegate: posterGridDelegate(
                    columns,
                    constraints.crossAxisExtent,
                  ),
                  itemCount: library.length,
                  itemBuilder: (_, index) => RolloutItem(
                    index: index,
                    child: WorkCard(work: library[index]),
                  ),
                );
              },
            ),
          ),
        ),
      ];
    }
    return [
      const SliverToBoxAdapter(
        child: Padding(
          padding: EdgeInsets.only(top: 24),
          child: NfState(
            icon: PhosphorIconsRegular.userCircle,
            title: 'Nothing of theirs is here',
            message: 'Titles they’re credited on show up here once they’re in your library.',
          ),
        ),
      ),
    ];
  }
}
