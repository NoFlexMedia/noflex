// SPDX-License-Identifier: AGPL-3.0-only
//
// The server's administration, as the web's: its sections grouped in a list
// beside the open one when there's room, and in a sheet opened from a picker
// on a phone. Which section is open stays a signal rather than a route, so
// unfolding a phone keeps the place.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../layout/window.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_press.dart';
import '../../widgets/nf_state.dart';
import '../browse/work_browser.dart';
import '../setup/setup_guide.dart';
import 'admin_acceleration.dart';
import 'admin_activity.dart';
import 'admin_controller.dart';
import 'admin_indexing.dart';
import 'admin_libraries.dart';
import 'admin_logs.dart';
import 'admin_nav.dart';
import 'admin_overview.dart';
import 'admin_photos.dart';
import 'admin_playback.dart';
import 'admin_plugins.dart';
import 'admin_reports.dart';
import 'admin_requests.dart';
import 'admin_resources.dart';
import 'admin_server.dart';
import 'admin_transcoding.dart';
import 'admin_users.dart';

const _twoPaneWidth = 760.0;

class AdminScreen extends StatefulWidget {
  const AdminScreen({super.key, this.initial});

  /// Which section to open on: the sidebar's status names one.
  final AdminSection? initial;

  @override
  State<AdminScreen> createState() => _AdminScreenState();
}

class _AdminScreenState extends State<AdminScreen> {
  // Only an administrator gets past the guard below, and everything here asks
  // the server for what only they can read.
  AdminController? _controller;

  @override
  void dispose() {
    _controller?.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      if (getIt<SessionService>().viewer.value?.isAdmin != true) {
        return Scaffold(
          appBar: const NfPageBar(title: 'Administration'),
          body: NfState(
            icon: PhosphorIconsRegular.shieldCheck,
            title: 'Administrators only',
            message: 'This area manages the whole server. Ask an administrator if you need something changed.',
            child: Padding(
              padding: const EdgeInsets.only(top: 16),
              child: NfButton(
                label: 'Go home',
                onPressed: () => getIt<NavService>().selectTab(ShellTab.home),
              ),
            ),
          ),
        );
      }
      final controller = _controller ??= AdminController()
        ..section.value = widget.initial ?? AdminSection.overview;
      return LayoutBuilder(
        builder: (context, constraints) {
          if (constraints.maxWidth >= _twoPaneWidth) {
            return Scaffold(
              appBar: const NfPageBar(title: 'Administration'),
              body: AdaptivePanes(
                minWidth: _twoPaneWidth,
                primaryFits: true,
                splitOnFlatFold: false,
                primary: _Side(controller: controller),
                secondary: SignalBuilder(
                  builder: (context) => _SectionPane(
                    controller: controller,
                    section: controller.section.value,
                  ),
                ),
              ),
            );
          }
          return Scaffold(
            appBar: AppBar(
              backgroundColor: NfColors.bg,
              surfaceTintColor: Colors.transparent,
              foregroundColor: NfColors.text,
              titleSpacing: 0,
              title: Align(
                alignment: Alignment.centerLeft,
                child: _Picker(controller: controller),
              ),
            ),
            body: SignalBuilder(
              builder: (context) => _SectionPane(
                controller: controller,
                section: controller.section.value,
              ),
            ),
          );
        },
      );
    },
  );
}

/// The grouped list beside the open section, under who's being administered.
class _Side extends SignalWidget {
  const _Side({required this.controller});
  final AdminController controller;

  @override
  Widget build(BuildContext context) {
    final data = controller.admin.data.value;
    final info = data?.serverInfo;
    return DecoratedBox(
      decoration: const BoxDecoration(
        border: Border(right: BorderSide(color: NfColors.line)),
      ),
      child: SizedBox(
        width: 248,
        child: SingleChildScrollView(
          padding: const EdgeInsets.fromLTRB(12, 18, 12, 24),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              Padding(
                padding: const EdgeInsets.fromLTRB(12, 0, 12, 22),
                child: Column(
                  crossAxisAlignment: CrossAxisAlignment.start,
                  children: [
                    Text('ADMINISTRATION', style: NfType.eyebrow),
                    if (info != null) ...[
                      const SizedBox(height: 4),
                      Text.rich(
                        TextSpan(
                          children: [
                            TextSpan(text: info.name),
                            TextSpan(
                              text: ' · v${info.version}',
                              style: nfText(13, color: NfColors.text3),
                            ),
                          ],
                        ),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: nfText(13.5, weight: 600, color: NfColors.text2),
                      ),
                    ],
                  ],
                ),
              ),
              if (data == null && controller.admin.error.value != null)
                NfState.error(
                  title: 'Couldn’t read the server’s state',
                  message: controller.admin.error.value.toString(),
                  retry: controller.admin.refetch,
                ),
              AdminNav(controller: controller),
            ],
          ),
        ),
      ),
    );
  }
}

/// On a phone, the sections open from a sheet named by the current one.
class _Picker extends SignalWidget {
  const _Picker({required this.controller});
  final AdminController controller;

