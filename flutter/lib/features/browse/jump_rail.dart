// SPDX-License-Identifier: AGPL-3.0-only
//
// The jump rail (DESIGN.md, Browsing a long list): a long list's sections down
// the grid's right edge, the one at the top lit. A tap jumps; a press and drag
// scrubs, naming the section under the finger in a bubble beside it.

import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/gestures.dart';
import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../theme.dart';

final _labelStyle = nfText(11, weight: 650, color: NfColors.text3);

/// How wide a rail for [labels] is: its widest label, and never narrower
/// than a thumb on a phone.
double jumpRailWidth(List<String> labels, {required bool compact}) {
  var widest = 0.0;
  for (final label in labels) {
    final painter = TextPainter(
      text: TextSpan(text: label, style: _labelStyle),
      textDirection: TextDirection.ltr,
    )..layout();
    widest = math.max(widest, painter.width);
    painter.dispose();
  }
  return math.max(widest + 14, compact ? 32 : 24);
}

/// A place on the rail: one section's label, or a dot standing for the
/// sections folded between two labels.
typedef _Slot = ({String? label, int from, int to});

/// Every section's label when they fit; otherwise as many as fit, evenly
/// spread and always the first and last, with a dot between each two.
List<_Slot> _slots(List<String> labels, int fit) {
  final count = labels.length;
  if (count <= fit) {
    return [for (var i = 0; i < count; i++) (label: labels[i], from: i, to: i)];
  }
  final kept = math.max(2, (fit + 1) ~/ 2);
  final slots = <_Slot>[];
  var last = -1;
  for (var j = 0; j < kept; j++) {
    final i = (j * (count - 1) / (kept - 1)).round();
    if (i <= last) continue;
    if (i > last + 1 && last >= 0) {
      slots.add((label: null, from: last + 1, to: i - 1));
    }
    slots.add((label: labels[i], from: i, to: i));
    last = i;
  }
  return slots;
}

class JumpRail extends StatefulWidget {
  const JumpRail({
    super.key,
    required this.labels,
    required this.current,
    required this.onJump,
  });

  final List<String> labels;

  /// The section at the top of the grid.
  final ReadonlySignal<int> current;
  final void Function(int section) onJump;

  @override
  State<JumpRail> createState() => _JumpRailState();
}

class _JumpRailState extends State<JumpRail> {
  /// Where the press is down the rail and the section under it, while it's
  /// down.
  final _drag = signal<({double y, int section})?>(null);
  final _hover = signal<double?>(null);
  final _focused = signal(false);
  var _touch = false;

  List<_Slot> _laid = const [];
  double _top = 0;
  double _extent = 16;

  int _sectionAt(double y) {
    if (_laid.isEmpty) return 0;
    final at = ((y - _top) / _extent).clamp(0.0, _laid.length - 0.001);
    final slot = _laid[at.floor()];
    final within = at - at.floor();
    return slot.from + (within * (slot.to - slot.from + 1)).floor();
  }

  void _press(double y) {
    final section = _sectionAt(y);
    final before = _drag.value?.section;
    // A held mouse sends no hover, so the swell follows the drag instead.
    batch(() {
      _drag.value = (y: y, section: section);
      if (!_touch) _hover.value = y;
    });
    if (section == before) return;
    if (before != null) unawaited(HapticFeedback.selectionClick());
    widget.onJump(section);
  }

  void _release() => _drag.value = null;

  void _step(int by) {
    final next = (widget.current.value + by).clamp(0, widget.labels.length - 1);
    widget.onJump(next);
  }

