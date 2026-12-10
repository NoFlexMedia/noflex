// SPDX-License-Identifier: AGPL-3.0-only
//
// Which audio and subtitle tracks to start a title on: the viewer's preferred
// languages from their playback preferences, then this device's languages for
// audio, else what the file marks default.

import 'dart:ui' show PlatformDispatcher;

import 'package:flutter/foundation.dart' show listEquals;

import '../features/player/segments.dart';
import '../graphql/queries/fragments/__generated__/playback_preferences_fields.data.gql.dart';
import '../models/media_probe.dart';
import 'format.dart';

/// The viewer's `playbackPreferences`, which follow them to every client.
class PlaybackPrefs {
  const PlaybackPrefs({
    this.quality = StreamingQuality.auto,
    this.autoplayNext = true,
    this.audioLanguages = const [],
    this.subtitlesOn = false,
    this.subtitleLanguages = const [],
    this.skip = defaultSkip,
    this.audiobookSpeed = 1,
    this.dialogueBoost = false,
  });

  factory PlaybackPrefs.fromFields(GPlaybackPreferencesFields fields) =>
      PlaybackPrefs(
        quality: StreamingQuality.of(fields.quality.name),
        autoplayNext: fields.autoplayNext,
        audioLanguages: fields.audioLanguages.toList(),
        subtitlesOn: fields.subtitles,
        subtitleLanguages: fields.subtitleLanguages.toList(),
        skip: SegmentSkip(
          recap: fields.skip.recap,
          intro: fields.skip.intro,
          credits: fields.skip.credits,
          preview: fields.skip.preview,
        ),
        audiobookSpeed: fields.audiobookSpeed,
        dialogueBoost: fields.dialogueBoost,
      );

  /// Where a device that hasn't picked a quality starts, or the ceiling the
  /// server holds.
  final StreamingQuality quality;

  /// Count down into the next episode or track when one ends.
  final bool autoplayNext;
  final List<String> audioLanguages;
  final bool subtitlesOn;
  final List<String> subtitleLanguages;

  /// What the player does as a recap, intro, credits or preview starts.
  final SegmentSkip skip;

  /// Where a book starts until the viewer sets its own speed.
  final double audiobookSpeed;

  /// Lift speech above music and effects, on this device where it can shape
  /// sound and on the server where it can't.
  final bool dialogueBoost;

  PlaybackPrefs withDialogueBoost(bool on) => PlaybackPrefs(
    quality: quality,
    autoplayNext: autoplayNext,
    audioLanguages: audioLanguages,
    subtitlesOn: subtitlesOn,
    subtitleLanguages: subtitleLanguages,
    skip: skip,
    audiobookSpeed: audiobookSpeed,
    dialogueBoost: on,
  );

  // By value, so a refetch that changed nothing doesn't reseed a form.
  @override
  bool operator ==(Object other) =>
      other is PlaybackPrefs &&
      other.quality == quality &&
      other.autoplayNext == autoplayNext &&
      other.subtitlesOn == subtitlesOn &&
      other.skip == skip &&
      other.audiobookSpeed == audiobookSpeed &&
      other.dialogueBoost == dialogueBoost &&
      listEquals(other.audioLanguages, audioLanguages) &&
      listEquals(other.subtitleLanguages, subtitleLanguages);

  @override
  int get hashCode => Object.hash(
    quality,
    autoplayNext,
    subtitlesOn,
    skip,
    audiobookSpeed,
    dialogueBoost,
    Object.hashAll(audioLanguages),
    Object.hashAll(subtitleLanguages),
  );
}

/// `playbackPreferences.quality`: how streams start, or the tallest picture
/// the server sends. `startingChoice` reads it.
enum StreamingQuality {
  auto('AUTO', 'Automatic', 'Best for the connection'),
  original('ORIGINAL', 'Original', 'Full quality until you pick another'),
  upTo2160p('UP_TO_2160P', 'Up to 4K', null),
  upTo1080p('UP_TO_1080P', 'Up to 1080p', null),
  upTo720p('UP_TO_720P', 'Up to 720p', null),
  upTo480p('UP_TO_480P', 'Up to 480p', 'Data saver');

  const StreamingQuality(this.wire, this.label, this.detail);

  /// The schema's name for it.
  final String wire;
  final String label;
  final String? detail;

  static StreamingQuality of(String wire) => values.firstWhere(
    (quality) => quality.wire == wire,
    orElse: () => StreamingQuality.auto,
  );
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
