// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../services/session.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../admin/admin_controller.dart';
import '../../admin/admin_format.dart';
import '../library_setup.dart';
import '../setup_progress.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

/// Where each step's settings live afterwards.
const _later = {
  SetupStep.hardware: AdminSection.acceleration,
  SetupStep.sources: AdminSection.plugins,
  SetupStep.libraries: AdminSection.libraries,
  SetupStep.smart: AdminSection.indexing,
  SetupStep.photos: AdminSection.photos,
  SetupStep.priorities: AdminSection.resources,
  SetupStep.keys: AdminSection.photos,
  SetupStep.requests: AdminSection.requests,
  SetupStep.sharing: AdminSection.users,
};

/// The end: what was looked at, what was left for later and where it waits,
/// and the scans still going.
class DoneStep extends StatelessWidget {
  const DoneStep(this.guide, {super.key});
  final StepContext guide;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final session = getIt<SessionService>();
      final setup = getIt<LibrarySetup>();
      final progress = session.setupProgress.value;
      final steps = [
        for (final step in SetupStep.values)
          if (step != SetupStep.hello && step != SetupStep.done) step,
      ];
      final skipped = steps.where((step) => !progress.saw(step));
      final libraries = session.libraries.value;
      final running = setup.running.value;
      final found = setup.scans.value.values.fold(
        0,
        (sum, scan) =>
            sum +
            (scan.state == GScanState.COMPLETED ? scan.summary?.added ?? 0 : 0),
      );
      final lead = running
          ? 'Scanning carries on in the background. Titles appear on Home as '
                'they’re found, so you can start now.'
          : found > 0
          ? '${plural(found, 'title')} ${found == 1 ? 'is' : 'are'} in and ready.'
          : libraries.isNotEmpty
          ? 'Your libraries are set up. Titles appear on Home as the scans '
                'find them.'
          : 'Add a library whenever you’re ready, from Administration → '
                'Libraries.';
      final title = stepTitleStyle(context, hero: true);
      final pieces = <Widget>[
        Text('SETUP COMPLETE', style: NfType.eyebrow),
        Text('You’re all set.', style: title),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 600),
          child: Text(
            lead,
            style: nfText(16.5, color: NfColors.text2, height: 1.6),
          ),
        ),
        Container(
          padding: const EdgeInsets.all(18),
          decoration: BoxDecoration(
            color: const Color(0xB307080B),
            borderRadius: BorderRadius.circular(NfRadii.l),
            border: Border.all(color: NfColors.line),
          ),
          child: LayoutBuilder(
            builder: (context, constraints) {
              final columns = constraints.maxWidth >= 560 ? 2 : 1;
              final width =
                  (constraints.maxWidth - 24 * (columns - 1)) / columns;
              return Wrap(
                spacing: 24,
                children: [
                  for (final (index, step) in steps.indexed)
                    SizedBox(
                      width: width,
                      child: FadeUp(
                        delay: Duration(milliseconds: 420 + 40 * index),
                        child: _RecapRow(
                          step: step,
                          seen: progress.saw(step),
                          onLater: () {
                            final section = _later[step];
                            if (section != null) {
                              guide.toAdmin(section);
                            } else {
                              guide.go(step);
                            }
                          },
                          later: _later.containsKey(step)
                              ? 'In Administration'
                              : 'Go back',
                        ),
                      ),
                    ),
                ],
              );
            },
          ),
        ),
        if (skipped.isNotEmpty)
          const SSub(
            'Anything skipped waits in Administration, and this guide stays '
            'there under Setup guide.',
          ),
        Wrap(
          spacing: 10,
          runSpacing: 10,
          children: [
            NfButton(
              label: 'Start watching',
              style: NfButtonStyle.primary,
              size: NfButtonSize.large,
              trailing: const Icon(PhosphorIconsRegular.arrowRight),
              onPressed: () => guide.finish(),
            ),
            NfButton(
              label: 'Administration',
              style: NfButtonStyle.ghost,
              size: NfButtonSize.large,
              icon: const Icon(PhosphorIconsRegular.gearSix),
              onPressed: () => guide.finish(admin: true),
            ),
          ],
        ),
      ];
      return ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 760),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          spacing: 16,
          children: [
            const _Seal(),
            for (final piece in pieces)
              FadeUp(delay: const Duration(milliseconds: 300), child: piece),
          ],
        ),
      );
    },
  );
}

