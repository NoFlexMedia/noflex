// SPDX-License-Identifier: AGPL-3.0-only
//
// The setup guide, as the web's `/welcome`: chapters down the side (a drawer
// on a phone), a hairline of progress, each step sliding in from the way the
// administrator is heading, and a footer whose main button the step on screen
// may take over.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/nav_service.dart';
import '../../services/session.dart';
import '../../theme.dart';
import '../../widgets/art_wall.dart';
import '../../widgets/brand_mark.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_state.dart';
import '../admin/admin_controller.dart';
import '../admin/admin_screen.dart';
import 'library_setup.dart';
import 'setup_guide.dart';
import 'setup_progress.dart';
import 'step_context.dart';
import 'steps/apps_step.dart';
import 'steps/done_step.dart';
import 'steps/hardware_step.dart';
import 'steps/hello_step.dart';
import 'steps/keys_step.dart';
import 'steps/libraries_step.dart';
import 'steps/photos_step.dart';
import 'steps/priorities_step.dart';
import 'steps/requests_step.dart';
import 'steps/sharing_step.dart';
import 'steps/smart_step.dart';
import 'steps/sources_step.dart';

/// Below this the chapters are a drawer.
const _railWidth = 980.0;

/// Below this the footer's main button takes a row of its own.
const _footWrap = 560.0;

class SetupGuideScreen extends StatefulWidget {
  const SetupGuideScreen({super.key, this.initial, this.onDone});

  /// The step to open on; without one, where the administrator left off.
  final SetupStep? initial;

  /// Leaves the guide. Without it, the route closes.
  final VoidCallback? onDone;

  @override
  State<SetupGuideScreen> createState() => _SetupGuideScreenState();
}

class _SetupGuideScreenState extends State<SetupGuideScreen> {
  final _session = getIt<SessionService>();
  final _setup = getIt<LibrarySetup>();
  final _admin = AdminController();
  final _nav = StepNav();
  final _scaffold = GlobalKey<ScaffoldState>();

  // A fresh server starts at the beginning; one coming back resumes where it
  // left off. Decided once: marking a step seen mustn't move the page.
  late final _step = signal(
    widget.initial ?? _session.setupProgress.value.landing,
  );

  /// Forward slides in from the right, back from the left.
  var _direction = 1;
  late final void Function() _stopFollowing;

  @override
  void initState() {
    super.initState();
    _setup.onScreen.value = true;
    // Scans outlive the step that started them, so the guide follows them all.
    _stopFollowing = effect(() {
      final ids = [for (final library in _session.libraries.value) library.id];
      untracked(() => _setup.follow(ids));
    });
  }

  @override
  void dispose() {
    _stopFollowing();
    _setup.onScreen.value = false;
    _admin.dispose();
    super.dispose();
  }

  void _go(SetupStep next) {
    final at = _step.value;
    if (next == at) return;
    _direction = next.index >= at.index ? 1 : -1;
    _nav.reset();
    _scaffold.currentState?.closeDrawer();
    _step.value = next;
  }

  Future<void> _next() async {
    final action = _nav.spec.value.action;
    if (action != null) {
      _nav.busy.value = true;
      bool stay;
      try {
        stay = await action();
      } on Exception {
        stay = true;
      }
      if (!mounted) return;
      _nav.busy.value = false;
      if (stay) return;
    }
    _forward();
  }

  void _forward() {
    final at = _step.value;
    markSeen(at);
    if (at.index < SetupStep.values.length - 1) {
      _go(SetupStep.values[at.index + 1]);
    }
  }

  void _back() {
    final at = _step.value;
    if (at.index > 0) _go(SetupStep.values[at.index - 1]);
  }

  /// Leaving, once the drawer has closed.
  VoidCallback? _afterDrawer;

  void _close() {
    // An open drawer would take the pop for itself, so the route waits for it
    // to close.
    if (_scaffold.currentState?.isDrawerOpen ?? false) {
      _afterDrawer = _close;
      _scaffold.currentState!.closeDrawer();
      return;
    }
    final onDone = widget.onDone;
    if (onDone != null) {
      onDone();
    } else {
      Navigator.of(context).pop();
    }
  }

  /// Leaves for Administration. From the first run there's no route to close:
  /// the shell takes the guide's place, and Administration opens in it.
  void _toAdmin([AdminSection? section]) {
    markSeen(_step.value);
    _close();
    WidgetsBinding.instance.addPostFrameCallback(
      (_) => getIt<NavService>().open(
        NavPlace.administration,
        AdminScreen(initial: section),
        fresh: true,
      ),
    );
  }

