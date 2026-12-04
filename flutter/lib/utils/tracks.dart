// SPDX-License-Identifier: AGPL-3.0-only
//
// Which audio and subtitle tracks to start a title on: the viewer's preferred
// languages from their playback preferences, then this device's languages for
// audio, else what the file marks default.

import 'dart:ui' show PlatformDispatcher;

import '../models/media_probe.dart';
import 'format.dart';

/// The `playback` preference, as Account → Profile writes it.
class PlaybackPrefs {
  const PlaybackPrefs({
    this.audioLanguages = const [],
    this.subtitlesOn = false,
    this.subtitleLanguages = const [],
  });

  factory PlaybackPrefs.fromJson(Object? value) {
    if (value is! Map) return const PlaybackPrefs();
    final audio = value['audio'];
    final subtitles = value['subtitles'];
    return PlaybackPrefs(
      audioLanguages: audio is Map
          ? List<String>.from(audio['languages'] as List? ?? const [])
          : const [],
      subtitlesOn: subtitles is Map && subtitles['enabled'] == true,
      subtitleLanguages: subtitles is Map
          ? List<String>.from(subtitles['languages'] as List? ?? const [])
          : const [],
    );
  }

  final List<String> audioLanguages;
  final bool subtitlesOn;
  final List<String> subtitleLanguages;

  Map<String, dynamic> toJson() => {
    'audio': {'languages': audioLanguages},
    'subtitles': {'enabled': subtitlesOn, 'languages': subtitleLanguages},
  };
}

/// A subtitle track, reduced to what choosing one needs.
class SubtitleChoice {
  const SubtitleChoice({
    required this.index,
    required this.codec,
    this.language,
    this.title,
    this.isDefault = false,
    this.forced = false,
    this.streamIndex,
    this.external = false,
  });

  /// Position in the file's `subtitleTracks`, which `burnSubtitle` takes.
  final int index;
  final String codec;
  final String? language;
  final String? title;
  final bool isDefault;
  final bool forced;

  /// Position among the container's subtitle streams, for muxed tracks.
  final int? streamIndex;
  final bool external;

  /// Image subtitles have no text to send.
  bool get isImage =>
      RegExp(r'pgs|dvd|dvb|vobsub|xsub', caseSensitive: false).hasMatch(codec);

  String get label => subtitleLabel(language, title, index);
}

/// A subtitle track's name in every picker: its language, then its own title
/// ("French · VFF", "English · SDH"), since several tracks often share a
/// language.
String subtitleLabel(String? language, String? title, int index) {
  final name = languageName(language);
  final own = title?.trim() ?? '';
  final parts = [
    if (name.isNotEmpty) name,
    if (own.isNotEmpty && own.toLowerCase() != name.toLowerCase()) own,
  ];
  return parts.isEmpty ? 'Track ${index + 1}' : parts.join(' · ');
}

/// This device's languages, most preferred first: what audio tries after the
/// viewer's own.
List<String> deviceLanguages() => [
  for (final locale in PlatformDispatcher.instance.locales) locale.languageCode,
];

// A device says "en-US" where a file says "eng": the region never decides the track.
String _base(String code) => languageCode(code.split(RegExp('[-_]')).first);

bool _speaks(String? trackLanguage, String language) =>
    trackLanguage != null && _base(trackLanguage) == _base(language);

/// Index of the audio stream to start on: the viewer's languages, then
/// [device]'s (this device's unless given); null without any to choose from.
int? preferredAudio(
  List<AudioProbe> streams,
  PlaybackPrefs prefs, {
  List<String>? device,
}) {
  if (streams.isEmpty) return null;
  for (final language in [
    ...prefs.audioLanguages,
    ...(device ?? deviceLanguages()),
  ]) {
    final matching = streams.where((s) => _speaks(s.language, language));
    if (matching.isNotEmpty) {
      return matching
          .firstWhere((s) => s.isDefault, orElse: () => matching.first)
          .index;
    }
  }
  return streams
      .firstWhere((s) => s.isDefault, orElse: () => streams.first)
      .index;
}

/// Index of the subtitle track to start on; null for none.
int? preferredSubtitle(List<SubtitleChoice> tracks, PlaybackPrefs prefs) {
  if (tracks.isEmpty || !prefs.subtitlesOn) return null;
  for (final language in prefs.subtitleLanguages) {
    for (final track in tracks) {
      if (_speaks(track.language, language) && !track.forced) {
        return track.index;
      }
    }
  }
  if (prefs.subtitleLanguages.isNotEmpty) return null;
  for (final track in tracks) {
    if (track.isDefault && !track.forced) return track.index;
  }
  return null;
}
