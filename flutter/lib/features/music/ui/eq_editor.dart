// SPDX-License-Identifier: AGPL-3.0-only
//
// The equalizer: ten bands on a curve with a preamp beside them. Dragging a
// band bends the curve and the sound together; the engine moves its filters
// live, so nothing gaps.

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../../di.dart';
import '../../../services/nav_service.dart';
import '../../../theme.dart';
import '../../../widgets/nf_button.dart';
import '../../../widgets/nf_chip.dart';
import '../engine/audio_chain.dart';
import '../music_service.dart';
import 'eq_curve.dart';

Future<void> openEqualizer() =>
    getIt<NavService>().openSheet<void>((_) => const EqEditor(), wide: true);

/// A band's centre as it's labelled: 62, 500, 1k, 16k.
String bandLabel(int hz) => hz >= 1000 ? '${hz ~/ 1000}k' : '$hz';

String _db(double db) =>
    '${db > 0
        ? '+'
        : db < 0
        ? '−'
        : ''}${db.abs().toStringAsFixed(1)} dB';

class EqEditor extends StatefulWidget {
  const EqEditor({super.key});

  @override
  State<EqEditor> createState() => _EqEditorState();
}

class _EqEditorState extends State<EqEditor> {
  /// A band is under the finger: the curve follows it at once rather than
  /// easing after it.
  final _dragging = signal(false);

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    final settings = getIt<MusicService>().settings;
    void change(EqSettings Function(EqSettings eq) edit) =>
        settings.update((prefs) => prefs.copyWith(eq: edit(prefs.eq)));
    return SafeArea(
      child: SingleChildScrollView(
        padding: const EdgeInsets.fromLTRB(22, 20, 22, 20),
        child: SignalBuilder(
          builder: (context) {
            final prefs = settings.prefs.value;
            final eq = prefs.eq;
            final bitPerfect = prefs.output.bitPerfect;
            return Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              mainAxisSize: MainAxisSize.min,
              children: [
                Row(
                  children: [
                    Expanded(
                      child: Text('Equalizer', style: nfText(19, weight: 700)),
                    ),
                    Switch(
                      value: eq.enabled,
                      onChanged: bitPerfect
                          ? null
                          : (on) => change((eq) => eq.withEnabled(on)),
                    ),
                  ],
                ),
                Text(
                  bitPerfect
                      ? 'Bit-perfect output plays every sample as it is, so '
                            'the equalizer is off while it’s on.'
                      : 'On this device only.',
                  style: NfType.caption,
                ),
                const SizedBox(height: 14),
                Wrap(
                  spacing: 6,
                  runSpacing: 6,
                  children: [
                    for (final preset in eqPresets)
                      NfChip(
                        preset.name,
                        size: NfChipSize.regular,
                        selected: eq.preset == preset.id,
                        onTap: () => change(
                          (eq) => eq.withPreset(preset).withEnabled(true),
                        ),
                      ),
                    NfChip(
                      'Custom',
                      size: NfChipSize.regular,
                      selected: eq.preset == 'custom',
                      enabled: false,
                    ),
                  ],
                ),
                const SizedBox(height: 18),
                // A preset morphs the curve into its shape. libmpv can't
                // hand out levels without another filter and a poll, so no
                // spectrum moves behind it.
                SizedBox(
                  height: 120,
                  child: TweenAnimationBuilder<List<double>>(
                    tween: _GainsTween(
                      end: [for (final gain in eq.gains) gain + eq.preampDb],
                    ),
                    duration: still || _dragging.value
                        ? Duration.zero
                        : NfMotion.slow,
                    curve: NfMotion.easeOut,
                    builder: (context, gains, _) => CustomPaint(
                      painter: EqCurvePainter(
                        gains,
                        enabled: eq.enabled && !bitPerfect,
                      ),
                    ),
                  ),
                ),
                const SizedBox(height: 12),
                SizedBox(
                  height: 220,
                  child: Row(
                    children: [
                      for (var band = 0; band < eqBands.length; band++)
                        Expanded(
                          child: _BandSlider(
                            label: bandLabel(eqBands[band]),
                            name: '${bandLabel(eqBands[band])}Hz',
                            value: eq.gains[band],
                            onChanged: (db) =>
                                change((eq) => eq.withBand(band, db)),
                            onDragging: (on) => _dragging.value = on,
                          ),
                        ),
                      Container(
                        width: 1,
                        margin: const EdgeInsets.symmetric(horizontal: 6),
                        color: NfColors.line,
                      ),
                      SizedBox(
                        width: 52,
                        child: _BandSlider(
                          label: 'Pre',
                          name: 'Preamp',
                          value: eq.preampDb,
                          accent: false,
                          onChanged: (db) => change((eq) => eq.withPreamp(db)),
                          onDragging: (on) => _dragging.value = on,
                        ),
                      ),
                    ],
                  ),
                ),
                const SizedBox(height: 12),
                Row(
                  children: [
                    Expanded(
                      child: Text(
                        'Lower the preamp as far as the highest band, or loud '
                        'passages clip.',
                        style: NfType.caption,
                      ),
                    ),
                    NfButton(
                      label: 'Reset',
                      style: NfButtonStyle.ghost,
                      size: NfButtonSize.small,
                      icon: const Icon(
                        PhosphorIconsRegular.arrowCounterClockwise,
                        size: 16,
                      ),
                      onPressed: () =>
                          change((eq) => eq.withPreset(eqPresets.first)),
                    ),
                  ],
                ),
              ],
            );
          },
        ),
      ),
    );
  }
}

