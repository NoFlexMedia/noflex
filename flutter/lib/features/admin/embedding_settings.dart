// SPDX-License-Identifier: AGPL-3.0-only
//
// What computes the search index's vectors: the embedder plugin's built-in
// model, a model of the admin's own from the models folder, or an embeddings
// API. Where a local model runs is set in the Acceleration section.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/embedding_endpoint_settings.data.gql.dart';
import '../../graphql/queries/__generated__/embedding_endpoint_settings.req.gql.dart';
import '../../graphql/queries/__generated__/embedding_endpoint_settings.var.gql.dart';
import '../../graphql/queries/__generated__/local_embedding_settings.data.gql.dart';
import '../../graphql/queries/__generated__/local_embedding_settings.req.gql.dart';
import '../../graphql/queries/__generated__/local_embedding_settings.var.gql.dart';
import '../../graphql/queries/__generated__/local_embedding_trial.req.gql.dart';
import '../../graphql/queries/__generated__/save_embedding_endpoint.req.gql.dart';
import '../../graphql/queries/__generated__/search_inference.data.gql.dart';
import '../../graphql/queries/__generated__/search_inference.req.gql.dart';
import '../../graphql/queries/__generated__/search_inference.var.gql.dart';
import '../../graphql/queries/__generated__/set_local_embedding_model.req.gql.dart';
import '../../graphql/queries/__generated__/use_builtin_embedding_model.req.gql.dart';
import '../../graphql/query.dart';
import '../../services/graphql.dart';
import '../../services/tokens.dart';
import '../../services/toast_service.dart';
import '../../theme.dart';
import '../../widgets/nf_button.dart';
import '../../widgets/nf_field.dart';
import '../../widgets/nf_overlays.dart';
import '../../widgets/nf_state.dart';
import 'admin_widgets.dart';
import 'embedding_models.dart';

typedef _Local = GLocalEmbeddingSettingsData_localEmbedding;
typedef _Endpoint = GEmbeddingEndpointSettingsData_embeddingEndpoint;

enum EmbeddingSource { builtin, own, api }

/// An embeddings API wins over a chosen model, which wins over the built-in
/// one, as on the server.
EmbeddingSource embeddingSource({
  required bool hasEndpoint,
  required bool hasModel,
}) => hasEndpoint
    ? EmbeddingSource.api
    : hasModel
    ? EmbeddingSource.own
    : EmbeddingSource.builtin;

/// The `search` workload in `inference.workloads`.
const _searchWorkload = 'search';

class EmbeddingSettings extends StatefulWidget {
  const EmbeddingSettings({
    super.key,
    required this.onChanged,
    this.onOpenAcceleration,
  });

  /// The index's status may have moved: a new model or source.
  final VoidCallback onChanged;

  /// Switches to the Acceleration section, where the device is chosen.
  /// Without it the link isn't offered: the setup guide shows where models run
  /// on the same page.
  final VoidCallback? onOpenAcceleration;

  @override
  State<EmbeddingSettings> createState() => _EmbeddingSettingsState();
}

class _EmbeddingSettingsState extends State<EmbeddingSettings> {
  late final Query<
    GEmbeddingEndpointSettingsData,
    GEmbeddingEndpointSettingsVars
  >
  _endpoint;
  late final Query<GLocalEmbeddingSettingsData, GLocalEmbeddingSettingsVars>
  _local;

  /// Read once, and again after a change, not on every poll: asking about
  /// `inference` loads ONNX Runtime on the server.
  late final Query<GSearchInferenceData, GSearchInferenceVars> _inference;
  late final void Function() _stopFollowing;
  Poller? _poll;

  /// Where a download this screen started lands, to preselect when it's done.
  String? _awaiting;
  bool _wasDownloading = false;
  bool _watchingTrial = false;

  /// A source chosen but not yet saved; null shows the one in use.
  final _choice = signal<EmbeddingSource?>(null);
  final _editingApi = signal(false);
  final _savingApi = signal(false);
  final _switching = signal(false);
  final _form = ModelFormState();

