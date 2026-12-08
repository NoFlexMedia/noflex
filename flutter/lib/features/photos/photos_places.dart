// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' own places, grouped as Google Photos groups them: Photos (the
// timeline), Collections (people and pets, places, albums, favorites and the
// utilities), and Sharing. With the sidebar open they're under Photos in it,
// each opening in place; otherwise a switch over the page goes between
// Photos and Collections, a hub leading to the rest.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import 'albums_page.dart';
import 'intelligence/duplicates_page.dart';
import 'intelligence/people_page.dart';
import 'intelligence/places_page.dart';
import 'locked/locked_page.dart';
import 'photo_actions.dart' as act;
import 'photos_header.dart';
import 'photos_service.dart';
import 'scope_view.dart';
import 'scoped_timeline.dart';
import 'sharing_page.dart';

enum PhotosPlace {
  timeline('Photos', PhosphorIconsRegular.images),
  people('People & pets', PhosphorIconsRegular.userCircle),
  places('Places', PhosphorIconsRegular.mapPin),
  albums('Albums', PhosphorIconsRegular.squaresFour),
  sharing('Sharing', PhosphorIconsRegular.usersThree),
  favorites('Favorites', PhosphorIconsRegular.heart),
  archive('Archive', PhosphorIconsRegular.archive),
  locked('Locked Folder', PhosphorIconsRegular.lockSimple),
  trash('Trash', PhosphorIconsRegular.trash),
  duplicates('Duplicates', PhosphorIconsRegular.copy),

  /// The hub of everything but the timeline, where there's no sidebar to
  /// list it.
  collections('Collections', PhosphorIconsRegular.cardsThree);

  const PhotosPlace(this.label, this.icon);
  final String label;
  final IconData icon;

  /// Places that open as a page of their own rather than in place: the
  /// Locked Folder locks when it's left, which a page makes plain.
  bool get pushes => this == locked;

  /// Only for a viewer with a library of their own: there's nothing of
  /// anyone else's there. Albums and Sharing hold what others share.
  bool get own => this != albums && this != sharing && this != timeline;

  /// [inSidebar] as far as the viewer has them, as the web's `placesFor`.
  static List<PhotosPlace> forViewer({required bool hasLibrary}) => [
    for (final place in inSidebar)
      if (hasLibrary || !place.own) place,
  ];

  /// Under Photos in the sidebar, in Google Photos' order.
  static const inSidebar = [
    people,
    places,
    albums,
    sharing,
    favorites,
    archive,
    locked,
    trash,
    duplicates,
  ];
}

/// Whether Photos' places are listed under Photos in the sidebar, rather
/// than switched between over the page.
bool photosInSidebar(BuildContext context) =>
    MediaQuery.sizeOf(context).width >= sidebarMinWidth &&
    !getIt<NavService>().sidebarCollapsed.value;

/// The page for [place], with its bar: a way back when it's pushed.
Widget pageFor(PhotosPlace place) => switch (place) {
  PhotosPlace.timeline => const SizedBox.shrink(),
  PhotosPlace.collections => const CollectionsHub(),
  PhotosPlace.people => const PeoplePage(),
  PhotosPlace.places => const PlacesPage(),
  PhotosPlace.duplicates => const DuplicatesPage(),
  PhotosPlace.albums => const AlbumsPage(),
  PhotosPlace.sharing => const SharingPage(),
  PhotosPlace.favorites => const ScopePage(
    key: ValueKey('favorites'),
    kind: ScopeKind.favorites,
    scope: PhotoScope.favorites,
    title: 'Favorites',
    empty: (
      icon: PhosphorIconsRegular.heart,
      title: 'No favorites yet',
      message:
          'Tap the heart on a photo, or pick a few on the timeline and '
          'favorite them together.',
    ),
  ),
  PhotosPlace.archive => const ScopePage(
    key: ValueKey('archive'),
    kind: ScopeKind.archive,
    scope: PhotoScope.archive,
    title: 'Archive',
    subtitle: 'Kept out of your timeline',
    empty: (
      icon: PhosphorIconsRegular.archive,
      title: 'Nothing archived',
      message:
          'Archive photos to keep them out of your timeline without '
          'deleting them. They stay in albums and searches.',
    ),
  ),
  PhotosPlace.trash => const TrashPage(),
  PhotosPlace.locked => const LockedFolderPage(),
};

