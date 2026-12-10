// SPDX-License-Identifier: AGPL-3.0-only
//
// Navigation follows available width, as on the web: a bottom bar on phones, a
// rail on tablets and unfolded foldables, a sidebar with room to spare, each
// in the viewer's arrangement (`navigation.dart`). Tab
// roots live in an IndexedStack so they keep their state; pages push onto one
// content navigator beside the navigation, never over it.

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../theme.dart';
import '../../widgets/brand_mark.dart';
import '../account/account_screen.dart';
import '../books/audiobook_player.dart';
import '../connect/remote_bar.dart';
import '../browse/browse_screen.dart';
import '../discover/notifications.dart';
import '../downloads/downloads_screen.dart';
import '../home/home_screen.dart';
import '../photos/photos_screen.dart';
import '../photos/upload_tray.dart';
import '../music/ui/music_bar.dart';
import '../music/ui/music_keys.dart';
import '../player/mini_player.dart';
import '../search/search_screen.dart';
import 'navigation.dart';
import 'navigation_editor.dart';
import 'sidebar.dart';

/// One entry of the rail or the phone bar.
typedef _Entry = ({
  String label,
  IconData icon,
  IconData active,
  bool selected,
  VoidCallback onTap,
});

/// The rail's or the phone bar's entries: Home, the viewer's first [slots]
/// destinations in their order, then Browse, which holds the rest, Downloads
/// where there's room for it, and You.
List<_Entry> _entries({required int slots, required bool downloads}) {
  final nav = getIt<NavService>();
  final place = nav.place.value;
  final tab = nav.tab.value;
  final mine = shown().take(slots + 1).toList();
  final youHere =
      (place == null && tab == ShellTab.account) ||
      place == NavPlace.administration ||
      (!downloads && place == null && tab == ShellTab.downloads);
  final downloadsHere = downloads && place == null && tab == ShellTab.downloads;
  // Anywhere else is under Browse: a place or tab without an entry here.
  final browseHere =
      !youHere &&
      !downloadsHere &&
      !mine.any((destination) => destination.selected);
  return [
    for (final destination in mine)
      (
        label: destination.label,
        icon: destination.icon,
        active: destination.activeIcon,
        selected: destination.selected,
        onTap: destination.open,
      ),
    (
      label: 'Browse',
      icon: PhosphorIconsRegular.books,
      active: PhosphorIconsFill.books,
      selected: browseHere,
      onTap: () => nav.selectTab(ShellTab.browse),
    ),
    if (downloads)
      (
        label: 'Downloads',
        icon: PhosphorIconsRegular.downloadSimple,
        active: PhosphorIconsBold.downloadSimple,
        selected: downloadsHere,
        onTap: () => nav.selectTab(ShellTab.downloads),
      ),
    (
      label: 'You',
      icon: PhosphorIconsRegular.user,
      active: PhosphorIconsFill.user,
      selected: youHere,
      onTap: () => nav.selectTab(ShellTab.account),
    ),
  ];
}

class AppShell extends SignalWidget {
  const AppShell({super.key});

