// SPDX-License-Identifier: AGPL-3.0-only
//
// The parts of the search index's "Your own model": the form that chooses a
// model from the models folder, downloading one from Hugging Face, and the
// folder's contents.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/cancel_embedding_model_download.req.gql.dart';
import '../../graphql/queries/__generated__/delete_embedding_model_folder.req.gql.dart';
import '../../graphql/queries/__generated__/download_embedding_model.req.gql.dart';
import '../../graphql/queries/__generated__/hugging_face_model.data.gql.dart';
import '../../graphql/queries/__generated__/hugging_face_model.req.gql.dart';
import '../../graphql/queries/__generated__/local_embedding_settings.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/local_embedding_model_fields.data.gql.dart';
import '../../services/graphql.dart';
import '../../services/tokens.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_chip.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import 'admin_format.dart';
import 'admin_widgets.dart';

/// The model in use or the one on trial.
typedef ChosenModel = GLocalEmbeddingModelFields;
typedef ModelFolder = GLocalEmbeddingSettingsData_localEmbedding_folders;
typedef ModelDownload = GLocalEmbeddingSettingsData_localEmbedding_download;
typedef _HubRepo = GHuggingFaceModelData_huggingFaceModel;

/// Prompt formats the common retrieval models were trained with.
const templatePresets = [
  (name: 'Plain', query: '{query}', document: '{title}. {text}'),
  (name: 'E5', query: 'query: {query}', document: 'passage: {title}. {text}'),
  (
    name: 'BGE',
    query: 'Represent this sentence for searching relevant passages: {query}',
    document: '{title}. {text}',
  ),
  (
    name: 'Nomic',
    query: 'search_query: {query}',
    document: 'search_document: {title}. {text}',
  ),
];

const minTokens = 16;
const maxTokens = 2048;
const defaultTokens = 256;

/// The graph a folder or repository most likely means: the export Optimum
/// writes, then the usual root one, then whatever comes first.
String? preferredModelFile(Iterable<String> files) {
  if (files.isEmpty) return null;
  for (final likely in const ['onnx/model.onnx', 'model.onnx']) {
    if (files.contains(likely)) return likely;
  }
  return files.first;
}

/// Folders a model can be chosen from: a tokenizer and at least one graph.
bool usableFolder({
  required String? tokenizerFile,
  required Iterable<String> modelFiles,
}) => tokenizerFile != null && modelFiles.isNotEmpty;

/// What's wrong with the model form, before the server is asked.
String? modelFormProblem({
  required String? folder,
  required String? modelFile,
  required String queryTemplate,
  required String documentTemplate,
  required String maxTokensText,
  required String truncateText,
}) {
  if (folder == null) return 'Choose a folder.';
  if (modelFile == null) return 'Choose an ONNX file.';
  if (!queryTemplate.contains('{query}')) {
    return 'The query template must include {query}.';
  }
  if (!documentTemplate.contains('{title}') &&
      !documentTemplate.contains('{text}')) {
    return 'The document template must include {title} or {text}.';
  }
  final tokens = int.tryParse(maxTokensText.trim());
  if (tokens == null || tokens < minTokens || tokens > maxTokens) {
    return 'Max tokens must be from $minTokens to $maxTokens.';
  }
  final truncate = truncateText.trim();
  if (truncate.isNotEmpty) {
    final dimensions = int.tryParse(truncate);
    if (dimensions == null || dimensions < 1) {
      return 'Dimensions to keep must be a whole number, or blank for all.';
    }
  }
  return null;
}

/// The server's messages start lowercase, to read inside a sentence.
String sentence(String message) => message.isEmpty
    ? message
    : '${message[0].toUpperCase()}${message.substring(1)}';

String shortRevision(String? revision) =>
    revision == null ? '' : revision.substring(0, revision.length.clamp(0, 7));