/// One band upright: its gain above, the slider, its centre below. Set
/// from elsewhere (a preset, Reset), its handle springs to the new gain;
/// under the finger it follows exactly.
class _BandSlider extends StatefulWidget {
  const _BandSlider({
    required this.label,
    required this.name,
    required this.value,
    required this.onChanged,
    required this.onDragging,
    this.accent = true,
  });

  final String label;
  final String name;
  final double value;
  final bool accent;
  final ValueChanged<double> onChanged;
  final ValueChanged<bool> onDragging;

  @override
  State<_BandSlider> createState() => _BandSliderState();
}

class _BandSliderState extends State<_BandSlider> {
  final _held = signal(false);

  void _hold(bool on) {
    _held.value = on;
    widget.onDragging(on);
  }

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    final value = widget.value.clamp(-eqRangeDb, eqRangeDb);
    return Column(
      children: [
        Text(
          widget.value == 0
              ? '0'
              : '${widget.value > 0 ? '+' : '−'}'
                    '${widget.value.abs().toStringAsFixed(1)}',
          style: nfText(
            10.5,
            weight: 600,
            color: NfColors.text2,
            features: NfType.tabular,
          ),
        ),
        Expanded(
          child: RotatedBox(
            quarterTurns: 3,
            child: SliderTheme(
              data: SliderTheme.of(context).copyWith(
                trackHeight: 3,
                activeTrackColor: widget.accent
                    ? NfColors.accent
                    : NfColors.text2,
                inactiveTrackColor: NfColors.surface3,
                thumbColor: NfColors.text,
                overlayColor: NfColors.accentSoft,
                thumbShape: const RoundSliderThumbShape(enabledThumbRadius: 7),
                showValueIndicator: ShowValueIndicator.never,
              ),
              child: SignalBuilder(
                builder: (context) => TweenAnimationBuilder<double>(
                  tween: Tween(end: value),
                  duration: still || _held.value
                      ? Duration.zero
                      : NfMotion.slow,
                  curve: NfMotion.spring,
                  builder: (context, shown, _) => Slider(
                    value: shown.clamp(-eqRangeDb, eqRangeDb),
                    min: -eqRangeDb,
                    max: eqRangeDb,
                    divisions: (eqRangeDb * 4).round(),
                    semanticFormatterCallback: (db) =>
                        '${widget.name} ${_db(db)}',
                    onChangeStart: (_) => _hold(true),
                    onChangeEnd: (_) => _hold(false),
                    onChanged: widget.onChanged,
                  ),
                ),
              ),
            ),
          ),
        ),
        Text(
          widget.label,
          style: nfText(10.5, weight: 600, color: NfColors.text3),
        ),
      ],
    );
  }
}

/// Ten gains easing into ten others, band by band.
class _GainsTween extends Tween<List<double>> {
  _GainsTween({required List<double> end}) : super(end: end);

  @override
  List<double> lerp(double t) {
    final to = end!;
    final from = begin ?? to;
    return [
      for (var i = 0; i < to.length; i++)
        i < from.length ? from[i] + (to[i] - from[i]) * t : to[i],
    ];
  }
}
