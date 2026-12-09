// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:math' as math;

import 'package:intl/intl.dart';

String titleCase(String value) => value
    .toLowerCase()
    .replaceAll('_', ' ')
    .replaceAllMapped(RegExp(r'\b\w'), (m) => m[0]!.toUpperCase());

String runtime(int? milliseconds) {
  if (milliseconds == null || milliseconds == 0) return '';
  final minutes = (milliseconds / 60000).round();
  return minutes >= 60 ? '${minutes ~/ 60}h ${minutes % 60}m' : '${minutes}m';
}

String formatDate(DateTime? value, {bool time = false}) {
  if (value == null) return '—';
  final local = value.toLocal();
  return time
      ? DateFormat.yMMMd().add_jm().format(local)
      : DateFormat.yMMMd().format(local);
}

String monthYear(DateTime value) => DateFormat.yMMMM().format(value.toLocal());

/// An ISO 8601 date only as precise as it's known (`1970`, `1970-03`,
/// `1970-03-14`), as providers know a person's. Null for anything else.
String? partialDate(String? value) {
  final match = RegExp(r'^(\d{4})(?:-(\d{2})(?:-(\d{2}))?)?$')
      .firstMatch(value ?? '');
  if (match == null) return null;
  final year = int.parse(match[1]!);
  final month = match[2];
  if (month == null) return '$year';
  final day = match[3];
  final date = DateTime(year, int.parse(month), int.parse(day ?? '1'));
  return day == null
      ? DateFormat.yMMMM().format(date)
      : DateFormat.yMMMd().format(date);
}

/// How long ago, for sessions and history.
String ago(DateTime value, {DateTime? now}) {
  final delta = (now ?? DateTime.now()).difference(value);
  if (delta.inMinutes < 1) return 'just now';
  if (delta.inHours < 1) return '${delta.inMinutes}m ago';
  if (delta.inDays < 1) return '${delta.inHours}h ago';
  if (delta.inDays < 30) return '${delta.inDays}d ago';
  return formatDate(value);
}

String bytes(int? value) {
  if (value == null || value <= 0) return '—';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  final power = math.min(
    (math.log(value) / math.log(1024)).floor(),
    units.length - 1,
  );
  final scaled = value / math.pow(1024, power);
  return '${scaled.toStringAsFixed(power > 2 ? 1 : 0)} ${units[power]}';
}

/// A count at a glance: 1,234,567 is "1.2M".
String compactCount(int value) => NumberFormat.compact().format(value);

/// Player-style clock: "4:05", "1:02:03".
String timecode(int milliseconds) {
  final total = math.max(0, milliseconds ~/ 1000);
  final hours = total ~/ 3600;
  final minutes = (total ~/ 60) % 60;
  final seconds = (total % 60).toString().padLeft(2, '0');
  return hours > 0
      ? '$hours:${minutes.toString().padLeft(2, '0')}:$seconds'
      : '$minutes:$seconds';
}

/// A time of day as the viewer's clock reads it: "9:33 PM", or "21:33" with
/// [use24Hour] (`MediaQuery.alwaysUse24HourFormatOf`). Ports `clockTime` in
/// `lib/ts/format.ts`.
String clockTime(DateTime at, {bool use24Hour = false}) =>
    (use24Hour ? DateFormat.Hm() : DateFormat.jm()).format(at.toLocal());

/// When something ends with [remainingMs] of it left, played from [now] at
/// [rate]: "Ends at 9:33 PM". Empty when there's nothing left to play. Ports
/// `endsAt` in `lib/ts/format.ts`.
String endsAt(
  int? remainingMs,
  DateTime now, {
  double rate = 1,
  bool use24Hour = false,
}) {
  if (remainingMs == null || remainingMs <= 0) return '';
  final playing = Duration(
    milliseconds: (remainingMs / (rate > 0 ? rate : 1)).round(),
  );
  return 'Ends at ${clockTime(now.add(playing), use24Hour: use24Hour)}';
}

const _codecNames = {
  'h264': 'H.264',
  'h265': 'HEVC',
  'hevc': 'HEVC',
  'av1': 'AV1',
  'vp9': 'VP9',
  'vp8': 'VP8',
  'mpeg1': 'MPEG-1',
  'mpeg1video': 'MPEG-1',
  'mpeg2': 'MPEG-2',
  'mpeg2video': 'MPEG-2',
  'mpeg4': 'MPEG-4',
  'msmpeg4': 'MS MPEG-4',
  'wmv': 'WMV',
  'vc1': 'VC-1',
  'h263': 'H.263',
  'vvc': 'VVC',
  'prores': 'ProRes',
  'dnxhd': 'DNxHD',
  'mjpeg': 'Motion JPEG',
  'real_video': 'RealVideo',
  'theora': 'Theora',
  'other': 'Other',
};

/// A codec enum or ffprobe name as viewers know it: `H265` → "HEVC".
String codecName(String? code) {
  final name = (code ?? '').toLowerCase();
  return _codecNames[name] ?? name.toUpperCase();
}

