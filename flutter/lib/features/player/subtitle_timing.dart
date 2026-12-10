// SPDX-License-Identifier: AGPL-3.0-only
//
// How far a subtitle track is shifted and how the timing row reads it: a port
// of lib/ts/player.ts's subtitle timing. Both are tested against
// lib/subtitle-timing-cases.json, so change a rule in the fixture and both.

/// How far one press of Earlier or Later shifts a subtitle track.
const subtitleStepMs = 100;

/// The furthest a subtitle track can be shifted either way, as the server
/// allows.
const subtitleShiftLimitMs = 600000;

/// [ms] held within the server's limit and on the step's grid.
int clampSubtitleShift(num ms) {
  // JavaScript's Math.round (halves go up), so both ports agree on a tie.
  final stepped = (ms / subtitleStepMs + 0.5).floor() * subtitleStepMs;
  return stepped.clamp(-subtitleShiftLimitMs, subtitleShiftLimitMs);
}

/// A subtitle shift as the timing row reads it: later is positive.
String subtitleTiming(num ms) {
  final shift = clampSubtitleShift(ms);
  if (shift == 0) return 'In sync';
  final tenths = shift.abs() ~/ 100;
  final minutes = tenths ~/ 600;
  final seconds = ((tenths % 600) / 10).toStringAsFixed(1);
  final amount = minutes > 0
      ? '$minutes:${seconds.padLeft(4, '0')}'
      : '$seconds s';
  return '$amount ${shift > 0 ? 'later' : 'earlier'}';
}
