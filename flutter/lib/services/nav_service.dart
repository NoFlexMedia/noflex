// SPDX-License-Identifier: AGPL-3.0-only
//
// Navigation is two navigators and no routes table. Pages push onto the content
// navigator inside the shell, so navigation stays visible on every window size;
// the player, sheets and dialogs go on the root navigator, above everything.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/scheduler.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../layout/window.dart';
import '../theme.dart';

final rootNavigatorKey = GlobalKey<NavigatorState>();
final contentNavigatorKey = GlobalKey<NavigatorState>();

enum ShellTab { home, browse, photos, search, downloads, account }

/// Destinations the navigation lists beyond its tabs. Everything opened from one
/// is still in it, so the navigation goes on showing it.
abstract final class NavPlace {
  static const discover = 'discover';
  static const collections = 'collections';
  static const liveTv = 'live-tv';
  static const watchRooms = 'watch-rooms';
  static const administration = 'administration';
  static String category(String name) => 'category:$name';
  static String library(String id, {String? server}) =>
      'library:${server ?? ''}:$id';
}

/// Marks a route as a place. Not a route name: nothing navigates by these.
final class _PlaceTag {
  const _PlaceTag(this.place);
  final String place;
}

String? _placeOf(Route<dynamic> route) => switch (route.settings.arguments) {
  _PlaceTag(:final place) => place,
  _ => null,
};

const _sidebarCollapsedKey = 'nav.sidebarCollapsed';
const _photosSideKey = 'nav.photosSide';

class NavService {
  final tab = signal(ShellTab.home);

  /// The innermost place on the content navigator, however it got there or left:
  /// a back gesture passes through here like anything else.
  final place = signal<String?>(null);

  late final placeObserver = _PlaceObserver(this);

  /// The tab a bar or rail should light, having no entry for a place itself.
  /// Each place lives under the tab that offers it there.
  late final shownTab = computed(
    () => switch (place.value) {
      null => tab.value,
      NavPlace.administration => ShellTab.account,
      _ => ShellTab.browse,
    },
  );

  /// Per device, like the web's per browser: it's about this screen.
  final sidebarCollapsed = signal(false);

  /// Whether the viewer was last in Photos rather than the media server, so
  /// the app opens on that side again.
  bool lastOnPhotos = false;

  Future<void> load() async {
    final prefs = await SharedPreferences.getInstance();
    sidebarCollapsed.value = prefs.getBool(_sidebarCollapsedKey) ?? false;
    lastOnPhotos = prefs.getBool(_photosSideKey) ?? false;
  }

  void _rememberSide(ShellTab next) {
    // Search, Downloads and You belong to neither side.
    final photos = switch (next) {
      ShellTab.photos => true,
      ShellTab.home || ShellTab.browse => false,
      _ => lastOnPhotos,
    };
    if (photos == lastOnPhotos) return;
    lastOnPhotos = photos;
    unawaited(
      SharedPreferences.getInstance().then(
        (prefs) => prefs.setBool(_photosSideKey, photos),
      ),
    );
  }

  void toggleSidebar() {
    final next = !sidebarCollapsed.value;
    sidebarCollapsed.value = next;
    unawaited(
      SharedPreferences.getInstance().then(
        (prefs) => prefs.setBool(_sidebarCollapsedKey, next),
      ),
    );
  }

  /// Bumped when a tab is re-selected, for its root to scroll home.
  final reselected = signal(0);

  /// Whether Search looks through Photos rather than the server's media:
  /// it does when entered from Photos, until the viewer clears it.
  final searchPhotos = signal(false);

  /// Bumped when something asks for Search, for its box to take focus.
  final searchAsked = signal(0);

  /// Search, in Photos when [photos], ready to type in.
  void openSearch({required bool photos}) {
    selectTab(ShellTab.search);
    searchPhotos.value = photos;
    searchAsked.value++;
  }

  void selectTab(ShellTab next) {
    if (next == ShellTab.search && tab.value != ShellTab.search) {
      searchPhotos.value = tab.value == ShellTab.photos;
    }
    if (tab.value == next) {
      contentNavigatorKey.currentState?.popUntil((route) => route.isFirst);
      reselected.value++;
      return;
    }
    contentNavigatorKey.currentState?.popUntil((route) => route.isFirst);
    tab.value = next;
    _rememberSide(next);
  }

  NavigatorState get _content =>
      contentNavigatorKey.currentState ?? rootNavigatorKey.currentState!;