  /// A model is on trial, or about to be. The server refuses to change the
  /// source meanwhile.
  late final _testing = computed(
    () =>
        _form.saving.value ||
        _local.data.value?.localEmbedding.trial?.phase ==
            GLocalEmbeddingTrialPhase.TESTING,
  );

  final _url = TextEditingController();
  final _apiKey = TextEditingController();
  final _model = TextEditingController();
  final _dimensions = TextEditingController();
  final _queryPrefix = TextEditingController();
  final _documentPrefix = TextEditingController();

  @override
  void initState() {
    super.initState();
    final graphql = getIt<GraphqlService>();
    _endpoint = Query(
      graphql.client,
      GEmbeddingEndpointSettingsReq(
        (b) => b..fetchPolicy = FetchPolicy.NoCache,
      ),
    );
    _local = Query(
      graphql.client,
      GLocalEmbeddingSettingsReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
    );
    _inference = Query(
      graphql.client,
      GSearchInferenceReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
    );
    _stopFollowing = effect(() {
      final local = _local.data.value?.localEmbedding;
      untracked(() => _follow(local));
    });
  }

  /// Polls while a download runs, since nothing pushes its progress, and
  /// offers the finished one in the model form.
  void _follow(_Local? local) {
    final download = local?.download;
    final downloading = download?.phase == GModelDownloadPhase.DOWNLOADING;
    if (downloading && _poll == null) {
      _poll = Poller(_local.refetch, const Duration(seconds: 1));
    } else if (!downloading) {
      _poll?.cancel();
      _poll = null;
    }
    if (download != null &&
        download.phase == GModelDownloadPhase.DONE &&
        (_wasDownloading || _awaiting == download.folder)) {
      _awaiting = null;
      _offer(local!, download);
    }
    _wasDownloading = downloading;
    final trial = local?.trial;
    if (trial?.phase == GLocalEmbeddingTrialPhase.TESTING && !_watchingTrial) {
      // Opened mid-test: show the model on trial, in its form.
      batch(() {
        _form.start(trial!.model, local!.folders.toList());
        _form.saving.value = true;
        _choice.value = EmbeddingSource.own;
        _editingApi.value = false;
      });
      unawaited(_watchTrial());
    }
  }

  /// Follows the trial until it ends, then saves or reports it in the form.
  Future<void> _watchTrial() async {
    _watchingTrial = true;
    ({bool saved, String? error})? outcome;
    while (mounted && outcome == null) {
      await Future<void>.delayed(const Duration(seconds: 1));
      if (!mounted) return;
      try {
        final data = await getIt<GraphqlService>().run(
          GLocalEmbeddingTrialReq((b) => b..fetchPolicy = FetchPolicy.NoCache),
        );
        final trial = data.localEmbedding.trial;
        outcome = trialOutcome(trial?.phase, trial?.error);
      } on SessionExpired {
        return;
      } on Exception {
        // A dropped poll; the next one tells.
      }
    }
    if (!mounted || outcome == null) return;
    _watchingTrial = false;
    final saved = outcome.saved;
    batch(() {
      _form.saving.value = false;
      _form.error.value = outcome!.error;
    });
    if (saved) {
      getIt<ToastService>().show(
        'Model saved; reindexing',
        kind: ToastKind.success,
      );
      _closeForms();
    }
    _refresh();
  }

  void _offer(_Local local, ModelDownload download) {
    final folders = local.folders.toList();
    final folder = folders.where((f) => f.name == download.folder).firstOrNull;
    if (folder == null) return;
    batch(() {
      if (!_form.open.value) _form.start(local.model, folders);
      _form.choose(folder, modelFile: download.modelFile);
      _choice.value = EmbeddingSource.own;
    });
  }

  @override
  void dispose() {
    _stopFollowing();
    _poll?.cancel();
    _endpoint.dispose();
    _local.dispose();
    _inference.dispose();
    _form.dispose();
    _url.dispose();
    _apiKey.dispose();
    _model.dispose();
    _dimensions.dispose();
    _queryPrefix.dispose();
    _documentPrefix.dispose();
    super.dispose();
  }

  void _refresh() {
    _endpoint.refetch();
    _local.refetch();
    _inference.refetch();
    widget.onChanged();
  }