/// `repo@abc1234`, or just the repository when the revision is unknown.
String repoAt(String repo, String? revision) {
  final short = shortRevision(revision);
  return short.isEmpty ? repo : '$repo@$short';
}

/// How a finished trial ends the admin's attempt; null while it's testing.
/// No trial at all means the server restarted mid-test.
({bool saved, String? error})? trialOutcome(
  GLocalEmbeddingTrialPhase? phase,
  String? error,
) => switch (phase) {
  GLocalEmbeddingTrialPhase.TESTING => null,
  GLocalEmbeddingTrialPhase.SAVED => (saved: true, error: null),
  null => (saved: false, error: 'The test stopped before it finished.'),
  _ => (saved: false, error: sentence(error ?? 'The model failed its test.')),
};

String poolingLabel(GEmbeddingPooling pooling) => switch (pooling) {
  GEmbeddingPooling.MEAN => 'Mean',
  GEmbeddingPooling.CLS => 'CLS',
  _ => 'Auto',
};

/// What the model form holds. The section owns it, so a finished download can
/// preselect its folder.
class ModelFormState {
  final open = signal(false);
  final folder = signal<String?>(null);
  final modelFile = signal<String?>(null);
  final pooling = signal(GEmbeddingPooling.AUTO);

  /// The preset the templates match, until either is typed in.
  final preset = signal<String?>(templatePresets.first.name);
  final saving = signal(false);
  final error = signal<String?>(null);

  final queryTemplate = TextEditingController();
  final documentTemplate = TextEditingController();
  final maxTokensText = TextEditingController();
  final truncate = TextEditingController();

  /// Opens the form on [current], or on a fresh model in the first usable
  /// folder.
  void start(ChosenModel? current, List<ModelFolder> folders) {
    batch(() {
      error.value = null;
      if (current != null) {
        folder.value = current.folder;
        modelFile.value = current.modelFile;
        pooling.value = current.pooling;
        queryTemplate.text = current.queryTemplate;
        documentTemplate.text = current.documentTemplate;
        maxTokensText.text = '${current.maxTokens}';
        truncate.text = current.truncateDimensions?.toString() ?? '';
        preset.value = _presetOf(
          current.queryTemplate,
          current.documentTemplate,
        );
      } else {
        final first = folders.where(_usable).firstOrNull;
        choose(first);
        pooling.value = GEmbeddingPooling.AUTO;
        applyPreset(templatePresets.first);
        maxTokensText.text = '$defaultTokens';
        truncate.text = '';
      }
      open.value = true;
    });
  }

  /// Picks [chosen] and its likeliest graph, or [modelFile] when it has it.
  void choose(ModelFolder? chosen, {String? modelFile}) {
    final files = chosen?.modelFiles.toList() ?? const <String>[];
    batch(() {
      folder.value = chosen?.name;
      this.modelFile.value = modelFile != null && files.contains(modelFile)
          ? modelFile
          : preferredModelFile(files);
    });
  }

  void applyPreset(({String name, String query, String document}) chosen) {
    queryTemplate.text = chosen.query;
    documentTemplate.text = chosen.document;
    preset.value = chosen.name;
  }

  static String? _presetOf(String query, String document) {
    for (final preset in templatePresets) {
      if (preset.query == query && preset.document == document) {
        return preset.name;
      }
    }
    return null;
  }

  String? problem() => modelFormProblem(
    folder: folder.value,
    modelFile: modelFile.value,
    queryTemplate: queryTemplate.text,
    documentTemplate: documentTemplate.text,
    maxTokensText: maxTokensText.text,
    truncateText: truncate.text,
  );

  void dispose() {
    queryTemplate.dispose();
    documentTemplate.dispose();
    maxTokensText.dispose();
    truncate.dispose();
  }
}

bool _usable(ModelFolder folder) => usableFolder(
  tokenizerFile: folder.tokenizerFile,
  modelFiles: folder.modelFiles,
);

