// SPDX-License-Identifier: AGPL-3.0-only
//
// The navigation's destinations and the viewer's arrangement of them, kept on
// the server (`navigationPreferences`) so the app and the web agree. A port of
// web/src/lib/navigation.svelte.ts: keep the ids, the default order and how
// an order is filled in the same. The sidebar, the rail, the phone bar,
// Browse ([browseMore]) and the editor all read [destinations].

import 'dart:async';

import 'package:flutter/widgets.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/set_navigation_preferences.req.gql.dart';
import '../../layout/window.dart';
import '../../services/graphql.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../utils/categories.dart';
import '../browse/category_screen.dart';
import '../browse/collections_screen.dart';
import '../discover/discover_screen.dart';
import '../discover/requests.dart';
import '../livetv/live_tv_screen.dart';
import '../rooms/watch_rooms_screen.dart';

const homeId = 'home';

String _categoryId(Category category) => 'category:${category.value.name}';

/// Every destination, in the order a viewer who hasn't arranged them sees.
final List<String> defaultOrder = [
  homeId,
  'search',
  for (final category in categories) _categoryId(category),
  'discover',
  'photos',
  'collections',
  'live-tv',
  'watch-together',
];

/// How many of the viewer's destinations the phone bar holds after Home;
/// Browse holds the rest.
const phoneSlots = 2;

/// How many the rail holds after Home, before Browse, Downloads and You.
const railSlots = 4;

/// Every destination in [saved]'s order: unknown ids and repeats dropped, and
/// one it leaves out (Discover turned on later, a new category) put in after
/// the nearest destination it follows by default, or first. Home leads.
List<String> arrange(List<String> saved) {
  final out = <String>[];
  for (final id in saved) {
    if (defaultOrder.contains(id) && !out.contains(id)) out.add(id);
  }
  for (final (index, id) in defaultOrder.indexed) {
    if (out.contains(id)) continue;
    var at = 0;
    for (var back = index - 1; back >= 0; back--) {
      final placed = out.indexOf(defaultOrder[back]);
      if (placed >= 0) {
        at = placed + 1;
        break;
      }
    }
    out.insert(at, id);
  }
  out
    ..remove(homeId)
    ..insert(0, homeId);
  return out;
}

/// Somewhere the navigation goes: a tab of the shell, or a place opened
/// beside it.
class Destination {
  const Destination({
    required this.id,
    required this.label,
    required this.icon,
    required this.activeIcon,
    this.tab,
    this.place,
    this.page,
    this.hidden = false,
  });

  final String id;
  final String label;
  final IconData icon;
  final IconData activeIcon;
  final ShellTab? tab;
  final String? place;
  final Widget Function()? page;

  /// The viewer has hidden it from the navigation.
  final bool hidden;

  /// Whether it's where the viewer is.
  bool get selected {
    final nav = getIt<NavService>();
    return tab != null
        ? nav.place.value == null && nav.tab.value == tab
        : nav.place.value == place;
  }

  void open() {
    final nav = getIt<NavService>();
    if (tab case final tab?) {
      nav.selectTab(tab);
    } else if ((place, page) case (final place?, final page?)) {
      nav.open(place, page());
    }
  }

  Destination _hiding(bool hidden) => Destination(
    id: id,
    label: label,
    icon: icon,
    activeIcon: activeIcon,
    tab: tab,
    place: place,
    page: page,
    hidden: hidden,
  );
}

IconData _filled(Category category) => switch (category.value.name) {
  'MOVIES' => PhosphorIconsFill.filmStrip,
  'SHOWS' => PhosphorIconsFill.television,
  'ANIME' => PhosphorIconsFill.sparkle,
  'MUSIC' => PhosphorIconsFill.musicNotes,
  'BOOKS' => PhosphorIconsFill.book,
  'AUDIOBOOKS' => PhosphorIconsFill.headphones,
  _ => PhosphorIconsFill.image,
};

/// What `id` names, or null when the viewer has nowhere to go there: a
/// destination like that is skipped, never shown empty.
Destination? _describe(String id) {
  final session = getIt<SessionService>();
  switch (id) {
    case homeId:
      return const Destination(
        id: homeId,
        label: 'Home',
        icon: PhosphorIconsRegular.house,
        activeIcon: PhosphorIconsFill.house,
        tab: ShellTab.home,
      );
    case 'search':
      return const Destination(
        id: 'search',
        label: 'Search',
        icon: PhosphorIconsRegular.magnifyingGlass,
        activeIcon: PhosphorIconsBold.magnifyingGlass,
        tab: ShellTab.search,
      );
    case 'discover':
      // Only once an administrator has turned it on and a provider is set up.
      if (!getIt<RequestsService>().enabled.value) return null;
      return Destination(
        id: id,
        label: 'Discover',
        icon: PhosphorIconsRegular.compass,
        activeIcon: PhosphorIconsFill.compass,
        place: NavPlace.discover,
        page: () => const DiscoverScreen(),
      );
    case 'photos':
      if (!session.photosAvailable.value) return null;
      return const Destination(
        id: 'photos',
        label: 'Photos',
        icon: PhosphorIconsRegular.images,
        activeIcon: PhosphorIconsFill.images,
        tab: ShellTab.photos,
      );
    case 'collections':
      return Destination(
        id: id,
        label: 'Collections',
        icon: PhosphorIconsRegular.cardsThree,
        activeIcon: PhosphorIconsFill.cardsThree,
        place: NavPlace.collections,
        page: () => const CollectionsScreen(),
      );
    case 'live-tv':
      return Destination(
        id: id,
        label: 'Live TV',
        icon: PhosphorIconsRegular.television,
        activeIcon: PhosphorIconsFill.television,
        place: NavPlace.liveTv,
        page: () => const LiveTvScreen(),
      );
    case 'watch-together':
      return Destination(
        id: id,
        label: 'Watch together',
        icon: PhosphorIconsRegular.broadcast,
        activeIcon: PhosphorIconsFill.broadcast,
        place: NavPlace.watchRooms,
        page: () => const WatchRoomsScreen(),
      );
  }
  for (final category in categories) {
    if (_categoryId(category) != id) continue;
    final count = session.categories.value[category.value];
    if (count == null) return null;
    return Destination(
      id: id,
      label: category.label,
      icon: category.icon,
      activeIcon: _filled(category),
      place: NavPlace.category(category.value.name),
      page: () => CategoryScreen.of(category.withCount(count)),
    );
  }
  return null;
}

