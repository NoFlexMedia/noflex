// SPDX-License-Identifier: AGPL-3.0-only
//
// Photos' pinned models, and music's beside them, and where each stands, as
// the web's `PhotoModels.svelte`: downloaded the first time it's needed, or placed
// in the plugins' assets folder by hand. A model whose license allows only
// some uses waits for an administrator to read its terms and accept them.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/download_photo_analysis_model.req.gql.dart';
import '../../graphql/queries/__generated__/photo_analysis_models.req.gql.dart';
import '../../graphql/queries/__generated__/photo_analysis_models_updates.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/photo_analysis_model_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_state.dart';
import 'admin_format.dart';
import 'admin_widgets.dart';

typedef _Model = GPhotoAnalysisModelFields;

String _use(GPhotoAnalysisKind kind) => switch (kind) {
  GPhotoAnalysisKind.SEMANTIC => 'Search by what’s in a photo',
  GPhotoAnalysisKind.FACES => 'People',
  GPhotoAnalysisKind.PETS => 'Pets',
  GPhotoAnalysisKind.TEXT => 'Text in photos',
  GPhotoAnalysisKind.LABELS => 'Labels',
  GPhotoAnalysisKind.PLACES => 'Places',
  GPhotoAnalysisKind.DUPLICATES => 'Duplicates',
  GPhotoAnalysisKind.MUSIC => 'Music by its sound, moods and styles',
  _ => kind.name,
};

/// Each model as a card. With [header], the panel says what they are first;
/// the setup guide's own heading does that there.
class PhotoModels extends StatefulWidget {
  const PhotoModels({super.key, this.header = true});
  final bool header;

  @override
  State<PhotoModels> createState() => _PhotoModelsState();
}

class _PhotoModelsState extends State<PhotoModels> {
  late final LiveQuery<List<_Model>> _live;
  final _busy = signal<String?>(null);

  @override
  void initState() {
    super.initState();
    final graphql = getIt<GraphqlService>();
    _live = LiveQuery(
      graphql,
      feeds: [
        LiveFeed.of(
          GPhotoAnalysisModelsUpdatesReq(
            (b) => b..fetchPolicy = FetchPolicy.NoCache,
          ),
          (_, data) => data.photoAnalysisModels.toList(),
        ),
      ],
      fetch: () async => (await graphql.run(
        GPhotoAnalysisModelsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
      )).photoAnalysisModels.toList(),
      every: (_) => const Duration(seconds: 5),
    );
  }

  @override
  void dispose() {
    _live.dispose();
    super.dispose();
  }

  static bool _unaccepted(_Model model) =>
      model.needsAcceptance && !model.accepted;