/// Choosing a model in the models folder, and how to feed it text.
class ModelFormView extends StatelessWidget {
  const ModelFormView({
    super.key,
    required this.form,
    required this.folders,
    required this.onSave,
    required this.onCancel,
  });

  final ModelFormState form;
  final List<ModelFolder> folders;
  final VoidCallback onSave;
  final VoidCallback onCancel;

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final usable = folders.where(_usable).toList();
      final chosen = folders
          .where((folder) => folder.name == form.folder.value)
          .firstOrNull;
      final saving = form.saving.value;
      final error = form.error.value;
      return AdminStack(
        gap: 12,
        children: [
          AdminSelect<String>(
            label: 'Folder',
            placeholder: usable.isEmpty ? 'No usable models yet' : 'Choose…',
            options: [
              for (final folder in usable)
                NfOption(
                  folder.name,
                  folder.name,
                  detail: [
                    if (folder.repo != null) folder.repo!,
                    size(folder.sizeBytes),
                  ].join(' · '),
                ),
            ],
            value: form.folder.value,
            onChanged: saving || usable.isEmpty
                ? null
                : (name) => form.choose(
                    usable.firstWhere((folder) => folder.name == name),
                  ),
          ),
          if (usable.isEmpty)
            const FieldNote(
              'Download one below, or copy a folder with an .onnx file and tokenizer.json into the models folder.',
            ),
          if (chosen != null)
            AdminSelect<String>(
              label: 'ONNX file',
              options: [
                for (final file in chosen.modelFiles) NfOption(file, file),
              ],
              value: form.modelFile.value,
              onChanged: saving ? null : (file) => form.modelFile.value = file,
            ),
          Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: [
              AdminSelect<GEmbeddingPooling>(
                label: 'Pooling',
                options: const [
                  NfOption(
                    GEmbeddingPooling.AUTO,
                    'Auto',
                    detail: 'The model’s own pooling if it has one, else mean',
                  ),
                  NfOption(GEmbeddingPooling.MEAN, 'Mean'),
                  NfOption(
                    GEmbeddingPooling.CLS,
                    'CLS',
                    detail: 'First token, for BGE-style models',
                  ),
                ],
                value: form.pooling.value,
                onChanged: saving
                    ? null
                    : (value) => form.pooling.value = value,
              ),
              FieldNote(switch (form.pooling.value) {
                GEmbeddingPooling.CLS => 'First token, for BGE-style models.',
                GEmbeddingPooling.MEAN => 'The mean of every token.',
                _ => 'The model’s own pooling if it has one, else mean.',
              }),
            ],
          ),
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                'Templates',
                style: nfText(13, weight: 600, color: NfColors.text2),
              ),
              const SizedBox(height: 6),
              Wrap(
                spacing: 6,
                runSpacing: 6,
                children: [
                  for (final preset in templatePresets)
                    NfChip(
                      preset.name,
                      selected: form.preset.value == preset.name,
                      onTap: () => form.applyPreset(preset),
                      size: NfChipSize.regular,
                    ),
                ],
              ),
              const FieldNote('Use the format the model was trained with.'),
            ],
          ),
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              NfField(
                controller: form.queryTemplate,
                label: 'Query template',
                autocorrect: false,
                onChanged: (_) => form.preset.value = null,
              ),
              const FieldNote('Must include {query}.'),
            ],
          ),
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              NfField(
                controller: form.documentTemplate,
                label: 'Document template',
                autocorrect: false,
                onChanged: (_) => form.preset.value = null,
              ),
              const FieldNote('Must include {title} or {text}.'),
            ],
          ),
          AdminColumns(
            minWidth: 200,
            gap: 12,
            children: [
              Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  NfField(
                    controller: form.maxTokensText,
                    label: 'Max tokens',
                    hint: '$defaultTokens',
                    keyboardType: TextInputType.number,
                    inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                  ),
                  const FieldNote(
                    'Longer text is cut, $minTokens to $maxTokens.',
                  ),
                ],
              ),
              Column(
                crossAxisAlignment: CrossAxisAlignment.start,
                children: [
                  NfField(
                    controller: form.truncate,
                    label: 'Keep first dimensions',
                    hint: 'All',
                    keyboardType: TextInputType.number,
                    inputFormatters: [FilteringTextInputFormatter.digitsOnly],
                  ),
                  const FieldNote('Only for Matryoshka-trained models.'),
                ],
              ),
            ],
          ),
          if (saving)
            Row(
              children: [
                const SizedBox.square(
                  dimension: 14,
                  child: CircularProgressIndicator(
                    strokeWidth: 1.8,
                    color: NfColors.accent,
                  ),
                ),
                const SizedBox(width: 10),
                Expanded(
                  child: Text(
                    'Testing the model…',
                    style: nfText(13.5, color: NfColors.text2),
                  ),
                ),
              ],
            ),
          if (error != null) Notice(error),
          Text(
            'Saving tests the model, which can take a minute the first time, then reindexes the library.',
            style: NfType.caption,
          ),
          Wrap(
            spacing: 8,
            runSpacing: 8,
            children: [
              NfButton(
                label: 'Test and save',
                style: NfButtonStyle.primary,
                size: NfButtonSize.small,
                busy: saving,
                onPressed: usable.isEmpty ? null : onSave,
              ),
              NfButton(
                label: 'Cancel',
                style: NfButtonStyle.ghost,
                size: NfButtonSize.small,
                onPressed: saving ? null : onCancel,
              ),
            ],
          ),
        ],
      );
    },
  );
}