/// The viewer's available destinations in their order, each saying whether
/// they hid it. Reads signals, so a reactive scope follows it.
List<Destination> destinations() {
  final arrangement = getIt<SessionService>().navigation.value;
  return [
    for (final id in arrange(arrangement.order))
      if (_describe(id) case final destination?)
        destination._hiding(id != homeId && arrangement.hidden.contains(id)),
  ];
}

/// What the navigation shows: the [destinations] the viewer hasn't hidden.
List<Destination> shown() => [
  for (final destination in destinations())
    if (!destination.hidden) destination,
];

/// How many destinations after Home the navigation drawn at [width] holds:
/// the phone bar's or the rail's slots, or null for the sidebar, which holds
/// every shown one.
int? navigationSlots(double width) {
  if (WindowClass.ofWidth(width).isCompact) return phoneSlots;
  if (width < sidebarMinWidth || getIt<NavService>().sidebarCollapsed.value) {
    return railSlots;
  }
  return null;
}

/// Browse's More: every available destination the navigation on screen has
/// no room for ([navigationSlots]), hidden ones included, as hiding takes one
/// out of the sidebar, rail and bar, never out of reach.
List<Destination> browseMore(int? slots) {
  final showing = shown();
  final bar = {
    for (final destination in slots == null ? showing : showing.take(slots + 1))
      destination.id,
  };
  return [
    for (final destination in destinations())
      if (!bar.contains(destination.id)) destination,
  ];
}

Timer? _pending;

/// Show [order] and [hidden] at once, and keep them on the server a moment
/// later, so a run of moves is one write. A failed write says so.
void arrangeNavigation(List<String> order, List<String> hidden) {
  final session = getIt<SessionService>();
  session.navigation.value = (
    order: [...order],
    hidden: [
      for (final id in hidden)
        if (id != homeId) id,
    ],
  );
  _pending?.cancel();
  _pending = Timer(const Duration(milliseconds: 400), () {
    _pending = null;
    final wanted = session.navigation.value;
    unawaited(
      getIt<ToastService>().attempt(() async {
        final data = await getIt<GraphqlService>().run(
          GSetNavigationPreferencesReq(
            (b) => b.vars.input
              ..order.replace(wanted.order)
              ..hidden.replace(wanted.hidden),
          ),
        );
        // A later change already shows; what the server kept is that one's.
        if (_pending != null) return;
        final saved = data.setNavigationPreferences;
        session.navigation.value = (
          order: saved.order.toList(),
          hidden: saved.hidden.toList(),
        );
      }),
    );
  });
}

/// Move the available destination [id] one place up (`-1`) or down (`1`),
/// past its available neighbour.
void moveDestination(String id, int by) {
  final ids = [for (final destination in destinations()) destination.id];
  final at = ids.indexOf(id);
  final to = at + by;
  if (id == homeId || at < 0 || to < 1 || to >= ids.length) return;
  placeDestination(id, ids[to], after: by > 0);
}

/// Put [id] just before, or [after], the destination [beside].
void placeDestination(String id, String beside, {required bool after}) {
  if (id == homeId || id == beside) return;
  final session = getIt<SessionService>();
  final order = arrange(session.navigation.value.order)..remove(id);
  final at = order.indexOf(beside);
  if (at < 0) return;
  order.insert((after ? at + 1 : at).clamp(1, order.length), id);
  arrangeNavigation(order, session.navigation.value.hidden);
}

void setDestinationHidden(String id, {required bool hidden}) {
  if (id == homeId) return;
  final session = getIt<SessionService>();
  final rest = [
    for (final other in session.navigation.value.hidden)
      if (other != id) other,
  ];
  arrangeNavigation(arrange(session.navigation.value.order), [
    ...rest,
    if (hidden) id,
  ]);
}

void resetNavigation() => arrangeNavigation(const [], const []);

/// Whether the viewer has arranged anything, so Reset has something to do.
bool navigationArranged() {
  final arrangement = getIt<SessionService>().navigation.value;
  return arrangement.hidden.isNotEmpty ||
      arrange(arrangement.order).join(',') != defaultOrder.join(',');
}