  void _finish({bool admin = false}) {
    finishSetup();
    if (admin) {
      _toAdmin();
    } else {
      _close();
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      if (_session.viewer.value?.isAdmin != true) {
        return Scaffold(
          body: NfState(
            icon: PhosphorIconsRegular.shieldCheck,
            title: 'Administrators only',
            message: 'Setting up the server is for its administrators.',
            actionLabel: 'Go home',
            onAction: _close,
          ),
        );
      }
      final step = _step.value;
      return PopScope(
        // Back steps back through the guide, as the web's history does.
        canPop: step.index == 0,
        onPopInvokedWithResult: (didPop, _) {
          if (!didPop) _back();
        },
        child: LayoutBuilder(
          builder: (context, constraints) {
            final wide = constraints.maxWidth >= _railWidth;
            final rail = _Rail(
              step: step,
              progress: _session.setupProgress.value,
              inDrawer: !wide,
              onGo: _go,
              onClose: () => _scaffold.currentState?.closeDrawer(),
              onLeave: () => _toAdmin(),
            );
            return Scaffold(
              key: _scaffold,
              backgroundColor: NfColors.bg,
              onDrawerChanged: (open) {
                final then = _afterDrawer;
                _afterDrawer = null;
                if (!open) then?.call();
              },
              drawer: wide
                  ? null
                  : Drawer(
                      width: 320,
                      backgroundColor: NfColors.bgRaised,
                      shape: const RoundedRectangleBorder(),
                      child: rail,
                    ),
              body: Stack(
                fit: StackFit.expand,
                children: [
                  _Backdrop(
                    shown: step == SetupStep.hello || step == SetupStep.done,
                  ),
                  Row(
                    crossAxisAlignment: CrossAxisAlignment.stretch,
                    children: [
                      if (wide)
                        SizedBox(
                          width: 280,
                          child: DecoratedBox(
                            decoration: const BoxDecoration(
                              color: Color(0xD107080B),
                              border: Border(
                                right: BorderSide(color: NfColors.line),
                              ),
                            ),
                            child: rail,
                          ),
                        ),
                      Expanded(child: _main(step, wide)),
                    ],
                  ),
                ],
              ),
            );
          },
        ),
      );
    },
  );

  Widget _main(SetupStep step, bool wide) => LayoutBuilder(
    builder: (context, constraints) {
      final width = constraints.maxWidth;
      final gutter = (width * 0.05).clamp(20.0, 72.0);
      final still = MediaQuery.disableAnimationsOf(context);
      final index = step.index;
      final guide = StepContext(
        admin: _admin,
        setNav: _nav.claim(),
        go: _go,
        toAdmin: _toAdmin,
        finish: _finish,
      );
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SafeArea(
            bottom: false,
            child: _Meter(value: index / (SetupStep.values.length - 1)),
          ),
          _Top(
            step: step,
            gutter: gutter,
            showSteps: !wide,
            scanning: _setup.running.value && width >= _footWrap,
            onSteps: () => _scaffold.currentState?.openDrawer(),
          ),
          Expanded(
            child: AnimatedSwitcher(
              duration: still
                  ? Duration.zero
                  : const Duration(milliseconds: 560),
              reverseDuration: still ? Duration.zero : NfMotion.base,
              // Leaving and arriving steps share one cell, so neither shoves
              // the other.
              layoutBuilder: (current, previous) => Stack(
                alignment: Alignment.topLeft,
                children: [...previous, ?current],
              ),
              transitionBuilder: (child, animation) {
                final arriving = child.key == ValueKey(step);
                final direction = _direction.toDouble();
                return AnimatedBuilder(
                  animation: animation,
                  child: child,
                  builder: (context, child) {
                    final t = animation.value;
                    // A leaving step's animation runs backwards; ease it out
                    // in time as well.
                    final eased = arriving
                        ? Curves.easeOutExpo.transform(t)
                        : NfMotion.easeOut.transform(1 - t);
                    final dx = arriving
                        ? 48 * direction * (1 - eased)
                        : -32 * direction * eased;
                    return Opacity(
                      opacity: arriving
                          ? NfMotion.easeOut.transform(t)
                          : 1 - eased,
                      child: Transform.translate(
                        offset: Offset(dx, 0),
                        child: child,
                      ),
                    );
                  },
                );
              },
              child: KeyedSubtree(
                key: ValueKey(step),
                child: SingleChildScrollView(
                  padding: EdgeInsets.fromLTRB(
                    gutter,
                    (MediaQuery.sizeOf(context).height * 0.06).clamp(
                      24.0,
                      64.0,
                    ),
                    gutter,
                    48,
                  ),
                  child: _view(step, guide),
                ),
              ),
            ),
          ),
          _Resizing(
            alignment: Alignment.topCenter,
            child: step == SetupStep.done
                ? const SizedBox(width: double.infinity)
                : _Foot(
                    nav: _nav,
                    gutter: gutter,
                    wrap: width < _footWrap,
                    first: index == 0,
                    onBack: _back,
                    onSkip: _forward,
                    onNext: () => unawaited(_next()),
                  ),
          ),
        ],
      );
    },
  );

  Widget _view(SetupStep step, StepContext guide) => switch (step) {
    SetupStep.hello => HelloStep(guide),
    SetupStep.hardware => HardwareStep(guide),
    SetupStep.sources => SourcesStep(guide),
    SetupStep.libraries => LibrariesStep(guide),
    SetupStep.smart => SmartStep(guide),
    SetupStep.photos => PhotosStep(guide),
    SetupStep.priorities => PrioritiesStep(guide),
    SetupStep.keys => KeysStep(guide),
    SetupStep.requests => RequestsStep(guide),
    SetupStep.sharing => SharingStep(guide),
    SetupStep.apps => AppsStep(guide),
    SetupStep.done => DoneStep(guide),
  };
}

