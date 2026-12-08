// SPDX-License-Identifier: AGPL-3.0-only
//
// The timeline's whole length as a strip: years marked where they start, and
// a press or drag jumps there, naming the month under the finger.

import 'package:material_ui/material_ui.dart';
import 'package:intl/intl.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../theme.dart';
import 'timeline_layout.dart';

const scrubberWidth = 28.0;

class TimelineScrubber extends StatefulWidget {
  const TimelineScrubber({
    super.key,
    required this.layout,
    required this.offset,
    required this.headerExtent,
    required this.onJump,
  });

  final TimelineLayout layout;

  /// How far the list has scrolled, header included.
  final ReadonlySignal<double> offset;
  final double headerExtent;
  final void Function(double top) onJump;

  @override
  State<TimelineScrubber> createState() => _TimelineScrubberState();
}

class _TimelineScrubberState extends State<TimelineScrubber> {
  /// Where the finger is down the strip, while it's down.
  final _dragAt = signal<double?>(null);

  double _topAt(double y, double height) =>
      (y / height).clamp(0.0, 1.0) * widget.layout.height;

  void _move(double y, double height) {
    _dragAt.value = y.clamp(0.0, height);
    widget.onJump(_topAt(y, height));
  }

  @override
  Widget build(BuildContext context) => LayoutBuilder(
    builder: (context, constraints) {
      final height = constraints.maxHeight;
      final layout = widget.layout;
      final total = layout.height <= 0 ? 1.0 : layout.height;
      final years = <(String, double)>[];
      var lastY = double.negativeInfinity;
      for (final MapEntry(:key, :value) in layout.starts.entries) {
        final year = key.substring(0, 4);
        if (years.isNotEmpty && years.last.$1 == year) continue;
        final y = (value / total * height).clamp(8.0, height - 8);
        // Years crowd on a long timeline: keep the ones there's room to read.
        if (y - lastY < 18) continue;
        years.add((year, y));
        lastY = y;
      }
      return GestureDetector(
        behavior: HitTestBehavior.translucent,
        onVerticalDragStart: (details) =>
            _move(details.localPosition.dy, height),
        onVerticalDragUpdate: (details) =>
            _move(details.localPosition.dy, height),
        onVerticalDragEnd: (_) => _dragAt.value = null,
        onVerticalDragCancel: () => _dragAt.value = null,
        onTapDown: (details) => _move(details.localPosition.dy, height),
        onTapUp: (_) => _dragAt.value = null,
        child: SignalBuilder(
          builder: (context) {
            final drag = _dragAt.value;
            final scrolled = (widget.offset.value - widget.headerExtent).clamp(
              0.0,
              total,
            );
            final cursor = scrolled / total * height;
            final month = drag == null
                ? null
                : monthAt(layout, _topAt(drag, height));
            return Stack(
              clipBehavior: Clip.none,
              children: [
                for (final (year, y) in years)
                  Positioned(
                    right: 4,
                    top: y - 7,
                    child: Text(
                      year,
                      style: nfText(
                        10,
                        weight: 650,
                        color: drag != null ? NfColors.text2 : NfColors.text3,
                      ),
                    ),
                  ),
                Positioned(
                  right: 0,
                  top: cursor - 1,
                  child: Container(
                    width: drag != null ? scrubberWidth : 6,
                    height: 2,
                    decoration: BoxDecoration(
                      color: NfColors.accent,
                      borderRadius: BorderRadius.circular(2),
                    ),
                  ),
                ),
                if (drag != null && month != null)
                  Positioned(
                    right: scrubberWidth + 10,
                    top: drag - 16,
                    child: Container(
                      padding: const EdgeInsets.symmetric(
                        horizontal: 12,
                        vertical: 7,
                      ),
                      decoration: BoxDecoration(
                        color: NfColors.bgRaised,
                        borderRadius: BorderRadius.circular(NfRadii.pill),
                        border: Border.all(color: NfColors.lineStrong),
                      ),
                      child: Text(
                        DateFormat('MMMM y')
                            .format(DateTime.parse('$month-15')),
                        style: nfText(13, weight: 600),
                      ),
                    ),
                  ),
              ],
            );
          },
        ),
      );
    },
  );
}