/// [place] as a page over the current one, with a way back.
void openPlace(PhotosPlace place) {
  if (place == PhotosPlace.timeline) return;
  unawaited(pushPhotosPage(pageFor(place)));
}

/// [place] from the sidebar or the hub: in place where the sidebar lists
/// Photos' places, over the page otherwise.
void goToPlace(BuildContext context, PhotosPlace place) {
  if (place.pushes || !photosInSidebar(context)) {
    openPlace(place);
  } else {
    getIt<PhotosService>().place.value = place;
  }
}

/// The viewer's library: the place open in it, under the switch where
/// there's no sidebar to list its places.
class PhotosHome extends SignalWidget {
  const PhotosHome({super.key, required this.timeline});

  /// The timeline place, which the screen builds with its own heading.
  final Widget timeline;

  @override
  Widget build(BuildContext context) {
    final photos = getIt<PhotosService>();
    final place = photos.place.value;
    final sidebar = photosInSidebar(context);
    final onTimeline = place == PhotosPlace.timeline;
    final hub = !onTimeline && (!sidebar || place == PhotosPlace.collections);
    final body = onTimeline
        ? timeline
        : hub
        ? const CollectionsHub()
        : pageFor(place);
    final content = AnimatedSwitcher(
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : NfMotion.fast,
      child: KeyedSubtree(
        key: ValueKey(
          onTimeline
              ? 'timeline'
              : hub
              ? 'collections'
              : place,
        ),
        child: body,
      ),
    );
    if (sidebar) return content;
    final gutter = context.gutter;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 4),
          child: Row(
            children: [
              _Place(
                label: 'Photos',
                selected: onTimeline,
                onTap: () => photos.place.value = PhotosPlace.timeline,
              ),
              _Place(
                label: 'Collections',
                selected: !onTimeline,
                onTap: () => photos.place.value = PhotosPlace.collections,
              ),
            ],
          ),
        ),
        Expanded(child: content),
      ],
    );
  }
}

class _Place extends StatelessWidget {
  const _Place({
    required this.label,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(right: 6),
    child: NfChip(
      label,
      selected: selected,
      onTap: onTap,
      size: NfChipSize.regular,
    ),
  );
}

/// Everything in the library beside the timeline, as Google Photos'
/// Collections: the people and pets in it first, then the rest.
class CollectionsHub extends StatefulWidget {
  const CollectionsHub({super.key});

  @override
  State<CollectionsHub> createState() => _CollectionsHubState();
}

class _CollectionsHubState extends State<CollectionsHub> {
  /// Null until read, and when they couldn't be: the hub lists People &
  /// pets as a plain entry then.
  final _faces = signal<List<Cluster>?>(null);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final found = await loadPeople();
      if (!mounted) return;
      _faces.value = [
        for (final cluster in [...found.people, ...found.pets])
          if (!cluster.hidden) cluster,
      ];
    } on Exception {
      // The entry below still leads to them.
    }
  }

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    Widget entry(PhotosPlace place, String detail) => _Entry(
      icon: place.icon,
      title: place.label,
      detail: detail,
      onTap: () => goToPlace(context, place),
    );
    // Gutters per row, not on the list: the face strip scrolls edge to edge.
    Widget inset(Widget child) => Padding(
      padding: EdgeInsets.symmetric(horizontal: gutter),
      child: child,
    );
    return ListView(
      padding: const EdgeInsets.fromLTRB(0, 12, 0, 120),
      children: [
        inset(const PhotosHeader(title: 'Collections')),
        const SizedBox(height: 18),
        SignalBuilder(
          builder: (context) => switch (_faces.value) {
            final faces? when faces.isNotEmpty => _Faces(
              faces: faces,
              gutter: gutter,
              onAll: () => goToPlace(context, PhotosPlace.people),
            ),
            _ => inset(
              entry(PhotosPlace.people, 'Everyone recognized, by face'),
            ),
          },
        ),
        for (final row in [
          entry(PhotosPlace.places, 'Where your photos were taken'),
          entry(PhotosPlace.albums, 'Yours, and ones shared with you'),
          entry(PhotosPlace.favorites, 'Photos you’ve hearted'),
          entry(PhotosPlace.sharing, 'Your partner, and your links'),
          const SizedBox(height: 18),
          Padding(
            padding: const EdgeInsets.symmetric(horizontal: 6),
            child: Text('UTILITIES', style: NfType.eyebrow),
          ),
          const SizedBox(height: 6),
          entry(PhotosPlace.archive, 'Kept out of your timeline'),
          entry(PhotosPlace.locked, 'Behind a passphrase'),
          entry(PhotosPlace.trash, 'Deleted for good after 30 days'),
          entry(PhotosPlace.duplicates, 'Look-alikes to tidy away'),
        ])
          inset(row),
      ],
    );
  }
}

