// SPDX-License-Identifier: AGPL-3.0-only
//
// What the server puts first when it's busy, as the web's
// `BackgroundPriority.svelte`: Administration → Resources and the setup
// guide's Priorities step both show this one.

import 'dart:async';
import 'dart:math' as math;

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/admin_background_priority.req.gql.dart';
import '../../graphql/queries/__generated__/set_background_priority.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_choices.dart';
import '../../widgets/nf_state.dart';

/// The choices, and the wait each sets in seconds while the server is busy.
const priorities = [
  (
    value: GBackgroundPriority.WATCHING_FIRST,
    secs: 1800,
    title: 'Watching comes first',
    body:
        'Background work waits up to half an hour for a busy server to quiet. '
        'For a modest server that several people watch from at once.',
    icon: PhosphorIconsRegular.popcorn,
  ),
  (
    value: GBackgroundPriority.BALANCED,
    secs: 600,
    title: 'Balanced',
    body:
        'Background work waits up to ten minutes, then carries on a little at '
        'a time. Right for most servers.',
    icon: PhosphorIconsRegular.scales,
  ),
  (
    value: GBackgroundPriority.CATCH_UP,
    secs: 60,
    title: 'Catch up quickly',
    body:
        'Background work waits only a minute. For while you’re filling a new '
        'library, or a server with power to spare.',
    icon: PhosphorIconsRegular.barbell,
  ),
];

typedef _Settings = ({
  GBackgroundPriority? priority,
  int maxDeferSecs,
  int configMaxDeferSecs,
});

/// "30 s", "10 min", "3 h".
String waitLabel(int secs) => secs < 60
    ? '$secs s'
    : secs % 3600 == 0
    ? '${secs ~/ 3600} h'
    : '${(secs / 60).round()} min';

/// How long background work (scans, metadata, search indexing, photo
/// analysis, optimized copies, plugins' tasks) waits for a busy server before
/// running anyway. Saved as soon as it's picked.
class BackgroundPriority extends StatefulWidget {
  const BackgroundPriority({super.key});

  @override
  State<BackgroundPriority> createState() => _BackgroundPriorityState();
}

class _BackgroundPriorityState extends State<BackgroundPriority> {
  final _settings = signal<_Settings?>(null);
  final _error = signal<String?>(null);
  final _value = signal<GBackgroundPriority?>(null);
  final _saving = signal(false);

  /// Bumped on each save, so "Saved" shows again.
  final _saved = signal(0);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  // With no choice made, the configuration's wait reads as the choice it
  // matches.
  static GBackgroundPriority? _matching(_Settings settings) =>
      settings.priority ??
      priorities
          .where((p) => p.secs == settings.configMaxDeferSecs)
          .firstOrNull
          ?.value;

  Future<void> _load() async {
    _error.value = null;
    try {
      final data = await getIt<GraphqlService>().run(
        GAdminBackgroundPriorityReq(
          (b) => b..fetchPolicy = FetchPolicy.NoCache,
        ),
      );
      if (!mounted) return;
      final got = data.backgroundPriority;
      final settings = (
        priority: got.priority,
        maxDeferSecs: got.maxDeferSecs,
        configMaxDeferSecs: got.configMaxDeferSecs,
      );
      batch(() {
        _settings.value = settings;
        _value.value = _matching(settings);
      });
    } on Exception catch (cause) {
      if (mounted) _error.value = cause.toString();
    }
  }

  Future<void> _pick(GBackgroundPriority next) async {
    batch(() {
      _value.value = next;
      _saving.value = true;
    });
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetBackgroundPriorityReq((b) => b.vars.priority = next),
      ),
    );
    if (!mounted) return;
    batch(() {
      _saving.value = false;
      if (data != null) {
        final got = data.setBackgroundPriority;
        _settings.value = (
          priority: got.priority,
          maxDeferSecs: got.maxDeferSecs,
          configMaxDeferSecs: got.configMaxDeferSecs,
        );
        _saved.value++;
      } else {
        final settings = _settings.value;
        _value.value = settings == null ? null : _matching(settings);
      }
    });
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final settings = _settings.value;
      if (settings == null) {
        if (_error.value case final error?) {
          return NfState.error(
            title: 'Couldn’t read what comes first',
            message: error,
            retry: () => unawaited(_load()),
          );
        }
        return const NfSkeleton(height: 180);
      }
      final config = settings.configMaxDeferSecs;
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 16,
        children: [
          NfChoices<GBackgroundPriority>(
            label: 'What comes first',
            value: _value.value,
            enabled: !_saving.value,
            onChanged: (next) => unawaited(_pick(next)),
            items: [
              for (final p in priorities)
                NfChoice(
                  value: p.value,
                  title: p.title,
                  body: p.body,
                  icon: p.icon,
                  note: p.value == GBackgroundPriority.BALANCED
                      ? 'Default'
                      : null,
                ),
            ],
          ),
          _WaitMeter(wait: settings.maxDeferSecs, saved: _saved.value),
          if (settings.priority == null &&
              !priorities.any((p) => p.secs == config))
            Text(
              'The server’s configuration sets its own wait of '
              '${waitLabel(config)}. Picking one here replaces it.',
              style: NfType.caption,
            ),
        ],
      );
    },
  );
}