/// Looking up a Hugging Face repository and downloading one of its graphs.
/// [download] is the server's download in progress, or its last one.
class ModelDownloader extends StatefulWidget {
  const ModelDownloader({
    super.key,
    required this.download,
    required this.onStarted,
    required this.onCancelled,
  });

  final ModelDownload? download;

  /// A download began into this folder.
  final ValueChanged<String> onStarted;
  final VoidCallback onCancelled;

  @override
  State<ModelDownloader> createState() => _ModelDownloaderState();
}

class _ModelDownloaderState extends State<ModelDownloader> {
  final _repo = TextEditingController();
  final _revision = TextEditingController();
  final _hub = signal<_HubRepo?>(null);
  final _file = signal<String?>(null);
  final _lookingUp = signal(false);
  final _lookupError = signal<String?>(null);
  final _starting = signal(false);
  final _cancelling = signal(false);

  @override
  void dispose() {
    _repo.dispose();
    _revision.dispose();
    super.dispose();
  }

  Future<void> _lookUp() async {
    final repo = _repo.text.trim();
    if (repo.isEmpty) return;
    final revision = _revision.text.trim();
    batch(() {
      _lookingUp.value = true;
      _lookupError.value = null;
    });
    try {
      final data = await getIt<GraphqlService>().run(
        GHuggingFaceModelReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NoCache
            ..vars.repo = repo
            ..vars.revision = revision.isEmpty ? null : revision,
        ),
      );
      if (!mounted) return;
      final hub = data.huggingFaceModel;
      batch(() {
        _hub.value = hub;
        _file.value = preferredModelFile(hub.modelFiles.map((f) => f.path));
      });
    } on SessionExpired {
      // The session screen takes over.
    } on Exception catch (cause) {
      if (!mounted) return;
      batch(() {
        _hub.value = null;
        _lookupError.value = sentence(cause.toString());
      });
    } finally {
      if (mounted) _lookingUp.value = false;
    }
  }

  Future<void> _start(_HubRepo hub) async {
    final file = _file.value;
    if (file == null) return;
    _starting.value = true;
    final started = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GDownloadEmbeddingModelReq(
          (b) => b.vars
            ..repo = hub.repo
            // The commit looked up, so the files match the list shown.
            ..revision = hub.revision
            ..modelFile = file,
        ),
      ),
    );
    if (!mounted) return;
    _starting.value = false;
    if (started != null) {
      widget.onStarted(started.downloadEmbeddingModel.folder);
    }
  }

  Future<void> _cancel() async {
    _cancelling.value = true;
    await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(GCancelEmbeddingModelDownloadReq()),
    );
    if (!mounted) return;
    _cancelling.value = false;
    widget.onCancelled();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final hub = _hub.value;
      final download = widget.download;
      final downloading = download?.phase == GModelDownloadPhase.DOWNLOADING;
      final lookupError = _lookupError.value;
      return AdminStack(
        gap: 12,
        children: [
          Text('Download from Hugging Face', style: nfText(13.5, weight: 600)),
          AdminColumns(
            minWidth: 200,
            gap: 12,
            children: [
              NfField(
                controller: _repo,
                label: 'Repository',
                hint: 'BAAI/bge-small-en-v1.5',
                autocorrect: false,
                textInputAction: TextInputAction.next,
              ),
              NfField(
                controller: _revision,
                label: 'Revision',
                hint: 'main',
                autocorrect: false,
                textInputAction: TextInputAction.search,
                onSubmitted: (_) => unawaited(_lookUp()),
              ),
            ],
          ),
          Align(
            alignment: Alignment.centerLeft,
            child: NfButton(
              label: 'Look up',
              size: NfButtonSize.small,
              icon: const Icon(PhosphorIconsRegular.magnifyingGlass),
              busy: _lookingUp.value,
              onPressed: () => unawaited(_lookUp()),
            ),
          ),
          if (lookupError != null) Notice(lookupError),
          if (hub != null) ..._found(hub, downloading),
          if (download != null) ..._progress(download),
        ],
      );
    },
  );

  List<Widget> _found(_HubRepo hub, bool downloading) {
    final files = hub.modelFiles.toList();
    return [
      Text(
        '${repoAt(hub.repo, hub.revision)} downloads to ${hub.folder}.',
        style: NfType.small,
      ),
      if (files.isEmpty)
        const Notice('This repository has no ONNX files.', warn: true)
      else
        AdminSelect<String>(
          label: 'ONNX file',
          options: [
            for (final file in files)
              NfOption(
                file.path,
                file.path,
                detail: file.sizeBytes == null ? null : size(file.sizeBytes),
              ),
          ],
          value: _file.value,
          onChanged: (path) => _file.value = path,
        ),
      if (!hub.hasTokenizer)
        const Notice(
          'This repository has no tokenizer.json. Only models with one work here.',
          warn: true,
        ),
      Align(
        alignment: Alignment.centerLeft,
        child: NfButton(
          label: 'Download',
          style: NfButtonStyle.primary,
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.downloadSimple),
          busy: _starting.value,
          onPressed: !hub.hasTokenizer || _file.value == null || downloading
              ? null
              : () => unawaited(_start(hub)),
        ),
      ),
    ];
  }

  List<Widget> _progress(ModelDownload download) => switch (download.phase) {
    GModelDownloadPhase.DOWNLOADING => [
      Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        spacing: 6,
        children: [
          Text(
            'Downloading ${repoAt(download.repo, download.revision)}',
            style: nfText(13.5, color: NfColors.text2),
          ),
          if (download.bytesTotal > 0)
            Meter(
              pct: ratio(download.bytesDone, download.bytesTotal),
              warn: 101,
              bad: 101,
              thin: true,
              label: 'Download progress',
            )
          else
            const NfProgressBar(value: null),
          Text(
            download.bytesTotal > 0
                ? '${size(download.bytesDone)} of ${size(download.bytesTotal)}'
                : size(download.bytesDone),
            style: NfType.caption,
          ),
        ],
      ),
      Align(
        alignment: Alignment.centerLeft,
        child: NfButton(
          label: 'Cancel download',
          style: NfButtonStyle.ghost,
          size: NfButtonSize.small,
          icon: const Icon(PhosphorIconsRegular.stopCircle),
          busy: _cancelling.value,
          onPressed: () => unawaited(_cancel()),
        ),
      ),
    ],
    GModelDownloadPhase.FAILED => [
      Notice(
        'Downloading ${download.repo} failed: ${download.error ?? 'no reason given'}',
      ),
    ],
    GModelDownloadPhase.DONE => [
      Text('Downloaded ${download.folder}.', style: NfType.caption),
    ],
    _ => const [],
  };
}

