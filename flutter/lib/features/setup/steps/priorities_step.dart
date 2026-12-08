// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../../../theme.dart';
import '../../admin/background_priority.dart';
import '../setup_progress.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

const _work = [
  'scanning folders',
  'fetching details',
  'indexing for search',
  'finding skip markers',
  'studying photos',
  'making optimized copies',
  'plugins’ own tasks',
];

/// What the server puts first when there's more to do than it can do at once.
class PrioritiesStep extends StatelessWidget {
  const PrioritiesStep(this.guide, {super.key});
  final StepContext guide;

  @override
  Widget build(BuildContext context) => StepPage(
    eyebrow: 'When there’s a lot to do',
    title: 'Priorities',
    lead:
        'Everything you’ve set up so far is background work: nobody is '
        'waiting on it. Playing something, opening a page or uploading a '
        'photo always goes first. What you decide here is how patiently the '
        'rest waits its turn.',
    wide: true,
    children: [
      const BackgroundPriority(),
      SGrid(
        children: [
          _Link(
            icon: PhosphorIconsRegular.stack,
            title: 'Which source wins',
            subtitle: 'For films, shows, music and books',
            body: 'Decided on Where details come from.',
            onTap: () => guide.go(SetupStep.sources),
          ),
          _Link(
            icon: PhosphorIconsRegular.brain,
            title: 'Where models run',
            subtitle: 'Processor or graphics hardware',
            body: 'Decided on Search and skipping.',
            onTap: () => guide.go(SetupStep.smart),
          ),
        ],
      ),
      Learn(
        title: 'How the server knows it’s busy',
        figure: Wrap(
          spacing: 8,
          runSpacing: 8,
          children: [
            for (final (icon, label, lit) in const [
              (PhosphorIconsRegular.cpu, 'Processor', false),
              (PhosphorIconsRegular.memory, 'Memory', false),
              (PhosphorIconsRegular.hardDrives, 'Disks', false),
              (PhosphorIconsRegular.wifiHigh, 'Network', false),
              (PhosphorIconsFill.play, 'Someone watching', true),
            ])
              Container(
                padding: const EdgeInsets.symmetric(
                  horizontal: 11,
                  vertical: 7,
                ),
                decoration: BoxDecoration(
                  color: lit ? NfColors.accentSoft : NfColors.surface2,
                  borderRadius: BorderRadius.circular(NfRadii.s),
                ),
                child: Row(
                  mainAxisSize: MainAxisSize.min,
                  spacing: 7,
                  children: [
                    Icon(
                      icon,
                      size: 15,
                      color: lit ? NfColors.accent : NfColors.text2,
                    ),
                    Text(
                      label,
                      style: nfText(
                        12.5,
                        weight: 550,
                        color: lit ? NfColors.accent : NfColors.text2,
                      ),
                    ),
                  ],
                ),
              ),
          ],
        ),
        children: [
          const LearnText(
            'Every couple of seconds the server reads how hard its processor, '
            'memory, disks and network are working. A brief spike changes '
            'nothing; a sustained load makes it **busy**, and a severe one, '
            'like memory running short, **struggling**.',
          ),
          const LearnText(
            'While someone is watching, it calls itself busy sooner, so a film '
            'never stutters because a scan picked that moment.',
          ),
          LearnText(
            'Busy, background work waits; past the wait you choose, it does '
            'one piece and waits again, so it always finishes eventually. '
            'What waits: ${_work.join(', ')}.',
          ),
        ],
      ),
    ],
  );
}

class _Link extends StatelessWidget {
  const _Link({
    required this.icon,
    required this.title,
    required this.subtitle,
    required this.body,
    required this.onTap,
  });

  final IconData icon;
  final String title;
  final String subtitle;
  final String body;
  final VoidCallback onTap;

  @override
  Widget build(BuildContext context) => SCard(
    onTap: onTap,
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 10,
      children: [
        SCardHead(
          icon: icon,
          title: title,
          subtitle: subtitle,
          trailing: const Icon(
            PhosphorIconsRegular.arrowRight,
            size: 16,
            color: NfColors.text3,
          ),
        ),
        SText(body),
      ],
    ),
  );
}
