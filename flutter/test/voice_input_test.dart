// SPDX-License-Identifier: AGPL-3.0-only
//
// Voice input: one widget listens, through NfField(voice: true); every
// free-text field in Music and Search has it; it's drawn only where the
// platform can listen; and a listen writes what it hears as it hears it,
// pulses with the level, stops keeping the words and cancels putting back
// what was there.

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/widgets/nf_field.dart';
import 'package:noflex/widgets/voice_input.dart';

class _FakeEngine implements DictationEngine {
  _FakeEngine({this.supported = true});

  @override
  final bool supported;
  void Function(String words, bool last)? words;
  void Function(double db)? level;
  void Function()? done;
  var stops = 0;
  var cancels = 0;

  @override
  Future<bool> listen({
    required void Function(String words, bool last) onWords,
    required void Function(double db) onLevel,
    required void Function() onDone,
  }) async {
    words = onWords;
    level = onLevel;
    done = onDone;
    return true;
  }

  @override
  Future<void> stop() async => stops++;

  @override
  Future<void> cancel() async => cancels++;
}

/// Where voice input belongs: Music's and Search's text fields.
const _voiced = ['lib/features/music', 'lib/features/search'];

void main() {
  late DictationEngine real;
  setUp(() => real = VoiceInputButton.engine);
  tearDown(() => VoiceInputButton.engine = real);

  Future<(TextEditingController, List<String>)> field(
    WidgetTester tester, {
    String text = '',
  }) async {
    final controller = TextEditingController(text: text);
    final changes = <String>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: NfField(
            controller: controller,
            voice: true,
            onChanged: changes.add,
          ),
        ),
      ),
    );
    return (controller, changes);
  }

  testWidgets('no microphone where the platform can’t listen', (tester) async {
    VoiceInputButton.engine = _FakeEngine(supported: false);
    await field(tester);
    expect(find.byTooltip('Voice input'), findsNothing);
  });

  testWidgets('words arrive as they’re heard, and stop keeps them', (
    tester,
  ) async {
    final engine = VoiceInputButton.engine = _FakeEngine();
    final (controller, changes) = await field(tester, text: 'old');
    await tester.tap(find.byTooltip('Voice input'));
    await tester.pump();
    expect(find.byTooltip('Stop listening'), findsOneWidget);
    expect(find.byTooltip('Cancel voice input'), findsOneWidget);

    engine.words!('late night', false);
    await tester.pump();
    expect(controller.text, 'late night');
    engine.words!('late night trip hop', false);
    await tester.pump();
    expect(controller.text, 'late night trip hop');
    expect(controller.selection.baseOffset, controller.text.length);
    expect(changes, ['late night', 'late night trip hop']);

    await tester.tap(find.byTooltip('Stop listening'));
    await tester.pump();
    expect(engine.stops, 1);
    expect(find.byTooltip('Voice input'), findsOneWidget);
    // The last words come after the stop.
    engine.words!('late night trip-hop', true);
    engine.done!();
    await tester.pump();
    expect(controller.text, 'late night trip-hop');
  });

  testWidgets('cancel puts back what was there', (tester) async {
    final engine = VoiceInputButton.engine = _FakeEngine();
    final (controller, changes) = await field(tester, text: 'aurora');
    await tester.tap(find.byTooltip('Voice input'));
    await tester.pump();
    engine.words!('something else', false);
    await tester.pump();
    await tester.tap(find.byTooltip('Cancel voice input'));
    await tester.pump();
    expect(engine.cancels, 1);
    expect(controller.text, 'aurora');
    expect(changes.last, 'aurora');
    // Anything the recognizer still sends is dropped.
    engine.words!('late', true);
    await tester.pump();
    expect(controller.text, 'aurora');
  });

  testWidgets('the pulse swells with the level', (tester) async {
    final engine = VoiceInputButton.engine = _FakeEngine();
    await field(tester);
    await tester.tap(find.byTooltip('Voice input'));
    await tester.pump();
    double scale() => tester
        .widgetList<Transform>(
          find.descendant(
            of: find.byType(VoiceInputButton),
            matching: find.byType(Transform),
          ),
        )
        .map((t) => t.transform.getMaxScaleOnAxis())
        .reduce((a, b) => a > b ? a : b);
    engine.level!(-2);
    await tester.pumpAndSettle();
    final quiet = scale();
    engine.level!(9);
    await tester.pumpAndSettle();
    expect(scale(), greaterThan(quiet + 0.3));
    engine.done!();
    await tester.pump();
    expect(find.byTooltip('Voice input'), findsOneWidget);
  });

  test('the level meter widens to whatever scale arrives', () {
    final meter = LevelMeter();
    expect(meter.level(10), 1);
    expect(meter.level(-2), 0);
    expect(meter.level(-40), 0);
    expect(meter.level(-2), closeTo(38 / 50, 1e-9));
  });

  test('only voice_input.dart listens', () {
    final problems = [
      for (final file in Directory('lib').listSync(recursive: true))
        if (file is File &&
            file.path.endsWith('.dart') &&
            !file.path
                .replaceAll(r'\', '/')
                .endsWith('widgets/voice_input.dart') &&
            file.readAsStringSync().contains('package:speech_to_text'))
          file.path,
    ];
    expect(problems, isEmpty, reason: 'use NfField(voice: true)');
  });

  test('every free-text field in Music and Search takes voice', () {
    final problems = <String>[];
    for (final root in _voiced) {
      for (final file in Directory(root).listSync(recursive: true)) {
        if (file is! File || !file.path.endsWith('.dart')) continue;
        final source = file.readAsStringSync();
        for (final match in RegExp(r'\bNfField\(').allMatches(source)) {
          // The call's arguments, to its closing parenthesis.
          var depth = 0;
          var end = match.end - 1;
          for (; end < source.length; end++) {
            final c = source[end];
            if (c == '(') depth++;
            if (c == ')' && --depth == 0) break;
          }
          final call = source.substring(match.start, end);
          final numeric = call.contains('TextInputType.number');
          final secret = call.contains('obscure: true');
          if (!call.contains('voice:') && !numeric && !secret) {
            final line = '\n'.allMatches(source.substring(0, match.start));
            problems.add('${file.path}:${line.length + 1}');
          }
        }
      }
    }
    expect(
      problems,
      isEmpty,
      reason: 'pass voice: true to these, or voice: false with why',
    );
  });
}