  Future<T?> push<T>(Widget page, {String? place}) => _content.push(
    _ContentRoute<T>(
      settings: RouteSettings(
        arguments: place == null ? null : _PlaceTag(place),
      ),
      builder: (_) => page,
    ),
  );

  /// Go to a place from the navigation, replacing the current place rather
  /// than stacking on it. On iOS the stock transition enables edge-swipe back;
  /// elsewhere it fades, since it's a move sideways and not a step deeper.
  /// Going where you already are returns to its top, or starts it over if [fresh].
  void open(String place, Widget page, {bool fresh = false}) {
    final content = _content;
    if (!fresh && this.place.value == place) {
      content.popUntil((route) => route.isFirst || _placeOf(route) == place);
      return;
    }
    final still = _still;
    final settings = RouteSettings(arguments: _PlaceTag(place));
    final route = Theme.of(content.context).platform == TargetPlatform.iOS
        ? _ContentRoute<void>(
            settings: settings,
            builder: (_) => page,
            still: still,
          )
        : PageRouteBuilder<void>(
            settings: settings,
            transitionDuration: still ? Duration.zero : NfMotion.destination,
            reverseTransitionDuration: still
                ? Duration.zero
                : NfMotion.destination,
            pageBuilder: (_, _, _) => page,
            transitionsBuilder: (_, animation, _, child) {
              final arriving = CurvedAnimation(
                parent: animation,
                curve: NfMotion.easeOut,
              );
              return FadeTransition(
                opacity: arriving,
                child: AnimatedBuilder(
                  animation: arriving,
                  builder: (_, child) => Transform.translate(
                    offset: Offset(
                      0,
                      NfMotion.destinationRise * (1 - arriving.value),
                    ),
                    child: child,
                  ),
                  child: child,
                ),
              );
            },
          );
    unawaited(
      content.pushAndRemoveUntil<void>(route, (route) => route.isFirst),
    );
  }

  /// Above the shell, for the player and other full-window surfaces.
  Future<T?> pushFullWindow<T>(Widget page) =>
      rootNavigatorKey.currentState!.push(FullWindowRoute<T>(page));

