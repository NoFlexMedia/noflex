// SPDX-License-Identifier: AGPL-3.0-only
//
// "Ends at 9:33 PM": when what's left of a title finishes if it's played from
// now. The end moves with the clock while nothing plays, so it's redrawn as
// time passes, not only when the position does.

import 'dart:async';

import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../utils/format.dart';

/// Builds with the time now, and again every [every] while it's shown.
class ClockBuilder extends StatefulWidget {
  const ClockBuilder({
    super.key,
    required this.builder,
    this.every = const Duration(seconds: 15),
  });

  final Widget Function(BuildContext context, DateTime now) builder;
  final Duration every;

  @override
  State<ClockBuilder> createState() => _ClockBuilderState();
}

class _ClockBuilderState extends State<ClockBuilder> {
  final _tick = signal(0);
  late final Timer _timer;

  @override
  void initState() {
    super.initState();
    _timer = Timer.periodic(widget.every, (_) => _tick.value++);
  }

  @override
  void dispose() {
    _timer.cancel();
    super.dispose();
  }

  // The time is read at each build rather than kept from the last tick, so a
  // build for a new position isn't up to a tick behind the clock.
  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      _tick.value;
      return widget.builder(context, DateTime.now());
    },
  );
}

/// [endsAt] for [remainingMs] played from now at [rate], in the device's
/// 12- or 24-hour clock. Draws nothing when nothing is left.
class EndsAtText extends StatelessWidget {
  const EndsAtText({
    super.key,
    required this.remainingMs,
    this.rate = 1,
    this.style,
  });

  final int? remainingMs;
  final double rate;
  final TextStyle? style;

  @override
  Widget build(BuildContext context) {
    final use24Hour = MediaQuery.alwaysUse24HourFormatOf(context);
    return ClockBuilder(
      builder: (context, now) {
        final text = endsAt(remainingMs, now, rate: rate, use24Hour: use24Hour);
        return text.isEmpty
            ? const SizedBox.shrink()
            : Text(
                text,
                style: style,
                maxLines: 1,
                softWrap: false,
                overflow: TextOverflow.ellipsis,
              );
      },
    );
  }
}
