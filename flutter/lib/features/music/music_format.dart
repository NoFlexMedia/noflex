// SPDX-License-Identifier: AGPL-3.0-only
//
// How a track's format reads: the album page's badge (`FLAC 24/96`,
// `MP3 320`) and Now playing's output line (`Opus 160 · from FLAC`,
// `FLAC 24/96 · bit-perfect`, `Sweet fade`, `−4.2 dB`).

import 'dart:math' as math;

/// A codec as people name it.
String codecLabel(String codec) => switch (codec.toLowerCase()) {
  'flac' => 'FLAC',
  'alac' => 'ALAC',
  'opus' => 'Opus',
  'vorbis' => 'Vorbis',
  'mp3' => 'MP3',
  'aac' => 'AAC',
  'ac3' => 'AC-3',
  'eac3' => 'E-AC-3',
  'truehd' => 'TrueHD',
  'dts' => 'DTS',
  final other when other.startsWith('pcm') => 'PCM',
  final other => other.toUpperCase(),
};

bool _lossless(String codec) =>
    const {'flac', 'alac', 'pcm', 'truehd'}.contains(codec.toLowerCase()) ||
    codec.toLowerCase().startsWith('pcm');

/// `24/96` for lossless audio past CD's 16/44.1, `96` where only the rate
/// is known; null for CD quality, which needs no words.
String? _resolution(int? bitDepth, int? sampleRate) {
  if (sampleRate == null || sampleRate <= 0) return null;
  final khz = sampleRate % 1000 == 0
      ? '${sampleRate ~/ 1000}'
      : (sampleRate / 1000).toStringAsFixed(1);
  final hiRes = (bitDepth ?? 16) > 16 || sampleRate > 48000;
  if (!hiRes) return null;
  return bitDepth == null ? khz : '$bitDepth/$khz';
}

/// A format as one badge: `FLAC 24/96`, `FLAC` (CD quality), `MP3 320`.
String formatBadge({
  required String codec,
  int? sampleRate,
  int? bitDepth,
  int? bitrateBps,
}) {
  final name = codecLabel(codec);
  if (_lossless(codec)) {
    final resolution = _resolution(bitDepth, sampleRate);
    return resolution == null ? name : '$name $resolution';
  }
  if (bitrateBps == null || bitrateBps <= 0) return name;
  return '$name ${(bitrateBps / 1000).round()}';
}

/// A file's badge from the server's probe of it, or null when it says too
/// little.
String? badgeFromProbe(Object? probe) {
  if (probe is! Map) return null;
  final audio = probe['audio'];
  final stream = audio is List && audio.isNotEmpty && audio.first is Map
      ? (audio.first as Map)
      : null;
  if (stream == null) return null;
  final codec = stream['codec'] ?? stream['codec_name'];
  if (codec is! String || codec.isEmpty) return null;
  int? number(Object? value) => switch (value) {
    final num n => n.toInt(),
    final String s => int.tryParse(s),
    _ => null,
  };
  return formatBadge(
    codec: codec,
    sampleRate: number(stream['sample_rate']),
    bitDepth: number(stream['bit_depth'] ?? stream['bits_per_raw_sample']),
    bitrateBps: number(stream['bit_rate'] ?? probe['bit_rate']),
  );
}

/// What Now playing says is really playing, in the order DESIGN.md lists.
String outputLine({
  required String codec,
  required bool transcoded,
  String? sourceCodec,
  int? sampleRate,
  int? bitDepth,
  int? bitrateBps,
  bool bitPerfect = false,
  bool fading = false,
  double? gainDb,
  String? device,
}) {
  final parts = <String>[
    formatBadge(
      codec: codec,
      sampleRate: sampleRate,
      bitDepth: bitDepth,
      bitrateBps: bitrateBps,
    ),
    if (transcoded && sourceCodec != null && sourceCodec.isNotEmpty)
      'from ${codecLabel(sourceCodec)}',
    if (bitPerfect) 'bit-perfect',
    if (fading) 'Sweet fade',
    if (gainDb != null && gainDb.abs() >= 0.05) gainLabel(gainDb),
    ?device,
  ];
  return parts.join(' · ');
}

/// A gain with a real minus sign: `−4.2 dB`, `+1.5 dB`.
String gainLabel(double db) {
  final rounded = (db * 10).round() / 10;
  final magnitude = math.max(rounded.abs(), 0).toStringAsFixed(1);
  return '${rounded < 0 ? '−' : '+'}$magnitude dB';
}
