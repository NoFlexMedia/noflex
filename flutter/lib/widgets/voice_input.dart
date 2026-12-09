// SPDX-License-Identifier: AGPL-3.0-only
//
// Voice input for a text field: a microphone at the field's end that
// listens through the platform's own recognizer, writes what it hears into
// the field as it hears it, and pulses with how loud the room is. A second
// press stops and keeps the words; the ✕ beside it cancels and puts back
// what was there. Where the platform has no recognizer it isn't drawn.
// NfField(voice: true) is how a field gets one; nothing else listens.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/foundation.dart';
import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:speech_to_text/speech_to_text.dart';

import '../di.dart';
import '../services/toast_service.dart';
import '../theme.dart';

/// Whether this build of the app can take voice input: Android, iOS and
/// macOS have a recognizer the plugin reaches. Its Windows support is a
/// beta its authors say isn't ready, and Linux has none.
bool get dictationSupported =>
    !kIsWeb &&
    switch (defaultTargetPlatform) {
      TargetPlatform.android ||
      TargetPlatform.iOS ||
      TargetPlatform.macOS => true,
      _ => false,
    };

/// The recognizer, behind a seam so tests can stand one in.
abstract interface class DictationEngine {
  bool get supported;

  /// Listens until a pause, [stop] or [cancel]: [onWords] gets everything
  /// heard so far each time it changes, [onLevel] the input level in dB,
  /// and [onDone] once it's over, however it ends. False when it can't
  /// start: no recognizer, or the microphone refused.
  Future<bool> listen({
    required void Function(String words, bool last) onWords,
    required void Function(double db) onLevel,
    required void Function() onDone,
  });

  /// Stops listening; the last words still arrive.
  Future<void> stop();

  /// Stops listening and drops what wasn't sent yet.
  Future<void> cancel();
}

class SpeechDictation implements DictationEngine {
  final _speech = SpeechToText();
  var _ready = false;

  /// The listen under way's end. The plugin keeps the callbacks it was
  /// first initialized with, so they reach each listen through this.
  void Function()? _done;

  @override
  bool get supported => dictationSupported;

  void _finish() {
    final done = _done;
    _done = null;
    done?.call();
  }

  @override
  Future<bool> listen({
    required void Function(String words, bool last) onWords,
    required void Function(double db) onLevel,
    required void Function() onDone,
  }) async {
    // Only one field listens at a time.
    _finish();
    if (!_ready) {
      try {
        _ready = await _speech.initialize(
          onError: (_) => _finish(),
          onStatus: (status) {
            if (status == SpeechToText.doneStatus) _finish();
          },
        );
      } on Object {
        return false;
      }
      // Not kept when refused, so granting the microphone later works.
      if (!_ready) return false;
    }
    _done = onDone;
    try {
      await _speech.listen(
        onResult: (result) =>
            onWords(result.recognizedWords, result.finalResult),
        onSoundLevelChange: onLevel,
        listenOptions: SpeechListenOptions(
          partialResults: true,
          cancelOnError: true,
          listenMode: ListenMode.search,
          pauseFor: const Duration(seconds: 3),
          listenFor: const Duration(seconds: 30),
        ),
      );
    } on Object {
      _done = null;
      return false;
    }
    return true;
  }

  @override
  Future<void> stop() => _speech.stop();

  @override
  Future<void> cancel() async {
    await _speech.cancel();
    _finish();
  }
}

/// Maps the recognizer's dB onto 0 to 1. Platforms report on different
/// scales (Android about −2 to 10, Apple's lower), so the range widens to
/// whatever arrives.
class LevelMeter {
  double _low = -2;
  double _high = 10;

  double level(double db) {
    _low = math.min(_low, db);
    _high = math.max(_high, db);
    final span = _high - _low;
    return span <= 0 ? 0 : ((db - _low) / span).clamp(0.0, 1.0);
  }
}

class VoiceInputButton extends StatefulWidget {
  const VoiceInputButton({super.key, required this.controller, this.onChanged});

  /// The app's recognizer; tests swap in their own.
  static DictationEngine engine = SpeechDictation();

  final TextEditingController controller;

  /// Told each change, as typing would.
  final ValueChanged<String>? onChanged;

  @override
  State<VoiceInputButton> createState() => _VoiceInputButtonState();
}