/// Eases to its child's new size; still, simply takes it, as an
/// [AnimatedSize] with no duration trips over its own layout.
class _Resizing extends StatelessWidget {
  const _Resizing({required this.child, this.alignment = Alignment.center});
  final Widget child;
  final Alignment alignment;

  @override
  Widget build(BuildContext context) => MediaQuery.disableAnimationsOf(context)
      ? child
      : AnimatedSize(
          duration: NfMotion.base,
          curve: NfMotion.easeOut,
          alignment: alignment,
          child: child,
        );
}

/// The drifting wall behind the welcome and the end, faded in and out.
class _Backdrop extends StatelessWidget {
  const _Backdrop({required this.shown});
  final bool shown;

  @override
  Widget build(BuildContext context) => IgnorePointer(
    child: AnimatedSwitcher(
      duration: MediaQuery.disableAnimationsOf(context)
          ? Duration.zero
          : const Duration(milliseconds: 600),
      child: shown
          ? const Opacity(opacity: 0.55, child: ArtWall())
          : const SizedBox.expand(),
    ),
  );
}

/// The hairline along the top, filling as the guide goes on.
class _Meter extends StatelessWidget {
  const _Meter({required this.value});
  final double value;

  @override
  Widget build(BuildContext context) => Semantics(
    label: 'Setup progress',
    value: '${(value * 100).round()}%',
    child: SizedBox(
      height: 2,
      child: ColoredBox(
        color: NfColors.line,
        child: Align(
          alignment: Alignment.centerLeft,
          child: AnimatedFractionallySizedBox(
            duration: MediaQuery.disableAnimationsOf(context)
                ? Duration.zero
                : NfMotion.slow,
            curve: NfMotion.easeOut,
            widthFactor: value,
            heightFactor: 1,
            child: const ColoredBox(color: NfColors.accent),
          ),
        ),
      ),
    ),
  );
}

class _Top extends StatelessWidget {
  const _Top({
    required this.step,
    required this.gutter,
    required this.showSteps,
    required this.scanning,
    required this.onSteps,
  });

  final SetupStep step;
  final double gutter;
  final bool showSteps;
  final bool scanning;
  final VoidCallback onSteps;

  @override
  Widget build(BuildContext context) => Padding(
    padding: EdgeInsets.fromLTRB(
      showSteps ? gutter - 10 : gutter,
      14,
      gutter,
      0,
    ),
    child: SizedBox(
      height: 40,
      child: Row(
        children: [
          if (showSteps) ...[
            NfIconButton(
              icon: PhosphorIconsRegular.list,
              label: 'Show steps',
              size: 40,
              iconSize: 19,
              onPressed: onSteps,
            ),
            const SizedBox(width: 4),
          ],
          AnimatedSwitcher(
            duration: NfMotion.base,
            child: Text(
              step.chapter.label,
              key: ValueKey(step.chapter),
              style: nfText(13, weight: 600, color: NfColors.text2),
            ),
          ),
          const SizedBox(width: 10),
          Text(
            '${step.index + 1} of ${SetupStep.values.length}',
            style: nfText(13, color: NfColors.text3, features: NfType.tabular),
          ),
          const Spacer(),
          AnimatedSwitcher(
            duration: NfMotion.slow,
            switchInCurve: NfMotion.easeOut,
            transitionBuilder: (child, animation) => FadeTransition(
              opacity: animation,
              child: SlideTransition(
                position: Tween(
                  begin: const Offset(0, 0.3),
                  end: Offset.zero,
                ).animate(animation),
                child: child,
              ),
            ),
            child: scanning
                ? Semantics(
                    liveRegion: true,
                    child: Row(
                      key: const ValueKey('scanning'),
                      mainAxisSize: MainAxisSize.min,
                      children: [
                        const SizedBox.square(
                          dimension: 13,
                          child: CircularProgressIndicator(
                            strokeWidth: 1.8,
                            color: NfColors.accent,
                          ),
                        ),
                        const SizedBox(width: 8),
                        Text(
                          'Scanning in the background',
                          style: nfText(13, color: NfColors.accent),
                        ),
                      ],
                    ),
                  )
                : const SizedBox.shrink(),
          ),
        ],
      ),
    ),
  );
}