class _RecapRow extends StatelessWidget {
  const _RecapRow({
    required this.step,
    required this.seen,
    required this.later,
    required this.onLater,
  });

  final SetupStep step;
  final bool seen;
  final String later;
  final VoidCallback onLater;

  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.symmetric(vertical: 6),
    child: Row(
      children: [
        Container(
          width: 20,
          height: 20,
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: seen ? NfColors.accent : null,
            border: Border.all(
              color: seen ? NfColors.accent : NfColors.lineStrong,
              width: 1.5,
            ),
          ),
          child: seen
              ? const Icon(
                  PhosphorIconsBold.check,
                  size: 11,
                  color: NfColors.accentInk,
                )
              : null,
        ),
        const SizedBox(width: 10),
        Expanded(
          child: Text(
            step.label,
            style: nfText(14, color: seen ? NfColors.text2 : NfColors.text3),
          ),
        ),
        if (!seen)
          InkWell(
            onTap: onLater,
            borderRadius: BorderRadius.circular(NfRadii.xs),
            child: Padding(
              padding: const EdgeInsets.symmetric(horizontal: 4, vertical: 2),
              child: Text(
                later,
                style: nfText(12.5, weight: 600, color: NfColors.text2)
                    .copyWith(
                      decoration: TextDecoration.underline,
                      decorationColor: NfColors.text3,
                    ),
              ),
            ),
          ),
      ],
    ),
  );
}

/// A ring drawing itself round, then the tick inside it.
class _Seal extends StatefulWidget {
  const _Seal();

  @override
  State<_Seal> createState() => _SealState();
}

class _SealState extends State<_Seal> with SingleTickerProviderStateMixin {
  late final _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 1280),
  );

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    if (_controller.isAnimating || _controller.isCompleted) return;
    if (MediaQuery.disableAnimationsOf(context)) {
      _controller.value = 1;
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
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(bottom: 4),
    child: Semantics(
      label: 'Setup complete',
      child: CustomPaint(
        size: const Size.square(72),
        painter: _SealPainter(_controller),
      ),
    ),
  );
}

class _SealPainter extends CustomPainter {
  _SealPainter(this.progress) : super(repaint: progress);
  final Animation<double> progress;

  // As the web's: the ring from 120 ms over 900, the tick from 760 over 520,
  // within 1280.
  static const _ring = Interval(
    120 / 1280,
    1020 / 1280,
    curve: NfMotion.easeOut,
  );
  static const _tick = Interval(760 / 1280, 1, curve: NfMotion.easeOut);

  @override
  void paint(Canvas canvas, Size size) {
    canvas.scale(size.width / 64);
    final ring = _ring.transform(progress.value);
    final tick = _tick.transform(progress.value);
    final rect = Rect.fromCircle(center: const Offset(32, 32), radius: 29);
    canvas.drawCircle(
      const Offset(32, 32),
      29,
      Paint()
        ..color = NfColors.accentSoft.withValues(
          alpha: NfColors.accentSoft.a * ring,
        ),
    );
    canvas.drawArc(
      rect,
      -math.pi / 2,
      2 * math.pi * ring,
      false,
      Paint()
        ..color = NfColors.accent
        ..style = PaintingStyle.stroke
        ..strokeWidth = 2.5,
    );
    if (tick <= 0) return;
    final path = Path()
      ..moveTo(20, 33)
      ..lineTo(28, 41)
      ..lineTo(44, 23);
    final metric = path.computeMetrics().first;
    canvas.drawPath(
      metric.extractPath(0, metric.length * tick),
      Paint()
        ..color = NfColors.accent
        ..style = PaintingStyle.stroke
        ..strokeWidth = 4.5
        ..strokeCap = StrokeCap.round
        ..strokeJoin = StrokeJoin.round,
    );
  }

  @override
  bool shouldRepaint(_SealPainter old) => false;
}