/// The models directory and what's in it.
class ModelFolders extends StatelessWidget {
  const ModelFolders({
    super.key,
    required this.directory,
    required this.folders,
    required this.inUse,
    required this.onDeleted,
  });

  final String? directory;
  final List<ModelFolder> folders;

  /// The folder search embeds with, which can't be deleted.
  final String? inUse;
  final VoidCallback onDeleted;

  Future<void> _delete(ModelFolder folder) async {
    final confirmed = await confirmAction(
      title: 'Delete ${folder.name}?',
      message: 'Its files are removed from the models folder.',
      confirmLabel: 'Delete',
      danger: true,
    );
    if (!confirmed) return;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GDeleteEmbeddingModelFolderReq((b) => b.vars.name = folder.name),
      ),
      success: 'Deleted ${folder.name}',
    );
    if (done != null) onDeleted();
  }

  @override
  Widget build(BuildContext context) => AdminStack(
    gap: 12,
    children: [
      Text('Models folder', style: nfText(13.5, weight: 600)),
      if (directory == null)
        const Notice(
          'No models directory is configured on the server.',
          warn: true,
        )
      else ...[
        SelectableText(directory!, style: NfType.mono),
        Text(
          'You can also copy a folder with an .onnx file and tokenizer.json here yourself.',
          style: NfType.small,
        ),
      ],
      if (folders.isEmpty && directory != null)
        Text('No models yet.', style: NfType.caption)
      else
        Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            for (final (index, folder) in folders.indexed) ...[
              if (index > 0) const Divider(height: 1, color: NfColors.line),
              _FolderRow(
                folder: folder,
                inUse: folder.name == inUse,
                onDelete: () => unawaited(_delete(folder)),
              ),
            ],
          ],
        ),
    ],
  );
}

