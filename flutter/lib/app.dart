// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import 'di.dart';
import 'features/auth/connect_screen.dart';
import 'features/auth/profiles_screen.dart';
import 'features/downloads/downloads_screen.dart';
import 'features/onboarding/onboarding_screen.dart';
import 'features/player/mini_player.dart';
import 'features/shell/app_shell.dart';
import 'services/nav_service.dart';
import 'services/session.dart';
import 'theme.dart';
import 'widgets/brand_mark.dart';
import 'widgets/nf_overlays.dart';
import 'widgets/nf_state.dart';

class NoFlexApp extends StatelessWidget {
  const NoFlexApp({super.key});

  @override
  Widget build(BuildContext context) => MaterialApp(
    title: 'NoFlex',
    debugShowCheckedModeBanner: false,
    theme: buildNoFlexTheme(),
    navigatorKey: rootNavigatorKey,
    builder: (context, child) =>
        Stack(children: [?child, const PipPicture(), const NfToastHost()]),
    home: const _AppFrame(),
  );
}

/// The root stage machine. Flipping the session's phase is all it takes to
/// move between them; nothing navigates manually.
class _AppFrame extends SignalWidget {
  const _AppFrame();

  @override
  Widget build(BuildContext context) {
    final session = getIt<SessionService>();
    Widget phaseView(Widget child, {required bool exiting}) => IgnorePointer(
      key: child.key,
      ignoring: exiting,
      child: ExcludeFocus(
        excluding: exiting,
        child: ExcludeSemantics(excluding: exiting, child: child),
      ),
    );

    return AnimatedSwitcher(
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : NfMotion.base,
      layoutBuilder: (current, previous) =>
          AnimatedSwitcher.defaultLayoutBuilder(
            current == null ? null : phaseView(current, exiting: false),
            [for (final child in previous) phaseView(child, exiting: true)],
          ),
      child: KeyedSubtree(
        key: ValueKey((session.phase.value, session.welcome.value)),
        child: switch (session.phase.value) {
          AppPhase.boot => const _Boot(),
          AppPhase.connect => const ConnectScreen(),
          AppPhase.error => Scaffold(
            body: SafeArea(
              child: Center(
                child: SingleChildScrollView(
                  child: NfState.error(
                    title: 'NoFlex couldn’t start',
                    message: session.error.value,
                    retry: session.start,
                    // The address may be wrong even if a server answered.
                    alwaysOfferChangeServer: true,
                  ),
                ),
              ),
            ),
          ),
          AppPhase.setup => const SetupScreen(),
          AppPhase.profiles => const ProfilesScreen(),
          AppPhase.auth => const SignInScreen(),
          AppPhase.app when session.welcome.value => OnboardingScreen(
            onDone: () => session.welcome.value = false,
          ),
          AppPhase.app => const AppShell(),
          AppPhase.offline => const OfflineShell(),
          AppPhase.resetting => const _Resetting(),
        },
      ),
    );
  }
}

/// Waiting out a server's erasure, which `SessionService` watches for.
class _Resetting extends StatelessWidget {
  const _Resetting();

  @override
  Widget build(BuildContext context) => const Scaffold(
    body: NfState(
      icon: PhosphorIconsRegular.eraser,
      title: 'This server is being reset',
      message:
          'Its last administrator deleted their account, so every account on '
          'it is gone. Its media files are kept. Setup opens here once it’s '
          'ready.',
      child: Padding(
        padding: EdgeInsets.only(top: 20),
        child: SizedBox.square(
          dimension: 22,
          child: CircularProgressIndicator(strokeWidth: 2.4),
        ),
      ),
    ),
  );
}

class _Boot extends StatelessWidget {
  const _Boot();

  @override
  Widget build(BuildContext context) =>
      const Scaffold(body: Center(child: BrandMark(size: 52)));
}