  /// A bottom sheet on a phone, a centered dialog once there's room.
  Future<T?> openSheet<T>(WidgetBuilder builder, {bool wide = false}) {
    final context = rootNavigatorKey.currentContext!;
    final still = _still;
    if (context.windowClass.isCompact) {
      return showModalBottomSheet<T>(
        context: context,
        useRootNavigator: true,
        isScrollControlled: true,
        useSafeArea: true,
        backgroundColor: NfColors.bgRaised,
        barrierColor: _scrim,
        shape: const RoundedRectangleBorder(
          borderRadius: BorderRadius.vertical(top: Radius.circular(NfRadii.xl)),
        ),
        sheetAnimationStyle: still
            ? AnimationStyle.noAnimation
            : AnimationStyle(
                duration: NfMotion.sheetIn,
                reverseDuration: NfMotion.sheetOut,
                curve: NfMotion.easeOut,
                // Running backwards: easing out in time, on the way down too.
                reverseCurve: const FlippedCurve(NfMotion.easeOut),
              ),
        builder: builder,
      );
    }
    return rootNavigatorKey.currentState!.push(
      _DialogRoute<T>(
        still: still,
        barrierLabel: MaterialLocalizations.of(context)
            .modalBarrierDismissLabel,
        builder: (context) => SafeArea(
          child: Dialog(
            backgroundColor: NfColors.bgRaised,
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(NfRadii.l),
              side: const BorderSide(color: NfColors.lineStrong),
            ),
            child: ConstrainedBox(
              constraints: BoxConstraints(
                maxWidth: wide ? 640 : 460,
                maxHeight: 640,
              ),
              child: builder(context),
            ),
          ),
        ),
      ),
    );
  }

  /// A bottom sheet on a phone, a sheet along the right edge once there's
  /// room: for a panel that works beside the page it changes, as Discover's
  /// filters do.
  Future<T?> openSideSheet<T>(WidgetBuilder builder, {double width = 440}) {
    final context = rootNavigatorKey.currentContext!;
    if (context.windowClass.isCompact) return openSheet<T>(builder);
    return rootNavigatorKey.currentState!.push(
      _SideSheetRoute<T>(
        still: _still,
        barrierLabel: MaterialLocalizations.of(context)
            .modalBarrierDismissLabel,
        builder: (context) => SafeArea(
          child: Align(
            alignment: Alignment.centerRight,
            child: Padding(
              padding: const EdgeInsets.all(10),
              child: ConstrainedBox(
                constraints: BoxConstraints(maxWidth: width),
                child: Material(
                  color: NfColors.bgRaised,
                  shape: RoundedRectangleBorder(
                    borderRadius: BorderRadius.circular(NfRadii.xl),
                    side: const BorderSide(color: NfColors.lineStrong),
                  ),
                  clipBehavior: Clip.antiAlias,
                  child: builder(context),
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }

  static bool get _still => WidgetsBinding
      .instance
      .platformDispatcher
      .accessibilityFeatures
      .disableAnimations;
}

const _scrim = Color(0xB8030406);

/// A centered dialog that grows into place from just smaller as it fades in,
/// as the web's does, and shrinks a little less as it goes.
class _DialogRoute<T> extends RawDialogRoute<T> {
  _DialogRoute({
    required WidgetBuilder builder,
    required bool still,
    required super.barrierLabel,
  }) : _still = still,
       super(
         pageBuilder: (context, _, _) => builder(context),
         barrierColor: _scrim,
         transitionDuration: still ? Duration.zero : NfMotion.dialogIn,
         transitionBuilder: _transition,
       );

  final bool _still;

  @override
  Duration get reverseTransitionDuration =>
      _still ? Duration.zero : NfMotion.dialogOut;

  static Widget _transition(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => AnimatedBuilder(
    animation: animation,
    builder: (context, child) {
      final leaving = animation.status == AnimationStatus.reverse;
      // Backwards in time on the way out, so flipped to ease out there too.
      final shown = leaving
          ? const FlippedCurve(NfMotion.easeOut).transform(animation.value)
          : NfMotion.easeOut.transform(animation.value);
      final from = leaving ? 0.97 : 0.96;
      return Opacity(
        opacity: shown,
        child: Transform.scale(scale: from + (1 - from) * shown, child: child),
      );
    },
    child: child,
  );
}

/// A sheet that slides in a little from the right as it fades in, as the
/// web's side sheet does.
class _SideSheetRoute<T> extends RawDialogRoute<T> {
  _SideSheetRoute({
    required WidgetBuilder builder,
    required bool still,
    required super.barrierLabel,
  }) : _still = still,
       super(
         pageBuilder: (context, _, _) => builder(context),
         barrierColor: _scrim,
         transitionDuration: still ? Duration.zero : NfMotion.sheetIn,
         transitionBuilder: _transition,
       );

  final bool _still;

  @override
  Duration get reverseTransitionDuration =>
      _still ? Duration.zero : NfMotion.sheetOut;

  static Widget _transition(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => AnimatedBuilder(
    animation: animation,
    builder: (context, child) {
      final leaving = animation.status == AnimationStatus.reverse;
      final shown = leaving
          ? const FlippedCurve(NfMotion.easeOut).transform(animation.value)
          : NfMotion.easeOut.transform(animation.value);
      return Opacity(
        opacity: shown,
        child: Transform.translate(
          offset: Offset(48 * (1 - shown), 0),
          child: child,
        ),
      );
    },
    child: child,
  );
}

class _PlaceObserver extends NavigatorObserver {
  _PlaceObserver(this._nav);

  final NavService _nav;
  final _routes = <Route<dynamic>>[];

  void _sync() {
    String? place;
    for (final route in _routes.reversed) {
      place = _placeOf(route);
      if (place != null) break;
    }
    _nav.place.value = place;
  }

  @override
  void didPush(Route<dynamic> route, Route<dynamic>? previousRoute) {
    // The first route of a new shell's navigator, whose predecessor never said
    // goodbye. It's mid-build beside navigation that reads the place, so that
    // has to wait for the frame.
    if (previousRoute == null) {
      _routes
        ..clear()
        ..add(route);
      SchedulerBinding.instance.addPostFrameCallback((_) => _sync());
      return;
    }
    _routes.add(route);
    _sync();
  }

  @override
  void didPop(Route<dynamic> route, Route<dynamic>? previousRoute) {
    _routes.remove(route);
    _sync();
  }

  @override
  void didRemove(Route<dynamic> route, Route<dynamic>? previousRoute) {
    _routes.remove(route);
    _sync();
  }

  @override
  void didReplace({Route<dynamic>? newRoute, Route<dynamic>? oldRoute}) {
    final index = oldRoute == null ? -1 : _routes.indexOf(oldRoute);
    if (index >= 0 && newRoute != null) _routes[index] = newRoute;
    _sync();
  }
}

/// A surface over the whole window, the full player's among them.
///
/// The player arriving from a page is a theater's lights going down: the page
/// dims to black, then the player comes up out of it. [lightsUp] is the
/// reverse. To and from the mini player it's a quick fade instead, as the
/// picture flies between them.
class FullWindowRoute<T> extends PageRoute<T> {
  FullWindowRoute(this.page, {bool theater = false}) : _lightsDown = theater;

  final Widget page;
  final bool _lightsDown;
  var _lightsUp = false;

  static bool get _still => WidgetsBinding
      .instance
      .platformDispatcher
      .accessibilityFeatures
      .disableAnimations;

  static final _up = NfMotion.theaterOut + NfMotion.theaterUp;

  /// Where on the way out the player has gone to black and the page starts
  /// coming back.
  static final _dark = NfMotion.theaterUp.inMicroseconds / _up.inMicroseconds;

  static final _pageDown = NfMotion.easeInOut;
  static final _playerIn = Interval(
    NfMotion.theaterControlsAfter.inMicroseconds /
        NfMotion.theaterDim.inMicroseconds,
    (NfMotion.theaterControlsAfter + NfMotion.theaterControlsIn)
            .inMicroseconds /
        NfMotion.theaterDim.inMicroseconds,
    curve: NfMotion.easeOut,
  );
  // Running backwards, so each is flipped to play forwards in time.
  static final _playerOut = Interval(
    _dark,
    1,
    curve: const FlippedCurve(NfMotion.easeInOut),
  );
  static final _pageUp = Interval(
    0,
    _dark,
    curve: const FlippedCurve(NfMotion.easeOut),
  );

  @override
  Duration get transitionDuration => _still
      ? Duration.zero
      : _lightsDown
      ? NfMotion.theaterDim
      : NfMotion.base;

  @override
  Duration get reverseTransitionDuration =>
      _still ? Duration.zero : NfMotion.fast;

  @override
  bool get opaque => true;

  @override
  bool get maintainState => true;

  @override
  Color? get barrierColor => null;

  @override
  String? get barrierLabel => null;

  /// Pops with the lights coming back up on the page beneath. Completes once
  /// the player has gone to black, when it can let go of what it showed.
  Future<void> lightsUp() {
    final animation = this.animation!;
    if (!_still) {
      _lightsUp = true;
      controller!.reverseDuration = _up;
    }
    navigator!.pop();
    final dark = Completer<void>();
    void check() {
      if (animation.value > _dark && !animation.isDismissed) return;
      animation.removeListener(check);
      if (!dark.isCompleted) dark.complete();
    }

    animation.addListener(check);
    check();
    // Should the route be taken away before it gets there.
    unawaited(completed.whenComplete(() => check()));
    return dark.future;
  }

  @override
  Widget buildPage(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
  ) => page;

  @override
  Widget buildTransitions(
    BuildContext context,
    Animation<double> animation,
    Animation<double> secondaryAnimation,
    Widget child,
  ) => AnimatedBuilder(
    animation: animation,
    // One shape throughout, as leaving can switch to the lights coming up
    // after the page has been built.
    builder: (context, child) {
      final t = animation.value;
      final (dark, shown) = switch (animation.status) {
        AnimationStatus.forward when _lightsDown => (
          _pageDown.transform(t),
          _playerIn.transform(t),
        ),
        AnimationStatus.reverse when _lightsUp => (
          _pageUp.transform(t),
          _playerOut.transform(t),
        ),
        _ => (0.0, t),
      };
      return Stack(
        fit: StackFit.expand,
        children: [
          Opacity(
            opacity: dark,
            child: const ColoredBox(color: Colors.black),
          ),
          Opacity(opacity: shown, child: child),
        ],
      );
    },
    child: child,
  );
}

/// A page in the shell. Android's back gesture is caught by each page's
/// predictive-back transition, which asks only whether its route is on top of
/// its own navigator; under a sheet, a dialog or the player on the root one,
/// the page would take the gesture and go back under them. So it lets the
/// gesture go unless the shell is on top, and the root navigator takes it.
class _ContentRoute<T> extends MaterialPageRoute<T> {
  _ContentRoute({required super.builder, super.settings, this.still = false});

  final bool still;

  @override
  Duration get transitionDuration =>
      still ? Duration.zero : super.transitionDuration;

  @override
  Duration get reverseTransitionDuration =>
      still ? Duration.zero : super.reverseTransitionDuration;

  @override
  bool get popGestureEnabled {
    if (!super.popGestureEnabled) return false;
    final shell = ModalRoute.of(navigator!.context);
    return shell == null || shell.isCurrent;
  }
}
