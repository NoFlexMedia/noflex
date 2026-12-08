// SPDX-License-Identifier: AGPL-3.0-only
//
// The one selector for a number the viewer tunes (a book's speed, the sleep
// timer), as the web's StepSelector: the value large, a fine stepper that
// speeds up while held, a slider, presets and Reset. Steps follow a
// `StepRule` from listening.dart, so a held button or key coarsens and lands on
// round values as the TV's D-pad does. The value can be typed when [parse] is
// given.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:flutter/services.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

import '../features/books/listening.dart';
import '../theme.dart';
import 'nf_button.dart';
import 'nf_chip.dart';

class NfStepSelector extends StatefulWidget {
  const NfStepSelector({
    super.key,
    required this.value,
    required this.stepper,
    required this.format,
    required this.onChanged,
    required this.label,
    this.presets = const [],
    this.presetLabel,
    this.onPick,
    this.selected,
    this.reset,
    this.parse,
    this.hint,
    this.slider = true,
    this.compact = false,
  });

  final double value;
  final StepRule stepper;
  final String Function(double value) format;
  final ValueChanged<double> onChanged;

  /// What the value is, for assistive tech and the typing field.
  final String label;
  final List<double> presets;
  final String Function(double value)? presetLabel;

  /// A preset as an action (starting a timer), rather than a value to set.
  final ValueChanged<double>? onPick;

  /// The preset shown as chosen; the value itself when null.
  final double? selected;

  /// Where Reset goes; no Reset when null.
  final double? reset;
  final double? Function(String text)? parse;
  final String? hint;
  final bool slider;

  /// Only the stepper, inline.
  final bool compact;

  @override
  State<NfStepSelector> createState() => _NfStepSelectorState();
}

class _NfStepSelectorState extends State<NfStepSelector> {
  Timer? _hold;
  var _repeats = 0;
  DateTime _lastKey = DateTime.fromMillisecondsSinceEpoch(0);
  var _keyRepeats = 0;

  /// The value as it stands mid-hold, ahead of a parent's rebuild.
  late double _value = widget.value;

  @override
  void didUpdateWidget(NfStepSelector old) {
    super.didUpdateWidget(old);
    _value = widget.value;
  }

  @override
  void dispose() {
    _hold?.cancel();
    super.dispose();
  }

  void _step(int direction, [int repeats = 0]) {
    final next = nudge(widget.stepper, _value, direction, repeats: repeats);
    if (next == _value) return;
    _value = next;
    widget.onChanged(next);
  }

  void _startHold(int direction) {
    _hold?.cancel();
    _repeats = 0;
    _hold = Timer(const Duration(milliseconds: 400), () {
      _hold = Timer.periodic(
        const Duration(milliseconds: 90),
        (_) => _step(direction, ++_repeats),
      );
    });
  }

  void _endHold() {
    _hold?.cancel();
    _hold = null;
  }

  KeyEventResult _key(FocusNode _, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    final direction =
        key == LogicalKeyboardKey.arrowUp ||
            key == LogicalKeyboardKey.arrowRight
        ? 1
        : key == LogicalKeyboardKey.arrowDown ||
              key == LogicalKeyboardKey.arrowLeft
        ? -1
        : 0;
    if (direction == 0) return KeyEventResult.ignored;
    final now = DateTime.now();
    if (event is KeyRepeatEvent &&
        now.difference(_lastKey) < const Duration(milliseconds: 90)) {
      return KeyEventResult.handled;
    }
    _keyRepeats = event is KeyRepeatEvent ? _keyRepeats + 1 : 0;
    _lastKey = now;
    _step(direction, _keyRepeats);
    return KeyEventResult.handled;
  }

  Future<void> _type() async {
    final parse = widget.parse;
    if (parse == null) return;
    final controller = TextEditingController(text: widget.format(_value));
    final typed = await showDialog<String>(
      context: context,
      builder: (context) => AlertDialog(
        backgroundColor: NfColors.bgRaised,
        title: Text(widget.label, style: NfType.sectionTitle),
        content: TextField(
          controller: controller,
          autofocus: true,
          style: nfText(18, weight: 600),
          decoration: InputDecoration(hintText: widget.hint),
          onSubmitted: (text) => Navigator.of(context).pop(text),
        ),
        actions: [
          NfButton(
            label: 'Cancel',
            style: NfButtonStyle.ghost,
            size: NfButtonSize.small,
            onPressed: () => Navigator.of(context).pop(),
          ),
          NfButton(
            label: 'Set',
            style: NfButtonStyle.primary,
            size: NfButtonSize.small,
            onPressed: () => Navigator.of(context).pop(controller.text),
          ),
        ],
      ),
    );
    controller.dispose();
    final value = typed == null ? null : parse(typed);
    if (value != null && mounted) {
      _value = value;
      widget.onChanged(value);
    }
  }