class _Foot extends StatelessWidget {
  const _Foot({
    required this.nav,
    required this.gutter,
    required this.wrap,
    required this.first,
    required this.onBack,
    required this.onSkip,
    required this.onNext,
  });

  final StepNav nav;
  final double gutter;
  final bool wrap;
  final bool first;
  final VoidCallback onBack;
  final VoidCallback onSkip;
  final VoidCallback onNext;

  @override
  Widget build(BuildContext context) => DecoratedBox(
    decoration: const BoxDecoration(
      color: Color(0xDB07080B),
      border: Border(top: BorderSide(color: NfColors.line)),
    ),
    child: SafeArea(
      top: false,
      child: Padding(
        padding: EdgeInsets.symmetric(horizontal: gutter, vertical: 14),
        child: SignalBuilder(
          builder: (context) {
            final spec = nav.spec.value;
            final busy = nav.busy.value;
            final still = MediaQuery.disableAnimationsOf(context);
            final back = NfButton(
              label: 'Back',
              style: NfButtonStyle.ghost,
              icon: const Icon(PhosphorIconsRegular.arrowLeft),
              onPressed: first ? null : onBack,
            );
            final skip = AnimatedSwitcher(
              duration: still ? Duration.zero : NfMotion.base,
              child: spec.skip && !first
                  ? NfButton(
                      key: const ValueKey('skip'),
                      label: 'Skip for now',
                      style: NfButtonStyle.ghost,
                      onPressed: busy ? null : onSkip,
                    )
                  : const SizedBox.shrink(),
            );
            // Its label changes with the step and what's chosen on it; the
            // width follows rather than jumping.
            final next = _Resizing(
              child: ConstrainedBox(
                constraints: const BoxConstraints(minWidth: 140),
                child: NfButton(
                  label: spec.label,
                  style: NfButtonStyle.primary,
                  busy: busy,
                  expand: wrap,
                  trailing: const Icon(PhosphorIconsRegular.arrowRight),
                  onPressed: spec.disabled ? null : onNext,
                ),
              ),
            );
            if (wrap) {
              return Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: 10,
                children: [
                  Row(children: [back, const Spacer(), skip]),
                  next,
                ],
              );
            }
            return Row(
              children: [
                back,
                const Spacer(),
                skip,
                const SizedBox(width: 10),
                next,
              ],
            );
          },
        ),
      ),
    ),
  );
}

/// The chapters and their steps, a thread between the marks lit up to where
/// the guide has reached.
class _Rail extends StatelessWidget {
  const _Rail({
    required this.step,
    required this.progress,
    required this.inDrawer,
    required this.onGo,
    required this.onClose,
    required this.onLeave,
  });

  final SetupStep step;
  final SetupProgress progress;
  final bool inDrawer;
  final ValueChanged<SetupStep> onGo;
  final VoidCallback onClose;
  final VoidCallback onLeave;

