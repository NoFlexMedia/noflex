// SPDX-License-Identifier: AGPL-3.0-only
//
// Navigation follows available width, as on the web: a bottom bar on phones, a
// rail on tablets and unfolded foldables, a sidebar with room to spare. Tab
// roots live in an IndexedStack so they keep their state; pages push onto one
// content navigator beside the navigation, never over it.

import 'package:flutter/material.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../theme.dart';
import '../../widgets/brand_mark.dart';
import '../account/account_screen.dart';
import '../connect/remote_bar.dart';
import '../browse/browse_screen.dart';
import '../downloads/downloads_screen.dart';
import '../home/home_screen.dart';
import '../photos/photos_screen.dart';
import '../photos/upload_tray.dart';
import '../player/mini_player.dart';
import '../search/search_screen.dart';
import 'sidebar.dart';

typedef _Destination = ({
  ShellTab tab,
  String label,
  IconData icon,
  IconData active,
});

const List<_Destination> _destinations = [
  (
    tab: ShellTab.home,
    label: 'Home',
    icon: PhosphorIconsRegular.house,
    active: PhosphorIconsFill.house,
  ),
  (
    tab: ShellTab.browse,
    label: 'Browse',
    icon: PhosphorIconsRegular.books,
    active: PhosphorIconsFill.books,
  ),
  (
    tab: ShellTab.photos,
    label: 'Photos',
    icon: PhosphorIconsRegular.images,
    active: PhosphorIconsFill.images,
  ),
  (
    tab: ShellTab.search,
    label: 'Search',
    icon: PhosphorIconsRegular.magnifyingGlass,
    active: PhosphorIconsBold.magnifyingGlass,
  ),
  (
    tab: ShellTab.downloads,
    label: 'Downloads',
    icon: PhosphorIconsRegular.downloadSimple,
    active: PhosphorIconsBold.downloadSimple,
  ),
  (
    tab: ShellTab.account,
    label: 'You',
    icon: PhosphorIconsRegular.user,
    active: PhosphorIconsFill.user,
  ),
];

/// Every destination the viewer has, for the rail: Photos only for whoever
/// has a library or may start one.
List<_Destination> _available() {
  final photos = getIt<SessionService>().photosAvailable.value;
  return [
    for (final destination in _destinations)
      if (destination.tab != ShellTab.photos || photos) destination,
  ];
}

/// A phone's five: Photos takes Downloads' place, which moves under You.
List<_Destination> _inBar() {
  final photos = getIt<SessionService>().photosAvailable.value;
  return [
    for (final destination in _available())
      if (!photos || destination.tab != ShellTab.downloads) destination,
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
    return Scaffold(
      resizeToAvoidBottomInset: false,
      bottomNavigationBar: compact
          // In the bar's column, the content above keeps clear of them.
          ? const Column(
              mainAxisSize: MainAxisSize.min,
              children: [RemoteBar(), _BottomNav()],
            )
          : null,
      body: Stack(
        children: [
          Row(
            children: [
              if (!compact && width < sidebarMinWidth) const _Rail(),
              if (width >= sidebarMinWidth) const Sidebar(),
              Expanded(
                child: FoldsFromContent(
                  left: navigationWidth,
                  child: const ShellContent(tabRoot: _TabStack()),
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
    );
  }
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
    final nav = getIt<NavService>();
    final destinations = _inBar();
    var current = nav.shownTab.value;
    // Downloads is under You here.
    if (!destinations.any((destination) => destination.tab == current)) {
      current = ShellTab.account;
    }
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
            for (final destination in destinations)
              Expanded(
                child: Semantics(
                  selected: destination.tab == current,
                  button: true,
                  label: destination.label,
                  excludeSemantics: true,
                  child: InkResponse(
                    onTap: () => nav.selectTab(destination.tab),
                    child: Column(
                      mainAxisAlignment: MainAxisAlignment.center,
                      children: [
                        Icon(
                          destination.tab == current
                              ? destination.active
                              : destination.icon,
                          size: 22,
                          color: destination.tab == current
                              ? NfColors.accent
                              : NfColors.text3,
                        ),
                        const SizedBox(height: 3),
                        Text(
                          destination.label,
                          style: nfText(
                            10.5,
                            weight: 600,
                            letterSpacing: 0,
                            color: destination.tab == current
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
  Widget build(BuildContext context) {
    final nav = getIt<NavService>();
    final current = nav.shownTab.value;
    return Container(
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
            const SizedBox(height: 18),
            for (final destination in _available())
              _RailItem(
                label: destination.label,
                icon: destination.tab == current
                    ? destination.active
                    : destination.icon,
                selected: destination.tab == current,
                onTap: () => nav.selectTab(destination.tab),
              ),
          ],
        ),
      ),
    );
  }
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