class _VoiceInputButtonState extends State<VoiceInputButton> {
  final _listening = signal(false);
  final _level = signal(0.0);
  final _meter = LevelMeter();

  /// What the field said before listening, for a cancel to put back.
  String _before = '';
  var _session = 0;

  DictationEngine get _engine => VoiceInputButton.engine;

  @override
  void dispose() {
    if (_listening.peek()) unawaited(_engine.cancel());
    _session++;
    super.dispose();
  }

  Future<void> _start() async {
    final session = ++_session;
    _before = widget.controller.text;
    batch(() {
      _listening.value = true;
      _level.value = 0;
    });
    final started = await _engine.listen(
      onWords: (words, _) {
        if (!mounted || session != _session || words.isEmpty) return;
        _write(words);
      },
      onLevel: (db) {
        if (mounted && session == _session) _level.value = _meter.level(db);
      },
      onDone: () {
        if (!mounted || session != _session) return;
        batch(() {
          _listening.value = false;
          _level.value = 0;
        });
      },
    );
    if (!mounted || session != _session || started) return;
    _listening.value = false;
    getIt<ToastService>().show(
      'Voice input isn’t available. Check that NoFlex may use the '
      'microphone in your device’s settings.',
      kind: ToastKind.error,
    );
  }

  void _write(String text) {
    widget.controller.value = TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: text.length),
    );
    widget.onChanged?.call(text);
  }

  Future<void> _stop() async {
    batch(() {
      _listening.value = false;
      _level.value = 0;
    });
    await _engine.stop();
  }

  Future<void> _cancel() async {
    _session++;
    batch(() {
      _listening.value = false;
      _level.value = 0;
    });
    await _engine.cancel();
    if (mounted && widget.controller.text != _before) _write(_before);
  }

  @override
  Widget build(BuildContext context) {
    if (!_engine.supported) return const SizedBox.shrink();
    return SignalBuilder(
      builder: (context) {
        final listening = _listening.value;
        final still = MediaQuery.disableAnimationsOf(context);
        return Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            if (listening)
              IconButton(
                tooltip: 'Cancel voice input',
                visualDensity: VisualDensity.compact,
                icon: const Icon(
                  PhosphorIconsRegular.x,
                  size: 16,
                  color: NfColors.text2,
                ),
                onPressed: () => unawaited(_cancel()),
              ),
            Semantics(
              liveRegion: listening,
              child: IconButton(
                tooltip: listening ? 'Stop listening' : 'Voice input',
                visualDensity: VisualDensity.compact,
                onPressed: () => unawaited(listening ? _stop() : _start()),
                icon: SizedBox.square(
                  dimension: 30,
                  child: Stack(
                    alignment: Alignment.center,
                    clipBehavior: Clip.none,
                    children: [
                      if (listening) _Pulse(level: _level.value, still: still),
                      Icon(
                        listening
                            ? PhosphorIconsFill.microphone
                            : PhosphorIconsRegular.microphone,
                        size: 18,
                        color: listening ? NfColors.accentInk : NfColors.text2,
                      ),
                    ],
                  ),
                ),
              ),
            ),
          ],
        );
      },
    );
  }
}

/// The accent disc behind a listening microphone, swelling with the
/// room's level; with reduced motion it brightens instead.
class _Pulse extends StatelessWidget {
  const _Pulse({required this.level, required this.still});
  final double level;
  final bool still;

  @override
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
    tween: Tween(end: level),
    // Short, so it follows speech without jitter.
    duration: const Duration(milliseconds: 110),
    builder: (context, level, _) => Stack(
      alignment: Alignment.center,
      clipBehavior: Clip.none,
      children: [
        Transform.scale(
          scale: still ? 1 : 1 + 0.55 * level,
          child: DecoratedBox(
            decoration: BoxDecoration(
              shape: BoxShape.circle,
              color: NfColors.accent.withValues(
                alpha: still ? 0.25 + 0.35 * level : 0.28,
              ),
            ),
            child: const SizedBox.square(dimension: 30),
          ),
        ),
        const DecoratedBox(
          decoration: BoxDecoration(
            shape: BoxShape.circle,
            color: NfColors.accent,
          ),
          child: SizedBox.square(dimension: 28),
        ),
      ],
    ),
  );
}
