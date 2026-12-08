// SPDX-License-Identifier: AGPL-3.0-only

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../graphql/__generated__/schema.schema.gql.dart';
import '../../../graphql/queries/__generated__/admin_transcoder.data.gql.dart';
import '../../../graphql/queries/__generated__/admin_transcoder.req.gql.dart';
import '../../../graphql/query.dart';
import '../../../services/graphql.dart';
import '../../../theme.dart';
import '../../../widgets/nf_state.dart';
import '../../admin/admin_acceleration.dart';
import '../../admin/admin_format.dart';
import '../../admin/storage_folders.dart';
import '../setup_widgets.dart';
import '../step_context.dart';

const _backends = {
  'software': 'the processor',
  'vaapi': 'VA-API',
  'nvenc': 'NVIDIA NVENC',
  'qsv': 'Intel Quick Sync',
  'amf': 'AMD AMF',
  'videotoolbox': 'VideoToolbox',
  'mf': 'Media Foundation',
  'cuda': 'NVIDIA',
};

String? _codecOf(String encoder) {
  if (encoder.contains('av1')) return 'AV1';
  if (encoder.contains('hevc') || encoder.contains('h265')) return 'HEVC';
  if (encoder.contains('h264')) return 'H.264';
  if (encoder.contains('vp9')) return 'VP9';
  return null;
}

/// Two of the same card read as one name with a count.
String _named(Iterable<InferenceHardware> devices) {
  final counts = <String, int>{};
  for (final device in devices) {
    counts[device.label] = (counts[device.label] ?? 0) + 1;
  }
  return counts.entries
      .map(
        (entry) =>
            entry.value > 1 ? '${entry.value} × ${entry.key}' : entry.key,
      )
      .join(', ');
}

/// What this server's hardware can do for video and for models, and where it
/// keeps its data.
class HardwareStep extends StatefulWidget {
  const HardwareStep(this.guide, {super.key});
  final StepContext guide;

  @override
  State<HardwareStep> createState() => _HardwareStepState();
}

class _HardwareStepState extends State<HardwareStep> {
  final _transcoder = Query(
    getIt<GraphqlService>().client,
    GAdminTranscoderReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
  );
  // Asking for `inference` loads ONNX Runtime on the server; this page is
  // about exactly that.
  final _inference = InferenceController();