  EmbeddingSource _current() => embeddingSource(
    hasEndpoint: _endpoint.data.value?.embeddingEndpoint != null,
    hasModel: _local.data.value?.localEmbedding.model != null,
  );

  void _pick(EmbeddingSource source) {
    final current = _current();
    if (source == current) {
      batch(() {
        _choice.value = null;
        _editingApi.value = false;
        _form.open.value = false;
      });
      return;
    }
    switch (source) {
      case EmbeddingSource.builtin:
        unawaited(_useBuiltin());
      case EmbeddingSource.own:
        final local = _local.data.value?.localEmbedding;
        batch(() {
          _choice.value = source;
          _editingApi.value = false;
          _form.start(local?.model, local?.folders.toList() ?? const []);
        });
      case EmbeddingSource.api:
        batch(() {
          _choice.value = source;
          _form.open.value = false;
          _editApi();
        });
    }
  }

  Future<void> _useBuiltin() async {
    final builtin = _local.data.value?.localEmbedding.builtinModelId;
    final confirmed = await confirmAction(
      title: 'Use the built-in model?',
      message:
          'Search embeds with ${builtin ?? 'the embedder plugin’s own model'} again, and the library is reindexed.',
      confirmLabel: 'Use built-in',
    );
    if (!confirmed || !mounted) return;
    _switching.value = true;
    final done = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(GUseBuiltinEmbeddingModelReq()),
      success: 'Using the built-in model; reindexing',
    );
    if (!mounted) return;
    batch(() {
      _switching.value = false;
      if (done != null) {
        _choice.value = null;
        _editingApi.value = false;
        _form.open.value = false;
      }
    });
    if (done != null) _refresh();
  }

  void _editApi() {
    final current = _endpoint.data.value?.embeddingEndpoint;
    _url.text = current?.url ?? '';
    _apiKey.text = '';
    _model.text = current?.model ?? '';
    _dimensions.text = current?.requestDimensions?.toString() ?? '';
    _queryPrefix.text = current?.queryPrefix ?? '';
    _documentPrefix.text = current?.documentPrefix ?? '';
    _editingApi.value = true;
  }

  void _closeForms() => batch(() {
    _choice.value = null;
    _editingApi.value = false;
    _form.open.value = false;
  });

  Future<void> _saveApi() async {
    if (_url.text.trim().isEmpty || _model.text.trim().isEmpty) return;
    _savingApi.value = true;
    final saved = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSaveEmbeddingEndpointReq(
          (b) => b.vars.input
            ..url = _url.text.trim()
            ..model = _model.text.trim()
            // An untouched key field keeps the saved key.
            ..apiKey = _apiKey.text.isEmpty ? null : _apiKey.text
            ..requestDimensions = int.tryParse(_dimensions.text.trim())
            ..queryPrefix = _queryPrefix.text
            ..documentPrefix = _documentPrefix.text,
        ),
      ),
      success: 'Embeddings API saved; reindexing',
    );
    if (!mounted) return;
    _savingApi.value = false;
    if (saved != null) {
      _closeForms();
      _refresh();
    }
  }

  Future<void> _saveModel() async {
    final form = _form;
    final problem = form.problem();
    if (problem != null) {
      form.error.value = problem;
      return;
    }
    final truncate = form.truncate.text.trim();
    batch(() {
      form.error.value = null;
      form.saving.value = true;
    });
    try {
      await getIt<GraphqlService>().run(
        GSetLocalEmbeddingModelReq(
          (b) => b.vars.input
            ..folder = form.folder.value
            ..modelFile = form.modelFile.value
            ..pooling = form.pooling.value
            ..queryTemplate = form.queryTemplate.text
            ..documentTemplate = form.documentTemplate.text
            ..maxTokens = int.parse(form.maxTokensText.text.trim())
            ..truncateDimensions = truncate.isEmpty
                ? null
                : int.parse(truncate),
        ),
      );
    } on SessionExpired {
      if (mounted) form.saving.value = false;
      return;
    } on Exception catch (cause) {
      if (!mounted) return;
      batch(() {
        form.saving.value = false;
        form.error.value = sentence(cause.toString());
      });
      return;
    }
    // The input checked out and the test runs in the background; the form
    // stays busy until it ends.
    if (!mounted || _watchingTrial) return;
    await _watchTrial();
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final endpointData = _endpoint.data.value;
      final localData = _local.data.value;
      if (endpointData == null) {
        final error = _endpoint.error.value;
        return error == null
            ? const NfSkeletonRows(count: 2)
            : Notice(error.toString());
      }
      final endpoint = endpointData.embeddingEndpoint;
      final local = localData?.localEmbedding;
      final current = embeddingSource(
        hasEndpoint: endpoint != null,
        hasModel: local?.model != null,
      );
      final shown = _choice.value ?? current;
      final ownOffered =
          (local?.customModelsSupported ?? false) ||
          current == EmbeddingSource.own;
      final localError = _local.error.value;
      return AdminStack(
        children: [
          const Divider(height: 1, color: NfColors.line),
          Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Text(
                'Source',
                style: nfText(13, weight: 600, color: NfColors.text2),
              ),
              const SizedBox(height: 6),
              AdminSegments<EmbeddingSource>(
                items: [
                  (EmbeddingSource.builtin, 'Built-in model'),
                  if (ownOffered) (EmbeddingSource.own, 'Your own model'),
                  (EmbeddingSource.api, 'Embeddings API'),
                ],
                value: shown,
                onChanged: _switching.value || _testing.value ? (_) {} : _pick,
              ),
              if (_testing.value)
                const FieldNote(
                  'The source can change once the model’s test finishes.',
                ),
            ],
          ),
          if (local == null && localError != null)
            Notice(localError.toString()),
          ...switch (shown) {
            EmbeddingSource.builtin => [_builtin(local)],
            EmbeddingSource.own =>
              local == null ? const [] : _own(local, current),
            EmbeddingSource.api => [_api(endpoint, current)],
          },
          if (local != null && current != EmbeddingSource.api) _runsOn(),
        ],
      );
    },
  );

  Widget _builtin(_Local? local) {
    final id = local?.builtinModelId;
    final dimensions = local?.builtinDimensions;
    return Text(
      id == null
          ? 'No embedder plugin is loaded, so there’s no built-in model.'
          : '$id${dimensions == null ? '' : ', $dimensions dimensions'}. Ships with the embedder plugin and runs on this server.',
      style: NfType.small,
    );
  }

  List<Widget> _own(_Local local, EmbeddingSource current) {
    final model = local.model;
    final folders = local.folders.toList();
    return [
      if (_form.open.value)
        ModelFormView(
          form: _form,
          folders: folders,
          onSave: () => unawaited(_saveModel()),
          onCancel: _closeForms,
        )
      else if (model != null && current == EmbeddingSource.own)
        _inUse(model)
      else
        Align(
          alignment: Alignment.centerLeft,
          child: NfButton(
            label: 'Choose a model',
            size: NfButtonSize.small,
            onPressed: () => _form.start(null, folders),
          ),
        ),
      ModelDownloader(
        download: local.download,
        onStarted: (folder) {
          _awaiting = folder;
          _local.refetch();
        },
        onCancelled: _local.refetch,
      ),
      ModelFolders(
        directory: local.modelsDirectory,
        folders: folders,
        inUse: model?.folder,
        onDeleted: _local.refetch,
      ),
    ];
  }

  Widget _inUse(ChosenModel model) => AdminStack(
    gap: 12,
    children: [
      Facts([
        Fact('Folder', model.folder, mono: true, full: true),
        if (model.repo != null)
          Fact('Repository', repoAt(model.repo!, model.revision), mono: true),
        Fact('ONNX file', model.modelFile, mono: true),
        Fact('Pooling', poolingLabel(model.pooling)),
        Fact(
          'Dimensions',
          model.truncateDimensions == null
              ? '${model.dimensions}'
              : '${model.dimensions}, first ${model.truncateDimensions} kept',
        ),
        Fact('Max tokens', '${model.maxTokens}'),
        Fact('Query template', model.queryTemplate, mono: true, full: true),
        Fact(
          'Document template',
          model.documentTemplate,
          mono: true,
          full: true,
        ),
      ]),
      Wrap(
        spacing: 8,
        runSpacing: 8,
        children: [
          NfButton(
            label: 'Edit',
            size: NfButtonSize.small,
            onPressed: () {
              final local = _local.data.value?.localEmbedding;
              _form.start(model, local?.folders.toList() ?? const []);
            },
          ),
          NfButton(
            label: 'Use built-in',
            style: NfButtonStyle.ghost,
            size: NfButtonSize.small,
            busy: _switching.value,
            onPressed: _testing.value ? null : () => unawaited(_useBuiltin()),
          ),
        ],
      ),
    ],
  );

  Widget _api(_Endpoint? endpoint, EmbeddingSource current) =>
      _editingApi.value || current != EmbeddingSource.api
      ? _endpointForm(endpoint)
      : Align(
          alignment: Alignment.centerLeft,
          child: NfButton(
            label: 'Edit embeddings API',
            size: NfButtonSize.small,
            onPressed: _testing.value ? null : _editApi,
          ),
        );

  Widget _endpointForm(_Endpoint? current) => AdminStack(
    gap: 12,
    children: [
      const Notice(
        'An embeddings API receives every title, overview and credit in your libraries, and everything searched for. Saving sends a test, and reindexes the library if the model changes.',
        warn: true,
      ),
      NfField(
        controller: _url,
        label: 'Base URL',
        hint: 'https://api.openai.com/v1',
        autocorrect: false,
        keyboardType: TextInputType.url,
      ),
      NfField(
        controller: _model,
        label: 'Model',
        hint: 'text-embedding-3-small',
        autocorrect: false,
      ),
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          NfField(
            controller: _apiKey,
            label: 'API key',
            hint: current?.hasApiKey == true
                ? 'Saved; leave blank to keep'
                : 'None',
            obscure: true,
            autocorrect: false,
          ),
          const FieldNote(
            'A saved key is dropped if the URL changes, so it can’t reach another host.',
          ),
        ],
      ),
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          NfField(
            controller: _dimensions,
            label: 'Dimensions',
            hint: 'Model’s default',
            keyboardType: TextInputType.number,
          ),
          const FieldNote('Only for models that can shorten their vectors.'),
        ],
      ),
      Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          NfField(
            controller: _queryPrefix,
            label: 'Query prefix',
            hint: 'None',
            autocorrect: false,
          ),
          const FieldNote('Some models expect one, such as search_query: .'),
        ],
      ),
      NfField(
        controller: _documentPrefix,
        label: 'Document prefix',
        hint: 'None',
        autocorrect: false,
      ),
      Wrap(
        spacing: 8,
        children: [
          NfButton(
            label: 'Test and save',
            style: NfButtonStyle.primary,
            size: NfButtonSize.small,
            busy: _savingApi.value,
            onPressed: _testing.value ? null : () => unawaited(_saveApi()),
          ),
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            size: NfButtonSize.small,
            onPressed: _closeForms,
          ),
        ],
      ),
    ],
  );

  Widget _runsOn() {
    final search = _inference.data.value?.inference.workloads
        .where((workload) => workload.id == _searchWorkload)
        .firstOrNull;
    final inUse = search?.inUse;
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      spacing: 6,
      children: [
        Wrap(
          spacing: 10,
          runSpacing: 6,
          crossAxisAlignment: WrapCrossAlignment.center,
          children: [
            if (_inference.data.value != null)
              Text(
                inUse == null ? 'Not loaded yet' : 'Runs on $inUse',
                style: nfText(13.5, color: NfColors.text2),
              ),
            if (widget.onOpenAcceleration case final open?)
              NfButton(
                label: 'Change in Acceleration',
                style: NfButtonStyle.ghost,
                size: NfButtonSize.small,
                onPressed: open,
              ),
          ],
        ),
        if (search?.fellBack ?? false)
          const Notice(
            'Search asked for an accelerator but runs on the CPU. Install a pack in Acceleration.',
            warn: true,
          ),
      ],
    );
  }
}
