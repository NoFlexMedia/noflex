// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../theme.dart';
import 'nf_press.dart';

/// One card of [NfChoices].
class NfChoice<T> {
  const NfChoice({
    required this.value,
    required this.title,
    required this.body,
    this.icon,
    this.note,
    this.enabled = true,
  });

  final T value;
  final String title;
  final String body;
  final IconData? icon;

  /// A short tag beside the title: "Recommended", "Default".
  final String? note;
  final bool enabled;
}

/// One choice among a few, each a card that says what it means, as the web's
/// `Choices.svelte`. A group of radios to assistive tech. Side by side in
/// [columns] (every item when 0) while each gets 220 or more, stacked below.
class NfChoices<T> extends StatelessWidget {
  const NfChoices({
    super.key,
    required this.items,
    required this.value,
    required this.onChanged,
    this.columns = 0,
    this.enabled = true,
    this.label,
  });

  final List<NfChoice<T>> items;
  final T? value;
  final ValueChanged<T> onChanged;
  final int columns;
  final bool enabled;
  final String? label;

  static const _gap = 10.0;

  @override
  Widget build(BuildContext context) => Semantics(
    label: label,
    container: true,
    child: LayoutBuilder(
      builder: (context, constraints) {
        final wanted = columns == 0 ? items.length : columns;
        final fit = ((constraints.maxWidth + _gap) / (220 + _gap)).floor();
        final count = math.max(1, math.min(wanted, fit));
        final rows = <Widget>[];
        for (var start = 0; start < items.length; start += count) {
          final row = items.sublist(
            start,
            math.min(start + count, items.length),
          );
          rows.add(
            // Cards in a row share the tallest one's height.
            IntrinsicHeight(
              child: Row(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  for (final (index, item) in row.indexed) ...[
                    if (index > 0) const SizedBox(width: _gap),
                    Expanded(
                      child: _ChoiceCard<T>(
                        item: item,
                        selected: item.value == value,
                        enabled: enabled && item.enabled,
                        onTap: () {
                          if (item.value != value) onChanged(item.value);
                        },
                      ),
                    ),
                  ],
                  // A short last row keeps the others' widths.
                  for (var i = row.length; i < count; i++) ...[
                    const SizedBox(width: _gap),
                    const Expanded(child: SizedBox()),
                  ],
                ],
              ),
            ),
          );
        }
        return Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          spacing: _gap,
          children: rows,
        );
      },
    ),
  );
}

class _ChoiceCard<T> extends StatefulWidget {
  const _ChoiceCard({
    required this.item,
    required this.selected,
    required this.enabled,
    required this.onTap,
  });

  final NfChoice<T> item;
  final bool selected;
  final bool enabled;
  final VoidCallback onTap;

  @override
  State<_ChoiceCard<T>> createState() => _ChoiceCardState<T>();
}

class _ChoiceCardState<T> extends State<_ChoiceCard<T>> {
  final _hover = signal(false);

  @override
  Widget build(BuildContext context) {
    final item = widget.item;
    final selected = widget.selected;
    final still = MediaQuery.disableAnimationsOf(context);
    final duration = still ? Duration.zero : NfMotion.base;
    final card = SignalBuilder(
      builder: (context) {
        final hover = _hover.value && widget.enabled && !selected;
        return AnimatedSlide(
          offset: Offset(0, hover ? -0.012 : 0),
          duration: still ? Duration.zero : NfMotion.pressUp,
          curve: NfMotion.spring,
          child: NfPressable(
            builder: (context, onPress) => AnimatedContainer(
              duration: duration,
              curve: NfMotion.easeOut,
              decoration: BoxDecoration(
                color: selected
                    ? const Color(0x0DD4FF5A)
                    : hover
                    ? NfColors.surface2
                    : NfColors.surface,
                borderRadius: BorderRadius.circular(NfRadii.m),
                border: Border.all(
                  color: selected
                      ? NfColors.accent
                      : hover
                      ? NfColors.lineStrong
                      : NfColors.line,
                  width: selected ? 1.5 : 1,
                ),
              ),
              child: Material(
                type: MaterialType.transparency,
                child: InkWell(
                  borderRadius: BorderRadius.circular(NfRadii.m),
                  onTap: widget.enabled ? widget.onTap : null,
                  onHighlightChanged: onPress,
                  onHover: (value) => _hover.value = value,
                  child: Padding(
                    // The chosen card's border is thicker; its content stays put.
                    padding: EdgeInsets.all(selected ? 15.5 : 16),
                    child: _content(item, selected, duration),
                  ),
                ),
              ),
            ),
          ),
        );
      },
    );
    return Semantics(
      inMutuallyExclusiveGroup: true,
      checked: selected,
      enabled: widget.enabled,
      button: true,
      label: item.title,
      hint: item.body,
      excludeSemantics: true,
      child: Opacity(opacity: widget.enabled ? 1 : 0.5, child: card),
    );
  }

  Widget _content(NfChoice<T> item, bool selected, Duration duration) => Column(
    crossAxisAlignment: CrossAxisAlignment.start,
    children: [
      Row(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (item.icon != null)
            AnimatedContainer(
              duration: duration,
              width: 38,
              height: 38,
              decoration: BoxDecoration(
                color: selected ? NfColors.accentSoft : NfColors.surface2,
                borderRadius: BorderRadius.circular(11),
              ),
              child: Icon(
                item.icon,
                size: 20,
                color: selected ? NfColors.accent : NfColors.text2,
              ),
            ),
          const Spacer(),
          _Tick(on: selected, duration: duration),
        ],
      ),
      const SizedBox(height: 10),
      Wrap(
        spacing: 8,
        runSpacing: 4,
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          Text(item.title, style: nfText(15, weight: 650)),
          if (item.note != null)
            Text(
              item.note!.toUpperCase(),
              style: nfText(
                10.5,
                weight: 650,
                color: NfColors.accent,
                letterSpacing: 0.6,
              ),
            ),
        ],
      ),
      const SizedBox(height: 6),
      Text(item.body, style: NfType.caption.copyWith(height: 1.5)),
    ],
  );
}

/// The radio's mark: a ring that fills, its check springing in.
class _Tick extends StatelessWidget {
  const _Tick({required this.on, required this.duration});
  final bool on;
  final Duration duration;

  @override
  Widget build(BuildContext context) => AnimatedContainer(
    duration: duration,
    curve: NfMotion.easeOut,
    width: 22,
    height: 22,
    decoration: BoxDecoration(
      shape: BoxShape.circle,
      color: on ? NfColors.accent : Colors.transparent,
      border: Border.all(
        color: on ? NfColors.accent : NfColors.lineStrong,
        width: 1.5,
      ),
    ),
    child: AnimatedScale(
      scale: on ? 1 : 0,
      duration: duration == Duration.zero ? duration : NfMotion.slow,
      curve: NfMotion.spring,
      child: const Icon(
        PhosphorIconsBold.check,
        size: 12,
        color: NfColors.accentInk,
      ),
    ),
  );
}