  @override
  Widget build(BuildContext context) {
    final section = controller.section.value;
    return Semantics(
      button: true,
      label: 'Administration sections',
      value: section.label,
      excludeSemantics: true,
      child: NfPressable(
        builder: (context, onPress) => Material(
          color: Colors.transparent,
          shape: RoundedRectangleBorder(
            borderRadius: BorderRadius.circular(NfRadii.s),
            side: const BorderSide(color: NfColors.lineStrong),
          ),
          clipBehavior: Clip.antiAlias,
          child: InkWell(
            onHighlightChanged: onPress,
            onTap: () => unawaited(_open(context)),
            child: Container(
              height: 36,
              padding: const EdgeInsets.symmetric(horizontal: 12),
              child: Row(
                mainAxisSize: MainAxisSize.min,
                children: [
                  AnimatedSwitcher(
                    duration: NfMotion.base,
                    child: Icon(
                      section.icon,
                      key: ValueKey(section),
                      size: 18,
                      color: NfColors.accent,
                    ),
                  ),
                  const SizedBox(width: 8),
                  Text(
                    'Administration',
                    style: nfText(14, weight: 600, color: NfColors.text2),
                  ),
                  const SizedBox(width: 6),
                  const Icon(
                    PhosphorIconsRegular.caretUpDown,
                    size: 14,
                    color: NfColors.text2,
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }

  Future<void> _open(BuildContext context) =>
      getIt<NavService>().openSheet<void>(
        (sheet) => SafeArea(
          top: false,
          child: SingleChildScrollView(
            padding: const EdgeInsets.fromLTRB(12, 20, 12, 16),
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                Padding(
                  padding: const EdgeInsets.fromLTRB(12, 0, 12, 16),
                  child: Text('Administration', style: NfType.sectionTitle),
                ),
                AdminNav(
                  controller: controller,
                  onPick: () => Navigator.of(sheet).pop(),
                ),
              ],
            ),
          ),
        ),
      );
}

/// The open section's title and what it's for, rising in as it changes.
class _SectionHead extends StatelessWidget {
  const _SectionHead({required this.section});
  final AdminSection section;

  @override
  Widget build(BuildContext context) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Text(section.label, style: NfType.pageTitle),
      const SizedBox(height: 6),
      Text(section.about, style: NfType.bodyMuted),
    ],
  );
}

/// What's left of the setup guide, offered on the overview until it's done.
class _Resume extends SignalWidget {
  const _Resume();

  @override
  Widget build(BuildContext context) {
    final progress = getIt<SessionService>().setupProgress.value;
    final left = progress.remaining;
    if (left == 0 || progress.seen.isEmpty) return const SizedBox.shrink();
    return Padding(
      padding: const EdgeInsets.only(top: 22),
      child: Semantics(
        button: true,
        child: NfPressable(
          scale: 0.985,
          builder: (context, onPress) => Material(
            color: const Color(0x0DD4FF5A),
            shape: RoundedRectangleBorder(
              borderRadius: BorderRadius.circular(NfRadii.l),
              side: const BorderSide(color: Color(0x40D4FF5A)),
            ),
            clipBehavior: Clip.antiAlias,
            child: InkWell(
              onHighlightChanged: onPress,
              hoverColor: const Color(0x0AD4FF5A),
              onTap: () => unawaited(openSetupGuide()),
              child: Padding(
                padding: const EdgeInsets.fromLTRB(18, 14, 18, 14),
                child: Row(
                  children: [
                    Expanded(
                      child: Column(
                        crossAxisAlignment: CrossAxisAlignment.start,
                        spacing: 2,
                        children: [
                          Text(
                            'Finish setting up',
                            style: nfText(15, weight: 650),
                          ),
                          Text(
                            '$left ${left == 1 ? 'step' : 'steps'} of the setup guide left, each a minute or two.',
                            style: NfType.small,
                          ),
                        ],
                      ),
                    ),
                    const SizedBox(width: 16),
                    Text(
                      'Continue',
                      style: nfText(14, weight: 650, color: NfColors.accent),
                    ),
                  ],
                ),
              ),
            ),
          ),
        ),
      ),
    );
  }
}

/// Fades a section up a little as it opens.
class _Arrive extends StatelessWidget {
  const _Arrive({required this.child});
  final Widget child;

  @override
  Widget build(BuildContext context) {
    if (MediaQuery.disableAnimationsOf(context)) return child;
    return TweenAnimationBuilder<double>(
      tween: Tween(begin: 0, end: 1),
      duration: NfMotion.slow,
      curve: NfMotion.easeOut,
      builder: (context, t, child) => Opacity(
        opacity: t,
        child: Transform.translate(
          offset: Offset(0, NfMotion.rise * (1 - t)),
          child: child,
        ),
      ),
      child: child,
    );
  }
}

class _SectionPane extends StatelessWidget {
  const _SectionPane({required this.controller, required this.section});
  final AdminController controller;
  final AdminSection section;

  @override
  Widget build(BuildContext context) {
    final gutter = context.gutter;
    return SingleChildScrollView(
      // A fresh position per section: one's scroll offset means nothing to the
      // next.
      key: ValueKey(section),
      padding: EdgeInsets.fromLTRB(gutter, 20, gutter, 32),
      child: _Arrive(
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            _SectionHead(section: section),
            if (section == AdminSection.overview) const _Resume(),
            const SizedBox(height: 26),
            _body(),
          ],
        ),
      ),
    );
  }

  Widget _body() => switch (section) {
    AdminSection.overview => OverviewSection(controller: controller),
    AdminSection.activity => ActivitySection(controller: controller),
    AdminSection.playback => PlaybackSection(controller: controller),
    AdminSection.libraries => LibrariesSection(controller: controller),
    AdminSection.indexing => IndexingSection(controller: controller),
    AdminSection.transcoding => const TranscodingSection(),
    AdminSection.acceleration => const AccelerationSection(),
    AdminSection.resources => ResourcesSection(live: controller.live),
    AdminSection.plugins => PluginsSection(controller: controller),
    AdminSection.requests => RequestsSection(controller: controller),
    AdminSection.reports => ReportsSection(controller: controller),
    AdminSection.users => UsersSection(controller: controller),
    AdminSection.photos => PhotosSection(controller: controller),
    AdminSection.logs => const LogsSection(),
    AdminSection.server => ServerSection(controller: controller),
  };
}