  Widget _button(int direction, {double size = 44}) {
    final atEnd = direction < 0
        ? _value <= widget.stepper.min
        : _value >= widget.stepper.max;
    return Listener(
      onPointerDown: atEnd ? null : (_) => _startHold(direction),
      onPointerUp: (_) => _endHold(),
      onPointerCancel: (_) => _endHold(),
      child: NfIconButton(
        icon: direction < 0
            ? PhosphorIconsRegular.minus
            : PhosphorIconsRegular.plus,
        label: direction < 0 ? 'Less' : 'More',
        size: size,
        iconSize: size * 0.4,
        background: NfColors.surface2,
        showTooltip: false,
        onPressed: atEnd ? null : () => _step(direction),
      ),
    );
  }

  @override
  Widget build(BuildContext context) {
    final text = widget.format(_value);
    final value = Focus(
      onKeyEvent: _key,
      child: Semantics(
        label: widget.label,
        value: text,
        increasedValue: widget.format(nudge(widget.stepper, _value, 1)),
        decreasedValue: widget.format(nudge(widget.stepper, _value, -1)),
        onIncrease: () => _step(1),
        onDecrease: () => _step(-1),
        excludeSemantics: true,
        child: InkWell(
          onTap: widget.parse == null ? null : _type,
          borderRadius: BorderRadius.circular(NfRadii.m),
          child: Padding(
            padding: EdgeInsets.symmetric(
              horizontal: widget.compact ? 6 : 14,
              vertical: widget.compact ? 2 : 4,
            ),
            child: Text(
              text,
              textAlign: TextAlign.center,
              style: widget.compact
                  ? nfText(
                      15,
                      weight: 700,
                    ).copyWith(fontFeatures: NfType.tabular)
                  : nfText(
                      34,
                      weight: 750,
                      letterSpacing: -0.8,
                    ).copyWith(fontFeatures: NfType.tabular),
            ),
          ),
        ),
      ),
    );
    if (widget.compact) {
      return Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          _button(-1, size: 34),
          ConstrainedBox(
            constraints: const BoxConstraints(minWidth: 64),
            child: value,
          ),
          _button(1, size: 34),
        ],
      );
    }
    final unit = widget.stepper.unit;
    final divisions = ((widget.stepper.max - widget.stepper.min) / unit)
        .round();
    final label = widget.presetLabel ?? widget.format;
    final chosen = widget.selected ?? _value;
    return Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        Row(
          children: [
            _button(-1),
            Expanded(child: Center(child: value)),
            _button(1),
          ],
        ),
        if (widget.slider)
          Slider(
            value: _value.clamp(widget.stepper.min, widget.stepper.max),
            min: widget.stepper.min,
            max: widget.stepper.max,
            divisions: divisions,
            activeColor: NfColors.accent,
            inactiveColor: NfColors.surface3,
            semanticFormatterCallback: widget.format,
            onChanged: (next) {
              final snapped = (next / unit).round() * unit;
              final value = (snapped * 100).round() / 100;
              if (value == _value) return;
              _value = value;
              widget.onChanged(value);
            },
          ),
        if (widget.hint case final hint?)
          Padding(
            padding: const EdgeInsets.only(bottom: 10),
            child: Text(
              hint,
              textAlign: TextAlign.center,
              style: NfType.caption,
            ),
          ),
        if (widget.presets.isNotEmpty || widget.reset != null)
          Wrap(
            spacing: 8,
            runSpacing: 8,
            alignment: WrapAlignment.center,
            crossAxisAlignment: WrapCrossAlignment.center,
            children: [
              for (final preset in widget.presets)
                NfChip(
                  label(preset),
                  size: NfChipSize.regular,
                  look: NfChipLook.outline,
                  selected: (chosen - preset).abs() < 0.001,
                  onTap: () => (widget.onPick ?? widget.onChanged)(preset),
                ),
              if (widget.reset case final reset?)
                NfButton(
                  label: 'Reset',
                  icon: const Icon(
                    PhosphorIconsRegular.arrowCounterClockwise,
                    size: 15,
                  ),
                  style: NfButtonStyle.ghost,
                  size: NfButtonSize.small,
                  onPressed: (_value - reset).abs() < 0.001
                      ? null
                      : () => widget.onChanged(reset),
                ),
            ],
          ),
      ],
    );
  }
}