  KeyEventResult _key(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    switch (event.logicalKey) {
      case LogicalKeyboardKey.arrowDown:
        _step(1);
      case LogicalKeyboardKey.arrowUp:
        _step(-1);
      case LogicalKeyboardKey.home:
        widget.onJump(0);
      case LogicalKeyboardKey.end:
        widget.onJump(widget.labels.length - 1);
      default:
        return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  @override
  Widget build(BuildContext context) {
    final still = MediaQuery.disableAnimationsOf(context);
    final motion = still ? Duration.zero : NfMotion.fast;
    return LayoutBuilder(
      builder: (context, constraints) {
        final width = constraints.maxWidth;
        final height = constraints.maxHeight;
        _extent = width >= 32 ? 18 : 16;
        final slots = _laid = _slots(
          widget.labels,
          math.max(3, (height / _extent).floor()),
        );
        final column = slots.length * _extent;
        _top = math.max(0, (height - column) / 2);
        return SignalBuilder(
          builder: (context) {
            final current = widget.current.value;
            final drag = _drag.value;
            final hover = _hover.value;
            final awake = drag != null || hover != null || _focused.value;
            final lit = drag?.section ?? current;
            final first = current == 0;
            final last = current == widget.labels.length - 1;
            return Semantics(
              label: 'Jump to section',
              value: widget.labels[current],
              increasedValue: last ? null : widget.labels[current + 1],
              decreasedValue: first ? null : widget.labels[current - 1],
              onIncrease: last ? null : () => _step(1),
              onDecrease: first ? null : () => _step(-1),
              child: ExcludeSemantics(
                child: Stack(
                  clipBehavior: Clip.none,
                  children: [
                    Positioned(
                      left: 0,
                      right: 0,
                      top: _top,
                      height: column,
                      child: Focus(
                        onKeyEvent: _key,
                        onFocusChange: (focused) => _focused.value = focused,
                        child: MouseRegion(
                          onHover: (event) =>
                              _hover.value = event.localPosition.dy + _top,
                          onExit: (_) => _hover.value = null,
                          child: GestureDetector(
                            behavior: HitTestBehavior.opaque,
                            onVerticalDragDown: (details) =>
                                _press(details.localPosition.dy + _top),
                            onVerticalDragUpdate: (details) =>
                                _press(details.localPosition.dy + _top),
                            onVerticalDragEnd: (_) => _release(),
                            onVerticalDragCancel: _release,
                            // Inside the detector, so it hears the press
                            // before the detector acts on it.
                            child: Listener(
                              behavior: HitTestBehavior.opaque,
                              onPointerDown: (event) => _touch =
                                  event.kind == PointerDeviceKind.touch,
                              child: DecoratedBox(
                                decoration: BoxDecoration(
                                  borderRadius: BorderRadius.circular(
                                    NfRadii.s,
                                  ),
                                  border: Border.all(
                                    color: _focused.value
                                        ? NfColors.focus
                                        : Colors.transparent,
                                  ),
                                ),
                                child: Column(
                                  children: [
                                    for (final (index, slot) in slots.indexed)
                                      _place(
                                        slot,
                                        lit: slot.from <= lit && lit <= slot.to,
                                        awake: awake,
                                        scale: _magnify(index, hover),
                                        motion: motion,
                                      ),
                                  ],
                                ),
                              ),
                            ),
                          ),
                        ),
                      ),
                    ),
                    if (drag != null)
                      Positioned(
                        right: width + (_touch ? 52 : 10),
                        top: drag.y.clamp(_top, _top + column) - 22,
                        child: _Bubble(
                          label: widget.labels[drag.section],
                          motion: motion,
                        ),
                      ),
                  ],
                ),
              ),
            );
          },
        );
      },
    );
  }

  /// Under a mouse, labels swell toward the pointer, as a dock's do.
  double _magnify(int index, double? hover) {
    if (hover == null) return 1;
    final centre = _top + (index + 0.5) * _extent;
    final near = 1 - (centre - hover).abs() / (_extent * 3);
    return 1 + 0.6 * near.clamp(0.0, 1.0);
  }

  Widget _place(
    _Slot slot, {
    required bool lit,
    required bool awake,
    required double scale,
    required Duration motion,
  }) {
    final color = lit
        ? NfColors.accent
        : awake
        ? NfColors.text2
        : NfColors.text3;
    final label = slot.label;
    return SizedBox(
      height: _extent,
      child: Center(
        child: AnimatedScale(
          scale: scale,
          duration: motion,
          curve: NfMotion.easeOut,
          child: label == null
              ? AnimatedContainer(
                  duration: motion,
                  width: 4,
                  height: 4,
                  decoration: BoxDecoration(
                    color: color,
                    shape: BoxShape.circle,
                  ),
                )
              : AnimatedDefaultTextStyle(
                  duration: motion,
                  style: _labelStyle.copyWith(
                    color: color,
                    fontVariations: [FontVariation('wght', lit ? 800 : 650)],
                  ),
                  child: Text(label, maxLines: 1, softWrap: false),
                ),
        ),
      ),
    );
  }
}

/// The section under the press, beside it where a thumb doesn't cover it.
class _Bubble extends StatelessWidget {
  const _Bubble({required this.label, required this.motion});

  final String label;
  final Duration motion;

  @override
  Widget build(BuildContext context) => TweenAnimationBuilder<double>(
    tween: Tween(begin: 0.6, end: 1),
    duration: motion == Duration.zero ? Duration.zero : NfMotion.base,
    curve: NfMotion.spring,
    builder: (context, t, child) => Transform.scale(
      scale: t,
      alignment: Alignment.centerRight,
      child: Opacity(opacity: ((t - 0.6) / 0.4).clamp(0.0, 1.0), child: child),
    ),
    child: Container(
      height: 44,
      constraints: const BoxConstraints(minWidth: 44),
      padding: const EdgeInsets.symmetric(horizontal: 14),
      alignment: Alignment.center,
      decoration: BoxDecoration(
        color: NfColors.bgRaised,
        borderRadius: BorderRadius.circular(NfRadii.pill),
        border: Border.all(color: NfColors.lineStrong),
      ),
      child: Text(label, style: nfText(20, weight: 700, letterSpacing: -0.4)),
    ),
  );
}
