// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../theme.dart';
import '../../../widgets/nf_state.dart';
import '../../admin/admin_acceleration.dart';
import '../../admin/admin_playback.dart';
import '../../admin/embedding_settings.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

/// What the server works out from the media on its own, and where its models
/// run.
class SmartStep extends StatefulWidget {
  const SmartStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<SmartStep> createState() => _SmartStepState();
}

class _SmartStepState extends State<SmartStep> {
  final _inference = InferenceController();

  @override
  void dispose() {
    _inference.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => StepPage(
    eyebrow: 'What it learns from your media',
    title: 'Search and skipping',
    lead:
        'Once media is in, the server studies it in the background, on this '
        'machine. Two things come of that for everyone who watches.',
    wide: true,
    children: [
      const SGrid(
        stagger: true,
        children: [
          _Feature(
            icon: PhosphorIconsRegular.magnifyingGlass,
            title: 'Search that understands',
            body:
                '“A heist that goes wrong” finds Heat. A small language model '
                'reads each title’s story and finds the closest to what was '
                'asked, not just the same words.',
          ),
          _Feature(
            icon: PhosphorIconsRegular.fastForward,
            title: 'Skip intro and credits',
            body:
                'Intros, recaps and credits are found by comparing a season’s '
                'episodes with each other, and from providers who time them, '
                'so one press skips them.',
          ),
          _Feature(
            icon: PhosphorIconsRegular.shieldCheck,
            tone: SIconTone.ok,
            title: 'Nothing leaves',
            body:
                'Both run on this server. Your library, your searches and '
                'what you watch aren’t sent anywhere to do it.',
          ),
        ],
      ),
      SSection(
        title: 'Where models run',
        body:
            'Each kind of model runs on the processor or on graphics hardware '
            'a pack can drive. Auto takes the fastest there is.',
        child: SignalBuilder(
          builder: (context) {
            final query = _inference.query;
            final workloads = query.data.value?.inference.workloads.toList();
            if (workloads == null) {
              return query.error.value != null
                  ? SStatus(query.error.value.toString(), tone: SStatusTone.bad)
                  : const NfSkeletonRows(count: 3, height: 64);
            }
            // Photos' own models matter only once someone keeps photos; they
            // wait in a fold.
            final general = [
              for (final workload in workloads)
                if (!workload.id.startsWith('photos')) workload,
            ];
            final photos = [
              for (final workload in workloads)
                if (workload.id.startsWith('photos')) workload,
            ];
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              spacing: 6,
              children: [
                for (final workload in general) _row(workload),
                if (photos.isNotEmpty)
                  Padding(
                    padding: const EdgeInsets.only(top: 6),
                    child: Learn(
                      title: 'Photos’ models (${photos.length})',
                      icon: PhosphorIconsRegular.images,
                      openIcon: PhosphorIconsFill.images,
                      controls: true,
                      children: [
                        Column(
                          crossAxisAlignment: CrossAxisAlignment.stretch,
                          spacing: 6,
                          children: [
                            for (final workload in photos) _row(workload),
                          ],
                        ),
                      ],
                    ),
                  ),
              ],
            );
          },
        ),
      ),
      Learn(
        title: 'Choose a different search model',
        icon: PhosphorIconsRegular.brain,
        openIcon: PhosphorIconsFill.brain,
        controls: true,
        children: [
          const SSub(
            'The one that comes with the server suits most libraries. A '
            'larger model, or an embeddings service you run elsewhere, can '
            'understand more languages or subtler searches.',
          ),
          EmbeddingSettings(onChanged: _inference.query.refetch),
        ],
      ),
      Learn(
        title: 'Skip marker settings',
        icon: PhosphorIconsRegular.slidersHorizontal,
        openIcon: PhosphorIconsFill.slidersHorizontal,
        controls: true,
        children: [
          MarkerSettings(controller: widget.guide.admin, framed: false),
        ],
      ),
      const Learn(
        title: 'Why the processor is fine to start with',
        children: [
          LearnText(
            'Indexing a library for search is a one-time job per title, and '
            'the built-in model is small: a few thousand titles take minutes '
            'on most processors. Search itself takes milliseconds.',
          ),
          LearnText(
            'Finding markers compares episodes’ sound, which is light work '
            'that happens once per season. **Graphics hardware matters most '
            'for Photos**, where every picture is looked at for faces and '
            'text.',
          ),
          LearnText(
            'Nothing here holds up playback: background work makes way for '
            'people watching. You’ll choose how much on the Priorities step.',
          ),
        ],
      ),
    ],
  );

  Widget _row(InferenceWorkload workload) => Container(
    padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
    decoration: BoxDecoration(
      color: NfColors.surface,
      borderRadius: BorderRadius.circular(NfRadii.m),
      border: Border.all(color: NfColors.line),
    ),
    child: InferenceWorkloadTile(
      workload: workload,
      actions: _inference,
      compact: true,
    ),
  );
}

class _Feature extends StatelessWidget {
  const _Feature({
    required this.icon,
    required this.title,
    required this.body,
    this.tone = SIconTone.on,
  });

  final IconData icon;
  final SIconTone tone;
  final String title;
  final String body;

  @override
  Widget build(BuildContext context) => SCard(
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      spacing: 10,
      children: [
        SCardHead(icon: icon, tone: tone, title: title),
        SText(body),
      ],
    ),
  );
}