const _audioNames = {
  'aac': 'AAC',
  'ac3': 'AC-3',
  'eac3': 'E-AC-3',
  'truehd': 'TrueHD',
  'dts': 'DTS',
  'flac': 'FLAC',
  'opus': 'Opus',
  'vorbis': 'Vorbis',
  'mp3': 'MP3',
  'pcm_s16le': 'PCM',
  'pcm_s24le': 'PCM',
};
const _channelNames = {1: 'Mono', 2: 'Stereo', 6: '5.1', 8: '7.1'};

/// A channel layout as people say it ("5.1", "Stereo"); empty when unknown.
String channelsName(int? channels) =>
    _channelNames[channels] ??
    (channels != null && channels > 0 ? '$channels ch' : '');

String audioFormatName(String codec, int? channels) {
  final lower = codec.toLowerCase();
  return [
    _audioNames[lower] ?? lower.toUpperCase(),
    _channelNames[channels] ??
        (channels != null && channels > 0 ? '$channels ch' : ''),
  ].where((part) => part.isNotEmpty).join(' ');
}

const _frames = [
  ('360p', 640, 360),
  ('480p', 854, 480),
  ('576p', 1024, 576),
  ('720p', 1280, 720),
  ('1080p', 1920, 1080),
  ('1440p', 2560, 1440),
  ('4K', 3840, 2160),
  ('8K', 7680, 4320),
];

/// The 16:9 frame a picture fits, as the server names its steps and as a
/// picture cropped from that frame is called: 3840×1600 scope is 4K, 1280×544
/// is 720p, not 1440p and 544p by height.
String? frameLabel(int? width, int? height) {
  if (width == null || height == null || width == 0 || height == 0) {
    return null;
  }
  for (final (label, w, h) in _frames) {
    if (width * 20 <= w * 21 && height * 20 <= h * 21) return label;
  }
  return '8K';
}

/// A level in the server's (ffprobe's) units: H.264 ×10, HEVC ×30, AV1 `seq_level_idx`.
String? levelName(String? codec, num? level) {
  if (level == null || level <= 0) return null;
  final name = (codec ?? '').toLowerCase();
  if (name == 'h264') return 'L${level / 10}';
  if (name == 'h265' || name == 'hevc') return 'L${(level / 3).round() / 10}';
  return 'L$level';
}

/// A profile as usually written: `HEVC_MAIN10` → "Main 10".
String profileName(String? profile) {
  if (profile == null || profile.isEmpty) return '';
  final spaced = profile
      .replaceFirst(RegExp(r'^(H264|HEVC|AV1|VP9)_', caseSensitive: false), '')
      .replaceAllMapped(RegExp(r'(\D)(\d+)$'), (m) => '${m[1]} ${m[2]}')
      .replaceAll('_', ' ')
      .toLowerCase();
  return spaced.isEmpty
      ? ''
      : '${spaced[0].toUpperCase()}${spaced.substring(1)}';
}

const _iso6392 = {
  'eng': 'en',
  'spa': 'es',
  'fre': 'fr',
  'fra': 'fr',
  'ger': 'de',
  'deu': 'de',
  'ita': 'it',
  'jpn': 'ja',
  'kor': 'ko',
  'chi': 'zh',
  'zho': 'zh',
  'por': 'pt',
  'rus': 'ru',
  'dut': 'nl',
  'nld': 'nl',
  'swe': 'sv',
  'nor': 'no',
  'dan': 'da',
  'fin': 'fi',
  'pol': 'pl',
  'tur': 'tr',
  'ara': 'ar',
  'hin': 'hi',
};
const _languages = {
  'en': 'English',
  'es': 'Spanish',
  'fr': 'French',
  'de': 'German',
  'it': 'Italian',
  'ja': 'Japanese',
  'ko': 'Korean',
  'zh': 'Chinese',
  'pt': 'Portuguese',
  'ru': 'Russian',
  'nl': 'Dutch',
  'sv': 'Swedish',
  'no': 'Norwegian',
  'da': 'Danish',
  'fi': 'Finnish',
  'pl': 'Polish',
  'tr': 'Turkish',
  'ar': 'Arabic',
  'hi': 'Hindi',
};

/// A language tag in the one spelling used to compare them: `eng` and `EN` → `en`.
String languageCode(String code) {
  final lower = code.trim().toLowerCase();
  return _iso6392[lower] ?? lower;
}

String languageName(String? code) {
  if (code == null || code.isEmpty) return '';
  return _languages[languageCode(code)] ?? code.toUpperCase();
}

/// Names as a sentence lists them: `A`, `A or B`, `A, B or C`; [last] joins
/// the final two.
String listPhrase(List<String> names, {String last = 'or'}) => names.length < 2
    ? names.join()
    : '${names.sublist(0, names.length - 1).join(', ')} $last ${names.last}';