class _FolderRow extends StatelessWidget {
  const _FolderRow({
    required this.folder,
    required this.inUse,
    required this.onDelete,
  });

  final ModelFolder folder;
  final bool inUse;
  final VoidCallback onDelete;

  @override
  Widget build(BuildContext context) {
    final graphs = folder.modelFiles.length;
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 8),
      child: Row(
        children: [
          Expanded(
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.start,
              spacing: 4,
              children: [
                SelectableText(folder.name, style: NfType.mono),
                Text(
                  [
                    if (folder.repo != null)
                      repoAt(folder.repo!, folder.revision),
                    size(folder.sizeBytes),
                    plural(graphs, 'ONNX file'),
                  ].join(' · '),
                  style: NfType.caption,
                ),
                if (inUse || folder.tokenizerFile == null || graphs == 0)
                  Wrap(
                    spacing: 6,
                    runSpacing: 6,
                    children: [
                      if (inUse) const NfChip('In use', tone: ChipTone.success),
                      if (folder.tokenizerFile == null)
                        const NfChip(
                          'No tokenizer.json',
                          tone: ChipTone.warning,
                        ),
                      if (graphs == 0)
                        const NfChip('No ONNX file', tone: ChipTone.warning),
                    ],
                  ),
              ],
            ),
          ),
          const SizedBox(width: 8),
          NfButton(
            label: 'Delete',
            style: NfButtonStyle.ghost,
            size: NfButtonSize.small,
            icon: const Icon(PhosphorIconsRegular.trash),
            // The server refuses it too: search would lose its model.
            onPressed: inUse ? null : onDelete,
          ),
        ],
      ),
    );
  }
}