  @override
  Widget build(BuildContext context) => SafeArea(
    right: false,
    child: Padding(
      padding: const EdgeInsets.fromLTRB(26, 26, 18, 18),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          SizedBox(
            height: 36,
            child: Row(
              children: [
                const BrandMark(size: 28),
                const SizedBox(width: 10),
                Text(
                  'NoFlex',
                  style: nfText(17.5, weight: 750, letterSpacing: -0.5),
                ),
                const Spacer(),
                if (inDrawer)
                  NfIconButton(
                    icon: PhosphorIconsRegular.x,
                    label: 'Close steps',
                    size: 36,
                    iconSize: 16,
                    onPressed: onClose,
                  ),
              ],
            ),
          ),
          const SizedBox(height: 28),
          Expanded(
            child: SingleChildScrollView(
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: 22,
                children: [
                  for (final chapter in SetupChapter.values)
                    Column(
                      crossAxisAlignment: CrossAxisAlignment.stretch,
                      children: [
                        Padding(
                          padding: const EdgeInsets.only(left: 2, bottom: 8),
                          child: Text(
                            chapter.label.toUpperCase(),
                            style: NfType.eyebrow,
                          ),
                        ),
                        for (final each in SetupStep.values.where(
                          (each) => each.chapter == chapter,
                        ))
                          _RailStep(
                            step: each,
                            now: each == step,
                            seen: progress.saw(each),
                            passed: each.index < step.index,
                            last:
                                each ==
                                SetupStep.values.lastWhere(
                                  (other) => other.chapter == chapter,
                                ),
                            onTap: () => onGo(each),
                          ),
                      ],
                    ),
                ],
              ),
            ),
          ),
          const SizedBox(height: 16),
          Align(
            alignment: Alignment.centerLeft,
            child: TextButton.icon(
              onPressed: onLeave,
              style: TextButton.styleFrom(
                foregroundColor: NfColors.text3,
                padding: const EdgeInsets.symmetric(horizontal: 8),
              ),
              icon: const Icon(PhosphorIconsRegular.signOut, size: 15),
              label: Text(
                'Finish later',
                style: nfText(13.5, weight: 550, color: NfColors.text3),
              ),
            ),
          ),
        ],
      ),
    ),
  );
}

class _RailStep extends StatelessWidget {
  const _RailStep({
    required this.step,
    required this.now,
    required this.seen,
    required this.passed,
    required this.last,
    required this.onTap,
  });

  final SetupStep step;
  final bool now;
  final bool seen;
  final bool passed;
  final bool last;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    final duration = still ? Duration.zero : NfMotion.base;
    final slow = still ? Duration.zero : NfMotion.slow;
    final done = seen && !now;
    return Semantics(
      button: true,
      selected: now,
      label: step.label,
      value: done ? 'Seen' : null,
      excludeSemantics: true,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          // The thread to the next mark, lit as the guide passes.
          if (!last)
            Positioned(
              left: 11.25,
              top: 30,
              bottom: -6,
              width: 1.5,
              child: Stack(
                fit: StackFit.expand,
                children: [
                  const ColoredBox(color: NfColors.lineStrong),
                  Align(
                    alignment: Alignment.topCenter,
                    child: AnimatedFractionallySizedBox(
                      duration: slow,
                      curve: NfMotion.easeOut,
                      heightFactor: passed ? 1 : 0,
                      widthFactor: 1,
                      child: const ColoredBox(color: NfColors.accent),
                    ),
                  ),
                ],
              ),
            ),
          InkWell(
            onTap: onTap,
            borderRadius: BorderRadius.circular(NfRadii.s),
            hoverColor: Colors.transparent,
            child: Padding(
              padding: const EdgeInsets.fromLTRB(0, 6, 8, 6),
              child: Row(
                children: [
                  AnimatedScale(
                    scale: now ? 1.08 : 1,
                    duration: slow,
                    curve: NfMotion.spring,
                    child: AnimatedContainer(
                      duration: duration,
                      width: 24,
                      height: 24,
                      decoration: BoxDecoration(
                        shape: BoxShape.circle,
                        color: done ? NfColors.accent : NfColors.bg,
                        border: Border.all(
                          color: done || now
                              ? NfColors.accent
                              : NfColors.lineStrong,
                          width: 1.5,
                        ),
                        boxShadow: now
                            ? const [
                                BoxShadow(
                                  color: NfColors.accentSoft,
                                  spreadRadius: 4,
                                ),
                              ]
                            : const [],
                      ),
                      child: Center(
                        child: AnimatedScale(
                          scale: done || now ? 1 : 0,
                          duration: slow,
                          curve: NfMotion.spring,
                          child: done
                              ? const Icon(
                                  PhosphorIconsBold.check,
                                  size: 11,
                                  color: NfColors.accentInk,
                                )
                              : Container(
                                  width: 8,
                                  height: 8,
                                  decoration: const BoxDecoration(
                                    shape: BoxShape.circle,
                                    color: NfColors.accent,
                                  ),
                                ),
                        ),
                      ),
                    ),
                  ),
                  const SizedBox(width: 12),
                  Expanded(
                    child: AnimatedDefaultTextStyle(
                      duration: duration,
                      style: nfText(
                        14.5,
                        weight: now ? 650 : 550,
                        color: now
                            ? NfColors.text
                            : done
                            ? NfColors.text2
                            : NfColors.text3,
                      ),
                      child: Text(step.label),
                    ),
                  ),
                ],
              ),
            ),
          ),
        ],
      ),
    );
  }
}