  Future<void> _fetch(_Model model) async {
    _busy.value = model.name;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GDownloadPhotoAnalysisModelReq((b) => b.vars.name = model.name),
      ),
      success: _unaccepted(model)
          ? 'Accepted ${model.name}’s terms; downloading it'
          : 'Downloading ${model.name}',
    );
    if (!mounted) return;
    _busy.value = null;
    if (done != null) _live.refetch();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final models = _live.data.value;
      final Widget body;
      if (models == null) {
        body = _live.error.value != null
            ? NfState.error(
                title: 'Couldn’t read Photos’ models',
                message: _live.error.value.toString(),
                retry: _live.refetch,
              )
            : const NfSkeletonRows(count: 3, height: 70);
      } else {
        body = AdminColumns(
          minWidth: 280,
          gap: 8,
          children: [for (final model in models) _card(model)],
        );
      }
      if (!widget.header) return body;
      return NfPanel(
        child: AdminStack(
          children: [
            Row(
              crossAxisAlignment: CrossAxisAlignment.start,
              children: [
                const Icon(PhosphorIconsRegular.brain, color: NfColors.text2),
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    spacing: 4,
                    children: [
                      Text('Models', style: NfType.label),
                      Text(
                        'What finds people, places and text in everyone’s '
                        'photos, and hears what music sounds like. The server '
                        'downloads each from its pinned source the first time '
                        'it’s needed, and checks it '
                        'against its hash. One placed in the plugins’ assets '
                        'folder (plugin.assets_dir) is used instead.',
                        style: NfType.small,
                      ),
                    ],
                  ),
                ),
              ],
            ),
            body,
          ],
        ),
      );
    },
  );

  Widget _card(_Model model) {
    final busy = _busy.value == model.name;
    final (label, tone) = switch (model.state) {
      GPhotoModelState.READY => ('Ready', ChipTone.success),
      GPhotoModelState.DOWNLOADING => ('Downloading', ChipTone.progress),
      GPhotoModelState.NOT_DOWNLOADED => ('Not downloaded', ChipTone.neutral),
      GPhotoModelState.FAILED => ('Failed', ChipTone.danger),
      GPhotoModelState.DISABLED => ('Off', ChipTone.warning),
      _ => (model.state.name, ChipTone.neutral),
    };
    final total = model.totalBytes;
    final done = model.downloadedBytes;
    final unaccepted = _unaccepted(model);
    Widget action(String text, {bool primary = false}) => Align(
      alignment: Alignment.centerRight,
      child: NfButton(
        label: text,
        size: NfButtonSize.small,
        style: primary ? NfButtonStyle.primary : NfButtonStyle.surface,
        busy: busy,
        onPressed: busy ? null : () => unawaited(_fetch(model)),
      ),
    );
    return Container(
      padding: const EdgeInsets.fromLTRB(12, 10, 12, 12),
      decoration: BoxDecoration(
        color: NfColors.surface,
        borderRadius: BorderRadius.circular(NfRadii.m),
        border: Border.all(color: NfColors.line),
      ),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 6,
        children: [
          Row(
            children: [
              Expanded(
                child: Text(
                  model.kinds.map(_use).join(', '),
                  style: nfText(14, weight: 600),
                ),
              ),
              const SizedBox(width: 8),
              NfChip(
                label,
                tone: tone,
                leading: model.state == GPhotoModelState.DOWNLOADING
                    ? const ChipSpinner()
                    : null,
              ),
            ],
          ),
          Text(
            [
              model.name,
              if (model.state == GPhotoModelState.READY &&
                  (model.sizeBytes ?? 0) > 0)
                size(model.sizeBytes),
            ].join(' · '),
            style: NfType.mono.copyWith(fontSize: 11.5),
          ),
          if (model.state == GPhotoModelState.DOWNLOADING) ...[
            if (total != null && total > 0) ...[
              Meter(
                pct: ratio(done, total),
                warn: 101,
                bad: 101,
                thin: true,
                label: 'Downloaded',
              ),
              Text(
                '${size(done)} of ${size(total)} · ${ratio(done, total).floor()}%',
                style: NfType.caption,
              ),
            ] else
              Text(
                done > 0 ? '${size(done)} so far' : 'Starting…',
                style: NfType.caption,
              ),
          ] else if (model.state == GPhotoModelState.FAILED) ...[
            Text(
              model.error ?? 'The download failed.',
              style: nfText(12, color: NfColors.danger),
            ),
            action('Try again'),
          ] else if (model.state == GPhotoModelState.NOT_DOWNLOADED)
            Text(
              model.kinds.contains(GPhotoAnalysisKind.MUSIC)
                  ? 'Downloads when a music library first needs it.'
                  : 'Downloads when Photos first needs it.',
              style: NfType.caption,
            )
          else if (model.state == GPhotoModelState.DISABLED &&
              !model.downloadable)
            Text(
              'Comes with the server’s release bundle. Put ${model.name}/ in '
              'the assets folder to use it.',
              style: NfType.caption,
            )
          else if (model.state == GPhotoModelState.DISABLED && unaccepted) ...[
            Container(
              padding: const EdgeInsets.all(10),
              decoration: BoxDecoration(
                color: NfColors.surface2,
                borderRadius: BorderRadius.circular(NfRadii.s),
              ),
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                spacing: 4,
                children: [
                  Text(
                    'This model’s license doesn’t let NoFlex ship it, so the '
                    'server downloads it only once you accept its terms for '
                    'this server.',
                    style: NfType.small,
                  ),
                  Text('License: ${model.license}', style: NfType.small),
                  // Only provider credits open a browser; the terms' address
                  // is there to copy.
                  InkWell(
                    onTap: () => unawaited(_copy(model.source)),
                    child: Text(
                      'Terms: ${model.source}',
                      style: nfText(12.5, color: NfColors.accent),
                    ),
                  ),
                ],
              ),
            ),
            action('Accept and download', primary: true),
          ] else if (model.state == GPhotoModelState.DISABLED) ...[
            Text(
              'Automatic downloads are off (models.download).',
              style: NfType.caption,
            ),
            action('Download now'),
          ],
          if (model.state != GPhotoModelState.DISABLED || !unaccepted)
            Text(model.license, style: NfType.caption),
        ],
      ),
    );
  }

  static Future<void> _copy(String text) async {
    await Clipboard.setData(ClipboardData(text: text));
    getIt<ToastService>().show('Address copied', kind: ToastKind.success);
  }
}
