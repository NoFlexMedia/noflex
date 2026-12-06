// SPDX-License-Identifier: AGPL-3.0-only
//
// A run of skips by the viewer's step, totalled for the bubble the scrubber's
// playhead grows into. The web, TV and Cast clients count the same way.

import '../../utils/format.dart';

int _wallClock() => DateTime.now().millisecondsSinceEpoch;

class SeekRun {
  SeekRun({this.now = _wallClock});

  /// How long the run waits for another skip before it ends.
  static const hold = Duration(milliseconds: 1200);

  final int Function() now;

  int _total = 0;
  int? _lastAt;

  /// Adds a skip of [seconds] (negative is back) and gives the run's total.
  /// It counts what was pressed, not where the seek landed, so a skip that
  /// clamps at either end still moves the total.
  int add(int seconds) {
    final at = now();
    final last = _lastAt;
    if (last == null || at - last >= hold.inMilliseconds) _total = 0;
    _total += seconds;
    _lastAt = at;
    return _total;
  }

  /// Ends the run, so the next skip starts again from its own step.
  void end() {
    _total = 0;
    _lastAt = null;
  }
}

/// A run's total as the bubble shows it: `0`, `+5`, `−10`, `+1:30`.
String seekRunLabel(int seconds) {
  if (seconds == 0) return '0';
  final sign = seconds > 0 ? '+' : '−';
  final size = seconds.abs();
  return size < 60 ? '$sign$size' : '$sign${timecode(size * 1000)}';
}
