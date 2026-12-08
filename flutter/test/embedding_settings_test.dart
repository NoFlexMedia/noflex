// SPDX-License-Identifier: AGPL-3.0-only

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/admin/embedding_models.dart';
import 'package:noflex/features/admin/embedding_settings.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

ModelFolder _folder(
  String name, {
  List<String> files = const ['onnx/model.onnx'],
  String? tokenizer = 'tokenizer.json',
  String? repo,
}) => ModelFolder.fromJson({
  '__typename': 'ModelFolder',
  'name': name,
  'repo': repo,
  'revision': repo == null ? null : '5c38ec7c405ec4b44b94cc5a9bb96e735b38267a',
  'modelFiles': files,
  'tokenizerFile': tokenizer,
  'sizeBytes': 133 * 1024 * 1024,
})!;

String? _problem({
  String? folder = 'f',
  String? modelFile = 'model.onnx',
  String query = '{query}',
  String document = '{title}. {text}',
  String tokens = '256',
  String truncate = '',
}) => modelFormProblem(
  folder: folder,
  modelFile: modelFile,
  queryTemplate: query,
  documentTemplate: document,
  maxTokensText: tokens,
  truncateText: truncate,
);

void main() {
  test(
    'an embeddings API wins over a chosen model, which wins over built-in',
    () {
      expect(
        embeddingSource(hasEndpoint: true, hasModel: true),
        EmbeddingSource.api,
      );
      expect(
        embeddingSource(hasEndpoint: false, hasModel: true),
        EmbeddingSource.own,
      );
      expect(
        embeddingSource(hasEndpoint: false, hasModel: false),
        EmbeddingSource.builtin,
      );
    },
  );

  test('the likeliest ONNX file is preselected', () {
    expect(
      preferredModelFile(['onnx/model_quantized.onnx', 'onnx/model.onnx']),
      'onnx/model.onnx',
    );
    expect(preferredModelFile(['a.onnx', 'model.onnx']), 'model.onnx');
    expect(preferredModelFile(['a.onnx', 'b.onnx']), 'a.onnx');
    expect(preferredModelFile(const []), isNull);
  });

  test('the model form refuses what the server would', () {
    expect(_problem(), isNull);
    expect(_problem(document: '{text}'), isNull);
    expect(_problem(folder: null), isNotNull);
    expect(_problem(modelFile: null), isNotNull);
    expect(_problem(query: 'query: '), contains('{query}'));
    expect(_problem(document: 'passage'), contains('{title}'));
    expect(_problem(tokens: '15'), isNotNull);
    expect(_problem(tokens: '2049'), isNotNull);
    expect(_problem(tokens: ''), isNotNull);
    expect(_problem(truncate: '0'), isNotNull);
    expect(_problem(truncate: '256'), isNull);
  });

  test('a new model starts in the first folder it can use', () {
    final form = ModelFormState();
    addTearDown(form.dispose);
    form.start(null, [
      _folder('no-tokenizer', tokenizer: null),
      _folder('empty', files: const []),
      _folder('bge', files: const ['model.onnx', 'onnx/model.onnx']),
    ]);
    expect(form.folder.value, 'bge');
    expect(form.modelFile.value, 'onnx/model.onnx');
    expect(form.queryTemplate.text, '{query}');
    expect(form.maxTokensText.text, '256');
    expect(form.problem(), isNull);

    form.choose(
      _folder(
        'nomic',
        files: const ['onnx/model.onnx', 'onnx/model_fp16.onnx'],
      ),
      modelFile: 'onnx/model_fp16.onnx',
    );
    expect(form.modelFile.value, 'onnx/model_fp16.onnx');
  });

  test('a trial ends the attempt only once it stops testing', () {
    expect(trialOutcome(GLocalEmbeddingTrialPhase.TESTING, null), isNull);
    expect(trialOutcome(GLocalEmbeddingTrialPhase.SAVED, null), (
      saved: true,
      error: null,
    ));
    expect(
      trialOutcome(
        GLocalEmbeddingTrialPhase.FAILED,
        'it ranked an unrelated title first',
      ),
      (saved: false, error: 'It ranked an unrelated title first'),
    );
    expect(
      trialOutcome(GLocalEmbeddingTrialPhase.FAILED, null)?.error,
      isNotNull,
    );
    // The server restarted mid-test and forgot it.
    expect(trialOutcome(null, null)?.saved, isFalse);
  });

  testWidgets('the form stays busy while testing, then reports a failure', (
    tester,
  ) async {
    final form = ModelFormState();
    addTearDown(form.dispose);
    final folders = [_folder('bge')];
    form.start(null, folders);
    var saves = 0;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: ModelFormView(
              form: form,
              folders: folders,
              onSave: () => saves++,
              onCancel: () {},
            ),
          ),
        ),
      ),
    );
    Future<void> tap(String label) async {
      await tester.ensureVisible(find.text(label));
      // The spinner never settles.
      await tester.pump();
      await tester.tap(find.text(label));
    }

    form.saving.value = true;
    await tester.pump();
    expect(find.text('Testing the model…'), findsOneWidget);
    await tap('Test and save');
    await tap('Cancel');
    expect(saves, 0);

    form.saving.value = false;
    form.error.value = trialOutcome(
      GLocalEmbeddingTrialPhase.FAILED,
      'the model gave every text the same vector',
    )!.error;
    await tester.pump();
    expect(find.text('Testing the model…'), findsNothing);
    expect(
      find.text('The model gave every text the same vector'),
      findsOneWidget,
    );
    await tap('Test and save');
    expect(saves, 1);
  });

  // The section sits in a narrow pane on a phone, and a layout that doesn't
  // fit fails the pump.
  testWidgets('the model form and folder list fit a phone', (tester) async {
    final form = ModelFormState();
    addTearDown(form.dispose);
    final folders = [
      _folder(
        'nomic-ai--nomic-embed-text-v1.5--679199c',
        repo: 'nomic-ai/nomic-embed-text-v1.5',
      ),
      _folder('hand-placed', tokenizer: null),
    ];
    form.start(null, folders);
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: SingleChildScrollView(
            child: SizedBox(
              width: 320,
              child: Column(
                children: [
                  ModelFormView(
                    form: form,
                    folders: folders,
                    onSave: () {},
                    onCancel: () {},
                  ),
                  ModelFolders(
                    directory: '/var/lib/noflex/models',
                    folders: folders,
                    inUse: folders.first.name,
                    onDeleted: () {},
                  ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    expect(tester.takeException(), isNull);
    expect(find.text('No tokenizer.json'), findsOneWidget);
    expect(find.text('In use'), findsOneWidget);
  });
}