/// The people and pets in the library, a face each, as Google Photos leads
/// its Collections.
class _Faces extends StatelessWidget {
  const _Faces({
    required this.faces,
    required this.gutter,
    required this.onAll,
  });

  final List<Cluster> faces;

  /// The page's margin: the heading keeps to it, and the strip starts at it
  /// but scrolls past it to the screen's edges.
  final double gutter;
  final VoidCallback onAll;

  static const _size = 72.0;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 10),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Padding(
          padding: EdgeInsets.symmetric(horizontal: gutter),
          child: Row(
            children: [
              const SizedBox(width: 6),
              Expanded(
                child: Text(
                  PhotosPlace.people.label,
                  style: NfType.sectionTitle,
                ),
              ),
              NfButton(
                label: 'See all',
                size: NfButtonSize.small,
                style: NfButtonStyle.ghost,
                onPressed: onAll,
              ),
            ],
          ),
        ),
        const SizedBox(height: 10),
        SizedBox(
          height: _size + 28,
          child: ListView.separated(
            scrollDirection: Axis.horizontal,
            padding: EdgeInsets.symmetric(horizontal: gutter),
            itemCount: faces.length,
            separatorBuilder: (_, _) => const SizedBox(width: 12),
            itemBuilder: (context, index) {
              final cluster = faces[index];
              return InkWell(
                borderRadius: BorderRadius.circular(NfRadii.m),
                onTap: () =>
                    unawaited(pushPhotosPage(PersonPage(id: cluster.id))),
                child: SizedBox(
                  width: _size + 8,
                  child: Column(
                    children: [
                      clusterFace(cluster, size: _size),
                      const SizedBox(height: 6),
                      // As the web's hub: who isn't named yet says so.
                      Text(
                        cluster.name ??
                            (cluster.kind == GDetectionKind.PET
                                ? 'Pet'
                                : 'Add a name'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        textAlign: TextAlign.center,
                        style: cluster.name == null
                            ? NfType.caption
                            : nfText(12.5, weight: 600),
                      ),
                    ],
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

class _Entry extends StatelessWidget {
  const _Entry({
    required this.icon,
    required this.title,
    required this.detail,
    required this.onTap,
  });

  final IconData icon;
  final String title;
  final String detail;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => InkWell(
    borderRadius: BorderRadius.circular(NfRadii.m),
    onTap: onTap,
    child: Padding(
      padding: const EdgeInsets.symmetric(vertical: 12, horizontal: 6),
      child: Row(
        children: [
          Container(
            width: 42,
            height: 42,
            decoration: BoxDecoration(
              color: NfColors.surface2,
              borderRadius: BorderRadius.circular(NfRadii.m),
            ),
            child: Icon(icon, size: 20, color: NfColors.text2),
          ),
          const SizedBox(width: 14),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(title, style: NfType.label),
                const SizedBox(height: 2),
                Text(detail, style: NfType.caption),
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
  );
}

typedef EmptyState = ({IconData icon, String title, String message});

/// A page of photos in one scope: a heading, the timeline, and an empty
/// state, as the web's `ScopePage.svelte`.
class ScopePage extends StatefulWidget {
  const ScopePage({
    super.key,
    required this.kind,
    required this.scope,
    required this.title,
    required this.empty,
    this.subtitle,
    this.actions,
    this.ownerName,
  });

  final ScopeKind kind;
  final PhotoScope scope;
  final String title;
  final String? subtitle;
  final EmptyState empty;

  /// Beside the heading, given how many photos there are.
  final List<Widget> Function(ScopedTimeline timeline)? actions;
  final String? Function(String ownerId)? ownerName;

  @override
  State<ScopePage> createState() => _ScopePageState();
}

class _ScopePageState extends State<ScopePage> {
  late final _timeline = ScopedTimeline(widget.scope);
  late final _controller = ScopeController(
    source: _timeline,
    kind: widget.kind,
  );

  @override
  void initState() {
    super.initState();
    unawaited(_refresh());
  }

  Future<void> _refresh() async {
    try {
      await _timeline.refresh();
    } on Exception {
      // Shown from the timeline's error.
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    _timeline.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final body = SignalBuilder(
      builder: (context) {
        final gutter = context.gutter;
        final error = _timeline.error.value;
        if (!_timeline.loaded.value) {
          if (error != null) {
            return NfState.error(
              title: 'This couldn’t load',
              message: error,
              retry: () => unawaited(_refresh()),
            );
          }
          return Padding(
            padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 0),
            child: const NfSkeleton(height: 320),
          );
        }
        final head = _ScopeHeading(
          subtitle: widget.subtitle,
          total: _timeline.total.value,
          actions: widget.actions?.call(_timeline) ?? const [],
        );
        const extent = 64.0;
        if (_timeline.months.value.isEmpty) {
          return Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              SizedBox(height: extent, child: head),
              Expanded(
                child: NfState(
                  icon: widget.empty.icon,
                  title: widget.empty.title,
                  message: widget.empty.message,
                ),
              ),
            ],
          );
        }
        return ScopeView(
          controller: _controller,
          header: head,
          headerExtent: extent,
          ownerName: widget.ownerName ?? getIt<PhotosService>().ownerName,
        );
      },
    );
    return Scaffold(
      appBar: PhotosBar(title: widget.title),
      body: body,
    );
  }
}

class _ScopeHeading extends StatelessWidget {
  const _ScopeHeading({
    required this.subtitle,
    required this.total,
    required this.actions,
  });

  final String? subtitle;
  final int total;
  final List<Widget> actions;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    final line = [
      ?subtitle,
      '$total ${total == 1 ? 'item' : 'items'}',
    ].join(' · ');
    return Padding(
      padding: EdgeInsets.fromLTRB(gutter, 8, gutter, 12),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Text(
              line,
              style: NfType.small,
              maxLines: 2,
              overflow: TextOverflow.ellipsis,
            ),
          ),
          ...actions,
        ],
      ),
    );
  }
}

/// The trash: what's in it, the days each has left, and emptying it.
class TrashPage extends StatelessWidget {
  const TrashPage({super.key});

  Future<void> _empty(ScopedTimeline timeline) async {
    final total = timeline.total.value;
    final ok = await confirmAction(
      title: 'Delete all $total for good?',
      message:
          'Everything in the trash leaves your library and your storage at '
          'once, and can’t be brought back.',
      confirmLabel: 'Empty trash',
      danger: true,
    );
    if (!ok) return;
    final gone = await getIt<ToastService>().attempt(act.emptyTrash);
    if (gone != null) {
      timeline.drop(gone);
      getIt<PhotosService>().landed();
    }
  }

  @override
  Widget build(BuildContext context) => ScopePage(
    key: const ValueKey('trash'),
    kind: ScopeKind.trash,
    scope: PhotoScope.trash,
    title: 'Trash',
    subtitle: 'Deleted for good 30 days after they go in',
    empty: const (
      icon: PhosphorIconsRegular.trash,
      title: 'The trash is empty',
      message:
          'Photos you move to the trash stay here for 30 days, so you can '
          'bring them back. They count toward your storage until then.',
    ),
    actions: (timeline) => [
      if (timeline.total.value > 0)
        NfButton(
          label: 'Empty trash',
          style: NfButtonStyle.danger,
          size: NfButtonSize.small,
          onPressed: () => unawaited(_empty(timeline)),
        ),
    ],
  );
}