  @override
  Widget build(BuildContext context) {
    final width = MediaQuery.sizeOf(context).width;
    final compact = WindowClass.ofWidth(width).isCompact;
    final nav = getIt<NavService>();
    final navigationWidth = compact
        ? 0.0
        : width < sidebarMinWidth || nav.sidebarCollapsed.value
        ? NfSpacing.railWidth
        : NfSpacing.sidebarWidth;
    // Music's keys work from any page in the shell.
    return MusicKeys(
      child: Scaffold(
        resizeToAvoidBottomInset: false,
        bottomNavigationBar: compact
            // In the bar's column, the content above keeps clear of them.
            ? const Column(
                mainAxisSize: MainAxisSize.min,
                children: [
                  AudiobookBar(),
                  MusicBar(),
                  RemoteBar(),
                  _BottomNav(),
                ],
              )
            : null,
        body: Stack(
          children: [
            Row(
              children: [
                if (!compact && width < sidebarMinWidth) const _Rail(),
                if (width >= sidebarMinWidth) const Sidebar(),
                Expanded(
                  child: Column(
                    children: [
                      Expanded(
                        child: FoldsFromContent(
                          left: navigationWidth,
                          child: const ShellContent(tabRoot: _TabStack()),
                        ),
                      ),
                      // Beside the navigation, the book's and music's bars take their own
                      // room under the content rather than covering it.
                      if (!compact) ...const [
                        Padding(
                          padding: EdgeInsets.symmetric(horizontal: 8),
                          child: AudiobookBar(),
                        ),
                        Padding(
                          padding: EdgeInsets.symmetric(horizontal: 8),
                          child: MusicBar(),
                        ),
                      ],
                    ],
                  ),
                ),
              ],
            ),
            // Uploads' progress, under whichever Photos page started them.
            if (nav.tab.value == ShellTab.photos && nav.place.value == null)
              Positioned(
                left: navigationWidth,
                right: 0,
                bottom: 0,
                child: const UploadTray(),
              ),
            // Over the content, beside the navigation, and clear of the remote's
            // bar. On a phone the remote's bar sits above the bottom navigation
            // instead, below all of this.
            if (compact)
              const Positioned.fill(child: MiniPlayer())
            else
              Positioned(
                left: navigationWidth,
                top: 0,
                right: 0,
                bottom: 0,
                child: const Column(
                  children: [
                    Expanded(child: MiniPlayer()),
                    Padding(
                      padding: EdgeInsets.symmetric(horizontal: 8),
                      child: RemoteBar(),
                    ),
                  ],
                ),
              ),
          ],
        ),
      ),
    );
  }
}

/// The shell's content navigator, kept beside the tab controls.
class ShellContent extends StatefulWidget {
  const ShellContent({super.key, required this.tabRoot});

  final Widget tabRoot;

  @override
  State<ShellContent> createState() => _ShellContentState();
}

class _ShellContentState extends State<ShellContent> {
  // MaterialApp only gives its own navigator one, and heroes need it to fly.
  final _heroes = MaterialApp.createMaterialHeroController();

