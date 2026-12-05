// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' own places, as the web's `PhotosNav.svelte`: a strip of them over
// the page once there's room, and on a phone Photos and Library, as Google
// Photos has, with Library leading to the rest. Places other tracks add
// (search, people, places, duplicates) join the same list.

import 'dart:async';

import 'package:flutter/gestures.dart';
import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import '../browse/work_browser.dart';
import 'albums_page.dart';
import 'intelligence/duplicates_page.dart';
import 'intelligence/people_page.dart';
import 'intelligence/places_page.dart';
import 'intelligence/search_page.dart';
import 'locked/locked_page.dart';
import 'photo_actions.dart' as act;
import 'photos_service.dart';
import 'scope_view.dart';
import 'scoped_timeline.dart';
import 'sharing_page.dart';
import 'takeout.dart';

enum PhotosPlace {
  timeline('Photos', PhosphorIconsRegular.images),
  people('People & pets', PhosphorIconsRegular.userCircle),
  places('Places', PhosphorIconsRegular.mapPin),
  albums('Albums', PhosphorIconsRegular.squaresFour),
  sharing('Sharing', PhosphorIconsRegular.usersThree),
  favorites('Favorites', PhosphorIconsRegular.heart),
  archive('Archive', PhosphorIconsRegular.archive),
  trash('Trash', PhosphorIconsRegular.trash),
  duplicates('Duplicates', PhosphorIconsRegular.copy),
  locked('Locked Folder', PhosphorIconsRegular.lockSimple),

  /// Reached from the search box, not the strip.
  search('Search', PhosphorIconsRegular.magnifyingGlass);

  const PhotosPlace(this.label, this.icon);
  final String label;
  final IconData icon;

  /// Places that open as a page of their own rather than in the strip: the
  /// Locked Folder locks when it's left, which a page makes plain.
  bool get pushes => this == locked;
}

/// The page for [place]; [pushed] gives it a bar with a way back.
Widget pageFor(PhotosPlace place, {bool pushed = false}) => switch (place) {
  PhotosPlace.timeline => const SizedBox.shrink(),
  PhotosPlace.search => PhotoSearchPage(
    initial: getIt<PhotosService>().searchQuery.value,
    pushed: pushed,
  ),
  PhotosPlace.people => PeoplePage(pushed: pushed),
  PhotosPlace.places => PlacesPage(pushed: pushed),
  PhotosPlace.duplicates => DuplicatesPage(pushed: pushed),
  PhotosPlace.albums => AlbumsPage(pushed: pushed),
  PhotosPlace.sharing => SharingPage(pushed: pushed),
  PhotosPlace.favorites => ScopePage(
    key: const ValueKey('favorites'),
    kind: ScopeKind.favorites,
    scope: PhotoScope.favorites,
    title: 'Favorites',
    pushed: pushed,
    empty: const (
      icon: PhosphorIconsRegular.heart,
      title: 'No favorites yet',
      message:
          'Tap the heart on a photo, or pick a few on the timeline and '
          'favorite them together.',
    ),
  ),
  PhotosPlace.archive => ScopePage(
    key: const ValueKey('archive'),
    kind: ScopeKind.archive,
    scope: PhotoScope.archive,
    title: 'Archive',
    subtitle: 'Kept out of your timeline',
    pushed: pushed,
    empty: const (
      icon: PhosphorIconsRegular.archive,
      title: 'Nothing archived',
      message:
          'Archive photos to keep them out of your timeline without '
          'deleting them. They stay in albums and searches.',
    ),
  ),
  PhotosPlace.trash => TrashPage(pushed: pushed),
  PhotosPlace.locked => const LockedFolderPage(),
};

void openPlace(PhotosPlace place) {
  if (place.pushes) {
    unawaited(pushPhotosPage(pageFor(place)));
  } else if (place != PhotosPlace.timeline) {
    unawaited(pushPhotosPage(pageFor(place, pushed: true)));
  }
}

/// The viewer's library: its places, and the one open.
class PhotosHome extends SignalWidget {
  const PhotosHome({super.key, required this.timeline});

  /// The timeline place, which the screen builds with its own heading.
  final Widget timeline;