/// The wait in force on a square-root scale, so a minute is still a visible
/// sliver beside three hours: the busy wait solid, the struggling one (six
/// times as long) soft beyond it.
class _WaitMeter extends StatelessWidget {
  const _WaitMeter({required this.wait, required this.saved});
  final int wait;
  final int saved;

  /// The longest choice's struggling wait.
  static const _max = 1800 * 6;

  static double _at(num secs) => math.sqrt(math.min(secs, _max) / _max);

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    return Semantics(
      label: 'How long background work waits',
      value:
          '${waitLabel(wait)} while busy, ${waitLabel(wait * 6)} while struggling',
      excludeSemantics: true,
      child: Container(
        padding: const EdgeInsets.fromLTRB(16, 14, 16, 14),
        decoration: BoxDecoration(
          color: NfColors.surface,
          borderRadius: BorderRadius.circular(NfRadii.m),
          border: Border.all(color: NfColors.line),
        ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: 10,
          children: [
            TweenAnimationBuilder<double>(
              tween: Tween(end: wait.toDouble()),
              duration: still ? Duration.zero : NfMotion.slow,
              curve: NfMotion.spring,
              builder: (context, shown, _) => LayoutBuilder(
                builder: (context, constraints) {
                  final width = constraints.maxWidth;
                  final busy = _at(shown) * width;
                  final critical = _at(shown * 6) * width;
                  return ClipRRect(
                    borderRadius: BorderRadius.circular(4),
                    child: SizedBox(
                      height: 8,
                      child: Stack(
                        children: [
                          const Positioned.fill(
                            child: ColoredBox(color: NfColors.surface2),
                          ),
                          Positioned(
                            left: 0,
                            top: 0,
                            bottom: 0,
                            width: critical,
                            child: const DecoratedBox(
                              decoration: BoxDecoration(
                                color: NfColors.accentSoft,
                                borderRadius: BorderRadius.horizontal(
                                  right: Radius.circular(4),
                                ),
                              ),
                            ),
                          ),
                          Positioned(
                            left: 0,
                            top: 0,
                            bottom: 0,
                            width: busy,
                            child: const DecoratedBox(
                              decoration: BoxDecoration(
                                color: NfColors.accent,
                                borderRadius: BorderRadius.all(
                                  Radius.circular(4),
                                ),
                              ),
                            ),
                          ),
                        ],
                      ),
                    ),
                  );
                },
              ),
            ),
            Wrap(
              spacing: 18,
              runSpacing: 6,
              crossAxisAlignment: WrapCrossAlignment.center,
              children: [
                _Key(
                  color: NfColors.accent,
                  lead: 'Waits up to ',
                  value: waitLabel(wait),
                  tail: ' while the server is busy',
                ),
                _Key(
                  color: NfColors.accentSoft,
                  outlined: true,
                  value: waitLabel(wait * 6),
                  tail: ' while it’s struggling',
                ),
                if (saved > 0) _Saved(key: ValueKey(saved)),
              ],
            ),
          ],
        ),
      ),
    );
  }
}

class _Key extends StatelessWidget {
  const _Key({
    required this.color,
    required this.value,
    required this.tail,
    this.lead = '',
    this.outlined = false,
  });

  final Color color;
  final String lead;
  final String value;
  final String tail;
  final bool outlined;

  @override
  Widget build(BuildContext context) => Row(
    mainAxisSize: MainAxisSize.min,
    children: [
      Container(
        width: 10,
        height: 10,
        decoration: BoxDecoration(
          color: color,
          borderRadius: BorderRadius.circular(3),
          border: outlined ? Border.all(color: const Color(0x66D4FF5A)) : null,
        ),
      ),
      const SizedBox(width: 7),
      Flexible(
        child: Text.rich(
          TextSpan(
            style: NfType.caption.copyWith(fontSize: 12.5),
            children: [
              TextSpan(text: lead),
              TextSpan(
                text: value,
                style: nfText(12.5, weight: 650, features: NfType.tabular),
              ),
              TextSpan(text: tail),
            ],
          ),
        ),
      ),
    ],
  );
}

/// "Saved", rising in and fading away after a pick lands.
class _Saved extends StatefulWidget {
  const _Saved({super.key});

  @override
  State<_Saved> createState() => _SavedState();
}

class _SavedState extends State<_Saved> with SingleTickerProviderStateMixin {
  late final _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1600),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_controller.isAnimating || _controller.isCompleted) return;
    if (MediaQuery.disableAnimationsOf(context)) {
      _controller.value = 0.5;
    } else {
      unawaited(_controller.forward());
    }
  }

  @override
  void dispose() {
    _controller.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => AnimatedBuilder(
    animation: _controller,
    builder: (context, child) {
      final t = _controller.value;
      final opacity = t < 0.15
          ? t / 0.15
          : t < 0.7
          ? 1.0
          : 1 - (t - 0.7) / 0.3;
      final rise = t < 0.15
          ? 4 * (1 - NfMotion.easeOut.transform(t / 0.15))
          : 0.0;
      return Opacity(
        opacity: opacity.clamp(0, 1),
        child: Transform.translate(offset: Offset(0, rise), child: child),
      );
    },
    child: Semantics(
      liveRegion: true,
      child: Text(
        'Saved',
        style: nfText(12.5, weight: 600, color: NfColors.success),
      ),
    ),
  );
}

/// Stated beside what it changes, for a panel's head.
const backgroundPriorityAbout =
    'Playback, pages and uploads never wait. This is how long background '
    'work waits for a busy host before running anyway.';