  @override
  void dispose() {
    _heroes.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) {
    final nav = getIt<NavService>();
    return SignalBuilder(
      builder: (_) => PopScope<void>(
        // Keep Back in the shell off Home even when the content can't pop.
        canPop: nav.tab.value == ShellTab.home,
        child: NavigatorPopHandler<void>(
          onPopWithResult: (_) async {
            if (await contentNavigatorKey.currentState?.maybePop() == true) {
              return;
            }
            if (mounted && nav.tab.value != ShellTab.home) {
              nav.tab.value = ShellTab.home;
            }
          },
          child: HeroControllerScope(
            controller: _heroes,
            child: _KeyboardOverContent(
              child: Navigator(
                key: contentNavigatorKey,
                observers: [nav.placeObserver],
                onGenerateRoute: (settings) => MaterialPageRoute<void>(
                  settings: settings,
                  builder: (_) => widget.tabRoot,
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Tells the content's pages only of the keyboard above the content. The
/// content runs from the window's top (the shell has no app bar) down to
/// the bars docked under it, and the keyboard rises over those bars first:
/// a page resizing for the whole of it would stop the bars' height short.
class _KeyboardOverContent extends StatelessWidget {
  const _KeyboardOverContent({required this.child});

  final Widget child;

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final media = MediaQuery.of(context);
      final under = math.max(0.0, media.size.height - constraints.maxHeight);
      return MediaQuery(
        data: media.copyWith(
          viewInsets: media.viewInsets.copyWith(
            bottom: math.max(0.0, media.viewInsets.bottom - under),
          ),
        ),
        child: child,
      );
    },
  );
}

class _TabStack extends SignalWidget {
  const _TabStack();

  @override
  Widget build(BuildContext context) {
    final tab = getIt<NavService>().tab.value;
    return IndexedStack(
      index: tab.index,
      children: const [
        HomeScreen(),
        BrowseScreen(),
        PhotosScreen(),
        SearchScreen(),
        DownloadsScreen(),
        AccountScreen(),
      ],
    );
  }
}

class _BottomNav extends SignalWidget {
  const _BottomNav();

  @override
  Widget build(BuildContext context) {
    // Downloads is under You here.
    final entries = _entries(slots: phoneSlots, downloads: false);
    return Container(
      decoration: const BoxDecoration(
        color: Color(0xF0080A0C),
        border: Border(top: BorderSide(color: NfColors.line)),
      ),
      padding: EdgeInsets.only(bottom: MediaQuery.paddingOf(context).bottom),
      child: SizedBox(
        height: NfSpacing.bottomNavHeight,
        child: Row(
          children: [
            for (final entry in entries)
              Expanded(
                child: Semantics(
                  selected: entry.selected,
                  button: true,
                  label: entry.label,
                  excludeSemantics: true,
                  child: InkResponse(
                    onTap: entry.onTap,
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Icon(
                          entry.selected ? entry.active : entry.icon,
                          size: 22,
                          color: entry.selected
                              ? NfColors.accent
                              : NfColors.text3,
                        ),
                        const SizedBox(height: 3),
                        Text(
                          entry.label,
                          maxLines: 1,
                          overflow: TextOverflow.ellipsis,
                          style: nfText(
                            10.5,
                            weight: 600,
                            letterSpacing: 0,
                            color: entry.selected
                                ? NfColors.accent
                                : NfColors.text3,
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

class _Rail extends SignalWidget {
  const _Rail();

  @override
  Widget build(BuildContext context) => Container(
    width: NfSpacing.railWidth,
    decoration: const BoxDecoration(
      color: NfColors.bgRaised,
      border: Border(right: BorderSide(color: NfColors.line)),
    ),
    child: SafeArea(
      right: false,
      child: Column(
        children: [
          const SizedBox(height: 16),
          const BrandMark(size: 32),
          const SizedBox(height: 8),
          const NotificationBell(),
          const SizedBox(height: 6),
          // A short window scrolls the entries rather than clipping them.
          Expanded(
            child: GestureDetector(
              onSecondaryTap: openNavigationEditor,
              onLongPress: openNavigationEditor,
              child: SingleChildScrollView(
                child: Column(
                  children: [
                    for (final entry in _entries(
                      slots: railSlots,
                      downloads: true,
                    ))
                      _RailItem(
                        label: entry.label,
                        icon: entry.selected ? entry.active : entry.icon,
                        selected: entry.selected,
                        onTap: entry.onTap,
                      ),
                  ],
                ),
              ),
            ),
          ),
        ],
      ),
    ),
  );
}

class _RailItem extends StatelessWidget {
  const _RailItem({
    required this.label,
    required this.icon,
    required this.selected,
    required this.onTap,
  });

  final String label;
  final IconData icon;
  final bool selected;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => Semantics(
    selected: selected,
    button: true,
    label: label,
    excludeSemantics: true,
    child: InkWell(
      onTap: onTap,
      child: Container(
        width: double.infinity,
        padding: const EdgeInsets.symmetric(vertical: 10),
        child: Column(
          children: [
            Container(
              width: 52,
              height: 30,
              decoration: BoxDecoration(
                color: selected ? NfColors.accentSoft : Colors.transparent,
                borderRadius: BorderRadius.circular(NfRadii.pill),
              ),
              child: Icon(
                icon,
                size: 21,
                color: selected ? NfColors.accent : NfColors.text2,
              ),
            ),
            const SizedBox(height: 4),
            Text(
              label,
              style: nfText(
                10.5,
                weight: 600,
                letterSpacing: 0,
                color: selected ? NfColors.accent : NfColors.text3,
              ),
            ),
          ],
        ),
      ),
    ),
  );
}