  @override
  void dispose() {
    _transcoder.dispose();
    _inference.dispose();
    super.dispose();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final video = _transcoder.data.value?.transcoderInfo;
      final ai = _inference.query.data.value?.inference;
      final gpus = ai?.hardware.toList() ?? const <InferenceHardware>[];
      final driven = gpus
          .where((device) => device.backends.isNotEmpty)
          .toList();
      final packs = ai?.packs.toList() ?? const <AcceleratorPack>[];
      final recommended = packs.where((pack) => pack.recommended).toList();
      final others = packs.where((pack) => !pack.recommended).toList();
      return StepPage(
        eyebrow: 'What it’s working with',
        title: 'This server',
        lead:
            'Before anything else, here’s what this machine can do. Two kinds '
            'of work lean on its hardware: converting video for screens that '
            'can’t play a file as it is, and running the models behind search '
            'and Photos.',
        wide: true,
        children: [
          SGrid(
            minWidth: 300,
            fit: true,
            children: [
              _videoCard(video, gpus),
              _modelsCard(ai, gpus, driven, recommended),
            ],
          ),
          if (gpus.isNotEmpty)
            SSection(
              title: 'Found in this server',
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                spacing: 8,
                children: [
                  for (final (index, device) in gpus.indexed)
                    FadeUp(
                      delay: NfMotion.staggerStep * index,
                      child: _DeviceRow(device),
                    ),
                ],
              ),
            ),
          if (recommended.isNotEmpty && ai != null)
            SSection(
              title: 'Recommended for your hardware',
              body:
                  'A pack is the vendor’s own runtime for its chips, '
                  'downloaded once and kept in the data folder. You can '
                  'remove it later.',
              child: _packs(recommended, ai),
            ),
          const Learn(
            title: 'Playing as it is, or converting on the fly',
            figure: FlowDiagram(
              nodes: [
                FlowNode(
                  icon: PhosphorIconsRegular.filmStrip,
                  title: 'The file',
                  detail: 'AV1, HEVC…',
                ),
                FlowNode(
                  icon: PhosphorIconsRegular.monitorPlay,
                  title: 'Can the screen play it?',
                  lit: true,
                ),
                FlowNode(
                  title: 'Yes: sent as is',
                  detail: 'No: converted as it plays',
                ),
              ],
            ),
            children: [
              LearnText(
                'When you press play, NoFlex asks the screen what it can '
                'decode. If it can play the file, the file is **sent as it '
                'is**, at full quality, costing the server almost nothing.',
              ),
              LearnText(
                'If it can’t (an old TV that doesn’t know AV1, say, or a phone '
                'on a slow connection), the server **converts it as it '
                'plays**. That’s the heavy part, and graphics hardware does it '
                'many times faster than a processor, for many viewers at once.',
              ),
              LearnText(
                'Models are similar: they run on the processor anywhere, and a '
                'graphics card or neural processor makes them quicker.',
              ),
            ],
          ),
          const Learn(
            title: 'Where NoFlex keeps its data',
            icon: PhosphorIconsRegular.folderOpen,
            openIcon: PhosphorIconsFill.folderOpen,
            controls: true,
            children: [
              SSub(
                'The defaults suit most servers. Move them to put the '
                'database on a disk that’s backed up, or conversions on a '
                'fast disk with room.',
              ),
              StorageFolders(),
            ],
          ),
          if (others.isNotEmpty && ai != null)
            Learn(
              title: 'Other accelerator packs',
              icon: PhosphorIconsRegular.package,
              openIcon: PhosphorIconsFill.package,
              controls: true,
              children: [_packs(others, ai)],
            ),
          const SSub(
            'Fine-tuning for each is in Administration → Transcoding and '
            'Acceleration.',
            icon: PhosphorIconsRegular.info,
          ),
        ],
      );
    },
  );

  Widget _packs(List<AcceleratorPack> packs, InferenceInfo ai) => Column(
    crossAxisAlignment: CrossAxisAlignment.stretch,
    spacing: 10,
    children: [
      for (final pack in packs)
        SCard(
          padding: const EdgeInsets.all(16),
          child: AcceleratorPackTile(pack: pack, info: ai, actions: _inference),
        ),
    ],
  );

  Widget _videoCard(
    GAdminTranscoderData_transcoderInfo? video,
    List<InferenceHardware> gpus,
  ) {
    final failure = _transcoder.error.value;
    final Widget body;
    if (video == null && failure == null) {
      body = const NfSkeleton(height: 40);
    } else if (video == null) {
      body = SStatus(failure.toString(), tone: SStatusTone.bad);
    } else if (video.hardwareAccelerated) {
      final codecs = <String>{
        for (final encoder in video.encoders)
          if (encoder.available &&
              encoder.media == GCodecMediaKind.VIDEO &&
              encoder.backend != 'software')
            ?_codecOf(encoder.name),
      };
      final backend = video.resolvedBackend;
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          SStatus(
            'Uses ${_backends[backend] ?? backend}',
            tone: SStatusTone.ok,
          ),
          SText(
            'Video that needs converting is done on the graphics hardware: '
            'fast, and the processor stays free.'
            '${codecs.isEmpty ? '' : ' It can make ${codecs.join(', ')}.'}',
          ),
        ],
      );
    } else {
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          const SStatus(
            'Converts on the processor',
            icon: PhosphorIconsRegular.cpu,
          ),
          SText(
            gpus.isNotEmpty
                ? 'Graphics hardware is here, but the video tools can’t reach '
                      'it, so conversions run on the processor. '
                      'Administration → Transcoding shows why.'
                : 'No graphics hardware was found, so conversions run on the '
                      'processor. Most screens play most files as they are, '
                      'so this matters less than it sounds.',
          ),
        ],
      );
    }
    final accelerated = video?.hardwareAccelerated == true;
    return SCard(
      tone: accelerated
          ? STone.good
          : video != null && gpus.isNotEmpty
          ? STone.attention
          : STone.none,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 12,
        children: [
          SCardHead(
            icon: PhosphorIconsRegular.filmStrip,
            tone: accelerated ? SIconTone.ok : SIconTone.plain,
            title: 'Video',
            subtitle: 'Converting for each screen',
          ),
          body,
          if (video?.fellBack == true)
            SStatus(
              'The configured ${video!.configuredHwaccel} wasn’t available.',
              tone: SStatusTone.warn,
            ),
        ],
      ),
    );
  }

  Widget _modelsCard(
    InferenceInfo? ai,
    List<InferenceHardware> gpus,
    List<InferenceHardware> driven,
    List<AcceleratorPack> recommended,
  ) {
    final failure = _inference.query.error.value;
    final Widget body;
    if (ai == null && failure == null) {
      body = const NfSkeleton(height: 40);
    } else if (ai == null) {
      body = SStatus(failure.toString(), tone: SStatusTone.bad);
    } else if (ai.runtimeError case final error?) {
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          const SStatus(
            'The model runtime couldn’t load',
            tone: SStatusTone.bad,
          ),
          SText(error),
        ],
      );
    } else if (driven.isNotEmpty) {
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          SStatus('Can use ${_named(driven)}', tone: SStatusTone.ok),
          const SText(
            'Models run on it where they’re set to, and fall back to the '
            'processor if they can’t.',
          ),
        ],
      );
    } else if (recommended.isNotEmpty) {
      body = Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          SStatus(
            'One download away from ${_named(gpus)}',
            tone: SStatusTone.warn,
            icon: PhosphorIconsRegular.package,
          ),
          const SText(
            'The model runtime comes able to use the processor only. Install '
            'the pack below to use the graphics hardware too.',
          ),
        ],
      );
    } else {
      body = const Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        spacing: 8,
        children: [
          SStatus('Runs on the processor', icon: PhosphorIconsRegular.cpu),
          SText(
            'That’s plenty for search. Finding faces and text in a large '
            'photo library takes longer, but runs in the background.',
          ),
        ],
      );
    }
    return SCard(
      tone: driven.isNotEmpty
          ? STone.good
          : recommended.isNotEmpty
          ? STone.attention
          : STone.none,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 12,
        children: [
          SCardHead(
            icon: PhosphorIconsRegular.brain,
            tone: driven.isNotEmpty ? SIconTone.ok : SIconTone.plain,
            title: 'Models',
            subtitle: 'Search, faces, places and text in photos',
          ),
          body,
        ],
      ),
    );
  }
}

class _DeviceRow extends StatelessWidget {
  const _DeviceRow(this.device);
  final InferenceHardware device;

  @override
  Widget build(BuildContext context) {
    final memory = device.memoryTotal;
    final ready = device.backends.isNotEmpty;
    return Container(
      padding: const EdgeInsets.symmetric(horizontal: 14, vertical: 10),
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(NfRadii.m),
        border: Border.all(color: NfColors.line),
      ),
      child: Row(
        children: [
          SIcon(
            PhosphorIconsRegular.graphicsCard,
            tone: ready ? SIconTone.on : SIconTone.plain,
            size: 36,
          ),
          const SizedBox(width: 12),
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                Text(device.label, style: nfText(14.5, weight: 600)),
                Text(
                  '${device.kind.name}${memory == null ? '' : ' · ${size(memory)}'}',
                  style: NfType.caption,
                ),
              ],
            ),
          ),
          const SizedBox(width: 10),
          SStatus(
            ready ? device.backends.first : 'Not driven yet',
            tone: ready ? SStatusTone.ok : SStatusTone.plain,
            icon: ready ? null : PhosphorIconsRegular.minusCircle,
          ),
        ],
      ),
    );
  }
}
