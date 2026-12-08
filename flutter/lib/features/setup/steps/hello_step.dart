// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../../di.dart';
import '../../../services/session.dart';
import '../../../theme.dart';
import '../../../widgets/brand_mark.dart';
import '../setup_guide.dart';
import '../setup_progress.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

/// The guide's first page: what NoFlex is made of, and how long this takes.
class HelloStep extends StatefulWidget {
  const HelloStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<HelloStep> createState() => _HelloStepState();
}

class _HelloStepState extends State<HelloStep> {
  @override
  void initState() {
    super.initState();
    // Someone coming back goes on from the first step they haven't seen.
    final progress = getIt<SessionService>().setupProgress.value;
    final resume = progress.finished || progress.seen.isEmpty
        ? null
        : SetupStep.values
              .where((step) => step != SetupStep.hello && !progress.saw(step))
              .firstOrNull;
    widget.guide.setNav(
      NavSpec(
        label: resume != null ? 'Pick up where you left off' : 'Begin',
        skip: false,
        action: resume == null
            ? null
            : () async {
                widget.guide.go(resume);
                return true;
              },
      ),
    );
  }

  static const _parts = [
    (
      icon: PhosphorIconsRegular.folderOpen,
      title: 'Your files',
      body: 'Films, shows, music, books and photos stay in your folders, as they are.',
    ),
    (
      icon: PhosphorIconsRegular.cpu,
      title: 'This server',
      body: 'Reads them, prepares video for each screen, and keeps everything private to you.',
    ),
    (
      icon: PhosphorIconsRegular.plug,
      title: 'Plugins',
      body: 'Bring in posters, details and subtitles, and connect the services you already use.',
    ),
    (
      icon: PhosphorIconsRegular.television,
      title: 'Your screens',
      body: 'A browser, phones, tablets and TVs, at home or away.',
    ),
  ];

  @override
  Widget build(BuildContext context) {
    final name = getIt<SessionService>().viewer.value?.name ?? 'there';
    final hero = stepTitleStyle(context, hero: true);
    final pieces = <Widget>[
      const _Mark(),
      Text('WELCOME, ${name.toUpperCase()}', style: NfType.eyebrow),
      Text.rich(
        TextSpan(
          children: [
            const TextSpan(text: 'This server is yours.\n'),
            TextSpan(
              text: 'Let’s set it up together.',
              style: hero.copyWith(color: NfColors.text3),
            ),
          ],
        ),
        style: hero,
      ),
      ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 640),
        child: Text(
          'In about ten minutes you’ll decide what it does, how it behaves and '
          'who it’s for. Each step says what a choice means before you make '
          'it. Anything you skip waits in Administration, and every choice can '
          'be changed there later.',
          style: nfText(16.5, color: NfColors.text2, height: 1.65),
        ),
      ),
      ConstrainedBox(
        constraints: const BoxConstraints(maxWidth: 560),
        child: Container(
          padding: const EdgeInsets.fromLTRB(16, 14, 16, 18),
          decoration: BoxDecoration(
            color: const Color(0x9907080B),
            borderRadius: BorderRadius.circular(NfRadii.l),
            border: Border.all(color: NfColors.line),
          ),
          child: const FlowDiagram(
            nodes: [
              FlowNode(icon: PhosphorIconsRegular.folderOpen, title: 'Files'),
              FlowNode(glyph: BrandMark(size: 20), title: 'NoFlex', lit: true),
              FlowNode(
                glyph: Row(
                  mainAxisSize: MainAxisSize.min,
                  spacing: 4,
                  children: [
                    Icon(
                      PhosphorIconsRegular.browser,
                      size: 17,
                      color: NfColors.text2,
                    ),
                    Icon(
                      PhosphorIconsRegular.deviceMobile,
                      size: 17,
                      color: NfColors.text2,
                    ),
                    Icon(
                      PhosphorIconsRegular.television,
                      size: 17,
                      color: NfColors.text2,
                    ),
                  ],
                ),
                title: 'Screens',
              ),
            ],
            feeder: FlowNode(icon: PhosphorIconsRegular.plug, title: 'Plugins'),
          ),
        ),
      ),
      LayoutBuilder(
        builder: (context, constraints) {
          final columns = constraints.maxWidth >= 600 ? 2 : 1;
          final width = (constraints.maxWidth - 24 * (columns - 1)) / columns;
          return Wrap(
            spacing: 24,
            runSpacing: 14,
            children: [
              for (final (index, part) in _parts.indexed)
                SizedBox(
                  width: width,
                  child: FadeUp(
                    delay: Duration(milliseconds: 420 + 60 * index),
                    child: Row(
                      crossAxisAlignment: CrossAxisAlignment.start,
                      children: [
                        SIcon(part.icon, size: 38),
                        const SizedBox(width: 12),
                        Expanded(
                          child: Column(
                            crossAxisAlignment: CrossAxisAlignment.start,
                            spacing: 2,
                            children: [
                              Text(part.title, style: nfText(15, weight: 600)),
                              Text(
                                part.body,
                                style: nfText(
                                  13.5,
                                  color: NfColors.text3,
                                  height: 1.5,
                                ),
                              ),
                            ],
                          ),
                        ),
                      ],
                    ),
                  ),
                ),
            ],
          );
        },
      ),
      Align(
        alignment: Alignment.centerLeft,
        child: TextButton.icon(
          onPressed: () => widget.guide.go(SetupStep.libraries),
          style: TextButton.styleFrom(
            foregroundColor: NfColors.text3,
            padding: const EdgeInsets.symmetric(horizontal: 10),
          ),
          icon: const Icon(PhosphorIconsRegular.fastForward, size: 15),
          label: Text(
            'Just add my media for now',
            style: nfText(13.5, weight: 550, color: NfColors.text3),
          ),
        ),
      ),
    ];
    const delays = [0, 140, 200, 280, 380, 460, 460];
    return ConstrainedBox(
      constraints: const BoxConstraints(maxWidth: 820),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 18,
        children: [
          for (final (index, piece) in pieces.indexed)
            FadeUp(
              delay: Duration(milliseconds: delays[index]),
              child: piece,
            ),
        ],
      ),
    );
  }
}

/// The mark, arriving with a spring and a soft glow beneath.
class _Mark extends StatefulWidget {
  const _Mark();

  @override
  State<_Mark> createState() => _MarkState();
}

class _MarkState extends State<_Mark> with SingleTickerProviderStateMixin {
  late final _controller = AnimationController(
    vsync: this,
    duration: const Duration(milliseconds: 900),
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
    padding: const EdgeInsets.only(bottom: 8),
    child: AnimatedBuilder(
      animation: _controller,
      builder: (context, child) {
        final t = NfMotion.spring.transform(_controller.value);
        return Transform.rotate(
          angle: (1 - t) * -0.2,
          child: Transform.scale(scale: 0.6 + 0.4 * t, child: child),
        );
      },
      child: const DecoratedBox(
        decoration: BoxDecoration(
          boxShadow: [
            BoxShadow(
              color: Color(0x2ED4FF5A),
              blurRadius: 40,
              offset: Offset(0, 18),
            ),
          ],
        ),
        child: BrandMark(size: 64),
      ),
    ),
  );
}