  @override
  Widget build(BuildContext context) {
    final photos = getIt<PhotosService>();
    final place = photos.place.value;
    final compact = context.windowClass.isCompact;
    final gutter = context.gutter;
    final onTimeline = place == PhotosPlace.timeline;
    final strip = SingleChildScrollView(
      // A mouse drags it along too, to reach what's past the search box.
      primary: false,
      scrollDirection: Axis.horizontal,
      padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 4),
      child: Row(
        children: [
          if (compact) ...[
            _Place(
              label: 'Photos',
              selected: onTimeline,
              onTap: () => photos.place.value = PhotosPlace.timeline,
            ),
            _Place(
              label: 'Library',
              selected: !onTimeline,
              onTap: () => photos.place.value = PhotosPlace.albums,
            ),
          ] else
            for (final each in PhotosPlace.values)
              if (each != PhotosPlace.search)
                _Place(
                  label: each.label,
                  selected: each == place,
                  onTap: () =>
                      each.pushes ? openPlace(each) : photos.place.value = each,
                ),
        ],
      ),
    );
    // With room, the search box sits beside the places, as on the web.
    final search = PhotoSearchField(
      key: ValueKey(
        place == PhotosPlace.search ? photos.searchQuery.value : '',
      ),
      initial: place == PhotosPlace.search ? photos.searchQuery.value : '',
      onSubmitted: (text) {
        if (text.trim().isEmpty) return;
        batch(() {
          photos.searchQuery.value = text.trim();
          photos.place.value = PhotosPlace.search;
        });
      },
    );
    final draggable = ScrollConfiguration(
      // A mouse drags it along too.
      behavior: ScrollConfiguration.of(context)
          .copyWith(dragDevices: PointerDeviceKind.values.toSet()),
      child: strip,
    );
    // With room for every place and the search box, it sits beside them,
    // as on the web; narrower, above them, so no place is cut off.
    const searchWidth = 300.0;
    final placesWidth =
        gutter * 2 +
        [
          for (final each in PhotosPlace.values)
            if (each != PhotosPlace.search)
              NfChoiceChip.widthOf(context, each.label) + _Place.spacing,
        ].fold(0.0, (sum, width) => sum + width);
    final Widget bar = compact
        ? strip
        : LayoutBuilder(
            builder: (context, constraints) =>
                constraints.maxWidth >= placesWidth + searchWidth + gutter
                ? Row(
                    children: [
                      Expanded(child: draggable),
                      Padding(
                        padding: EdgeInsets.fromLTRB(0, 12, gutter, 4),
                        child: SizedBox(width: searchWidth, child: search),
                      ),
                    ],
                  )
                : Column(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      Padding(
                        padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 0),
                        child: search,
                      ),
                      draggable,
                    ],
                  ),
          );
    final Widget body;
    if (onTimeline) {
      body = timeline;
    } else if (compact) {
      body = const LibraryPage();
    } else {
      body = KeyedSubtree(key: ValueKey(place), child: pageFor(place));
    }
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        bar,
        Expanded(
          child: AnimatedSwitcher(
            duration: MediaQuery.disableAnimationsOf(context)
                ? Duration.zero
                : NfMotion.fast,
            child: KeyedSubtree(
              key: ValueKey(
                onTimeline
                    ? 'timeline'
                    : compact
                    ? 'library'
                    : place,
              ),
              child: body,
            ),
          ),
        ),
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

  /// The gap after each.
  static const spacing = 6.0;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(right: spacing),
    child: NfChoiceChip(label: label, selected: selected, onTap: onTap),
  );
}

/// On a phone: everything in the library beside the timeline, as Google
/// Photos' Library tab.
class LibraryPage extends StatelessWidget {
  const LibraryPage({super.key});

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    Widget entry(PhotosPlace place, String detail) => _Entry(
      icon: place.icon,
      title: place.label,
      detail: detail,
      onTap: () => openPlace(place),
    );
    return ListView(
      padding: EdgeInsets.fromLTRB(gutter, 12, gutter, 120),
      children: [
        PhotoSearchField(
          onSubmitted: (text) {
            if (text.trim().isEmpty) return;
            unawaited(
              pushPhotosPage(
                PhotoSearchPage(initial: text.trim(), pushed: true),
              ),
            );
          },
        ),
        const SizedBox(height: 14),
        entry(PhotosPlace.people, 'Everyone recognized, by face'),
        entry(PhotosPlace.places, 'Where your photos were taken'),
        entry(PhotosPlace.albums, 'Yours, and ones shared with you'),
        entry(PhotosPlace.sharing, 'Your partner, and your links'),
        entry(PhotosPlace.favorites, 'Photos you’ve hearted'),
        entry(PhotosPlace.archive, 'Kept out of your timeline'),
        entry(PhotosPlace.trash, 'Deleted for good after 30 days'),
        entry(PhotosPlace.duplicates, 'Look-alikes to tidy away'),
        entry(PhotosPlace.locked, 'Behind a passphrase'),
        const SizedBox(height: 18),
        Text('BRING IN', style: NfType.eyebrow),
        const SizedBox(height: 8),
        _Entry(
          icon: PhosphorIconsRegular.fileZip,
          title: 'Google Takeout',
          detail: 'Your Google Photos library, with its albums',
          onTap: () => unawaited(openTakeoutImport()),
        ),
      ],
    );
  }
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
    this.pushed = false,
  });

  final ScopeKind kind;
  final PhotoScope scope;
  final String title;
  final String? subtitle;
  final EmptyState empty;

  /// Beside the heading, given how many photos there are.
  final List<Widget> Function(ScopedTimeline timeline)? actions;
  final String? Function(String ownerId)? ownerName;

  /// Opened as a page of its own, with a bar to go back.
  final bool pushed;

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
          title: widget.pushed ? null : widget.title,
          subtitle: widget.subtitle,
          total: _timeline.total.value,
          actions: widget.actions?.call(_timeline) ?? const [],
        );
        final extent = widget.pushed ? 64.0 : 92.0;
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
    if (!widget.pushed) return body;
    return Scaffold(
      appBar: NfPageBar(title: widget.title),
      body: body,
    );
  }
}

class _ScopeHeading extends StatelessWidget {
  const _ScopeHeading({
    required this.title,
    required this.subtitle,
    required this.total,
    required this.actions,
  });

  final String? title;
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
      padding: EdgeInsets.fromLTRB(gutter, title == null ? 8 : 16, gutter, 12),
      child: Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                if (title != null) ...[
                  Text(title!, style: NfType.pageTitle, maxLines: 1),
                  const SizedBox(height: 4),
                ],
                Text(
                  line,
                  style: NfType.small,
                  maxLines: 2,
                  overflow: TextOverflow.ellipsis,
                ),
              ],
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
  const TrashPage({super.key, this.pushed = false});
  final bool pushed;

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
    pushed: pushed,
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
