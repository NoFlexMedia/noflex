// SPDX-License-Identifier: AGPL-3.0-only
//
// What libmpv's audio filters do to a track: loudness leveling, the
// equalizer and its preamp, and a sweet fade's ramps, written as one `af`
// chain per track. Every part is labelled so it can be changed live with
// `af-command`, which re-targets one filter without rebuilding the chain (a
// rebuild would drop what's in flight and gap the music).

import 'dart:math' as math;

/// How tracks are brought to one loudness.
enum LevelingMode {
  off,
  track,
  album,

  /// Album gain while an album plays in order, track gain otherwise.
  auto,
}

/// The ten bands' centres, an octave apart.
const eqBands = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];

/// How far a band or the preamp moves, either way.
const eqRangeDb = 12.0;

class EqPreset {
  const EqPreset(this.id, this.name, this.gains, {this.preampDb = 0});
  final String id;
  final String name;
  final List<double> gains;
  final double preampDb;
}

// Each preset's preamp leaves its largest boost room below full scale.
const eqPresets = [
  EqPreset('flat', 'Flat', [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
  EqPreset('bass', 'Bass boost', [
    6,
    5,
    4,
    2,
    0.5,
    0,
    0,
    0,
    0,
    0,
  ], preampDb: -6),
  EqPreset('treble', 'Treble boost', [
    0,
    0,
    0,
    0,
    0,
    0.5,
    2,
    4,
    5,
    6,
  ], preampDb: -6),
  EqPreset('vocal', 'Vocal', [-2, -2, -1, 1, 3, 4, 3, 1, 0, -1], preampDb: -4),
  EqPreset('loudness', 'Loudness', [
    5,
    4,
    2,
    0,
    -1,
    -1,
    0,
    2,
    4,
    5,
  ], preampDb: -5),
  EqPreset('acoustic', 'Acoustic', [
    3,
    3,
    2,
    1,
    1,
    1,
    2,
    2,
    2,
    1,
  ], preampDb: -3),
  EqPreset('electronic', 'Electronic', [
    4,
    3,
    1,
    0,
    -2,
    1,
    0,
    1,
    3,
    4,
  ], preampDb: -4),
  EqPreset('spoken', 'Spoken word', [
    -4,
    -3,
    -1,
    1,
    3,
    4,
    3,
    1,
    -1,
    -3,
  ], preampDb: -4),
];

/// The equalizer as the listener left it.
class EqSettings {
  const EqSettings({
    this.enabled = false,
    this.preampDb = 0,
    this.gains = const [0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    this.preset = 'flat',
  });

  factory EqSettings.fromJson(Map<String, Object?> json) {
    final gains = (json['gains'] as List?)?.whereType<num>().toList();
    return EqSettings(
      enabled: json['enabled'] == true,
      preampDb: _clampDb((json['preampDb'] as num?)?.toDouble() ?? 0),
      gains: gains == null || gains.length != eqBands.length
          ? const [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
          : [for (final gain in gains) _clampDb(gain.toDouble())],
      preset: json['preset'] as String? ?? 'custom',
    );
  }

  final bool enabled;
  final double preampDb;
  final List<double> gains;

  /// A preset's id, or `custom` once a band moves away from it.
  final String preset;

  Map<String, Object?> toJson() => {
    'enabled': enabled,
    'preampDb': preampDb,
    'gains': gains,
    'preset': preset,
  };

  /// Whether the chain would change the sound at all.
  bool get shapes =>
      enabled && (preampDb != 0 || gains.any((gain) => gain != 0));

  EqSettings withBand(int band, double db) => EqSettings(
    enabled: enabled,
    preampDb: preampDb,
    gains: [
      for (var i = 0; i < gains.length; i++)
        i == band ? _clampDb(db) : gains[i],
    ],
    preset: 'custom',
  );

  EqSettings withPreamp(double db) => EqSettings(
    enabled: enabled,
    preampDb: _clampDb(db),
    gains: gains,
    preset: preset,
  );

  EqSettings withEnabled(bool on) =>
      EqSettings(enabled: on, preampDb: preampDb, gains: gains, preset: preset);

  EqSettings withPreset(EqPreset chosen) => EqSettings(
    enabled: enabled,
    preampDb: chosen.preampDb,
    gains: chosen.gains,
    preset: chosen.id,
  );
}

double _clampDb(double db) =>
    (db.clamp(-eqRangeDb, eqRangeDb) * 10).roundToDouble() / 10;

/// A track's loudness: measured by the server where it has been, else from
/// the file's ReplayGain tags.
class TrackLoudness {
  const TrackLoudness({
    this.trackGainDb,
    this.albumGainDb,
    this.trackPeakDb,
    this.albumPeakDb,
    this.measured = false,
  });

  /// The server's measurement wins; tags fill in a track it hasn't reached.
  /// Tag peaks are linear amplitudes.
  factory TrackLoudness.of({
    double? measuredTrackGainDb,
    double? measuredAlbumGainDb,
    double? measuredTruePeakDb,
    double? measuredAlbumPeakDb,
    double? tagTrackGainDb,
    double? tagTrackPeak,
    double? tagAlbumGainDb,
    double? tagAlbumPeak,
  }) {
    if (measuredTrackGainDb != null) {
      return TrackLoudness(
        trackGainDb: measuredTrackGainDb,
        albumGainDb: measuredAlbumGainDb ?? tagAlbumGainDb,
        trackPeakDb: measuredTruePeakDb,
        albumPeakDb:
            measuredAlbumPeakDb ??
            _linearToDb(tagAlbumPeak) ??
            measuredTruePeakDb,
        measured: true,
      );
    }
    return TrackLoudness(
      trackGainDb: tagTrackGainDb,
      albumGainDb: tagAlbumGainDb,
      trackPeakDb: _linearToDb(tagTrackPeak),
      albumPeakDb: _linearToDb(tagAlbumPeak),
    );
  }

  final double? trackGainDb;
  final double? albumGainDb;
  final double? trackPeakDb;
  final double? albumPeakDb;
  final bool measured;
}

double? _linearToDb(double? amplitude) => amplitude == null || amplitude <= 0
    ? null
    : 20 * math.log(amplitude) / math.ln10;

/// Where the loudest sample may land after gain: a decibel under full scale,
/// so a lossy decode's overshoot and the device's converter don't clip.
const peakCeilingDb = -1.0;

/// The gain leveling applies to a track, in dB, or null for none.
///
/// Album gain keeps an album's quiet and loud songs as mastered; it falls
/// back to track gain for a track on no album or not yet measured as part of
/// one. The gain never lifts the track's true peak above [peakCeilingDb]; a
/// track whose peak is unknown is only ever turned down.
double? levelingGain(
  LevelingMode mode,
  TrackLoudness loudness, {
  required bool albumInOrder,
}) {
  final measure = _levelingMeasure(mode, loudness, albumInOrder);
  if (measure == null) return null;
  final (:gain, :peak) = measure;
  final ceiling = peak == null ? 0.0 : peakCeilingDb - peak;
  return math.min(gain, ceiling);
}

/// Where the track's true peak lands after [levelingGain]'s gain, dBTP;
/// null when leveling is off or the peak is unknown. A Cast receiver's
/// limiter reads it.
double? leveledPeakDb(
  LevelingMode mode,
  TrackLoudness loudness, {
  required bool albumInOrder,
}) {
  final peak = _levelingMeasure(mode, loudness, albumInOrder)?.peak;
  final gain = levelingGain(mode, loudness, albumInOrder: albumInOrder);
  return peak == null || gain == null ? null : peak + gain;
}

/// The gain and peak leveling goes by: the album's or the track's.
({double gain, double? peak})? _levelingMeasure(
  LevelingMode mode,
  TrackLoudness loudness,
  bool albumInOrder,
) {
  final album = switch (mode) {
    LevelingMode.off => null,
    LevelingMode.track => false,
    LevelingMode.album => true,
    LevelingMode.auto => albumInOrder,
  };
  if (album == null) return null;
  final useAlbum = album && loudness.albumGainDb != null;
  final gain = useAlbum ? loudness.albumGainDb : loudness.trackGainDb;
  if (gain == null) return null;
  return (
    gain: gain,
    peak: useAlbum ? loudness.albumPeakDb : loudness.trackPeakDb,
  );
}

/// A crossfade's ramps on one track, in the track's own time.
class FadeShape {
  const FadeShape({
    this.inStartSec,
    this.inSec = 0,
    this.outStartSec,
    this.outSec = 0,
  });

  final double? inStartSec;
  final double inSec;
  final double? outStartSec;
  final double outSec;

  static const none = FadeShape();
}

/// The shortest ramp: a cut over this long doesn't click.
const minFadeSec = 0.005;

/// Far past any track's end: a fade-out parked here never sounds.
const fadeParkedSec = 1e7;

/// Seconds as a filter option, fixed so the same chain always reads alike.
String secs(double value) => value.toStringAsFixed(4);

/// The chain for one track, or an empty string for none.
///
/// [offsetSec] is where the track's real audio starts in the file, for a
/// container that doesn't say (bare AAC), so the fades land in file time.
/// With [fadeable] the chain carries a fade-out parked at [fadeParkedSec],
/// ready to be moved with `af-command` once the next track's plan is known.
String filterChain({
  double? gainDb,
  EqSettings eq = const EqSettings(),
  FadeShape fade = FadeShape.none,
  bool fadeable = false,
  double offsetSec = 0,
}) {
  final parts = <String>[];
  if (gainDb != null && gainDb != 0) {
    parts.add('@level:lavfi=[volume=${gainDb.toStringAsFixed(2)}dB]');
  }
  if (eq.enabled) {
    final bands = [
      for (var i = 0; i < eqBands.length; i++)
        'equalizer@b$i=f=${eqBands[i]}:t=o:w=1:g=${eq.gains[i].toStringAsFixed(1)}',
    ];
    parts.add(
      '@eq:lavfi=[${bands.join(',')},volume@pre=${eq.preampDb.toStringAsFixed(1)}dB]',
    );
  }
  final fades = <String>[];
  final inStart = fade.inStartSec;
  // afade with no duration falls back to a whole second of ramp, so a cut is
  // left out rather than written as a fade of 0.
  if (inStart != null && fade.inSec > 0) {
    fades.add(
      'afade@in=t=in:st=${secs(inStart + offsetSec)}:d=${secs(fade.inSec)}:c=qsin',
    );
  }
  final outStart = fade.outStartSec;
  if (outStart != null && fade.outSec > 0) {
    fades.add(
      'afade@out=t=out:st=${secs(outStart + offsetSec)}:d=${secs(fade.outSec)}:c=qsin',
    );
  } else if (fadeable) {
    fades.add('afade@out=t=out:st=${secs(fadeParkedSec)}:d=1:c=qsin');
  }
  if (fades.isNotEmpty) parts.add('@fade:lavfi=[${fades.join(',')}]');
  return parts.join(',');
}

/// `af-command`s that bring a chain's equalizer to [eq] without rebuilding it.
List<List<String>> eqCommands(EqSettings eq) => [
  for (var i = 0; i < eqBands.length; i++)
    ['af-command', 'eq', 'g', eq.gains[i].toStringAsFixed(1), 'equalizer@b$i'],
  [
    'af-command',
    'eq',
    'volume',
    '${eq.preampDb.toStringAsFixed(1)}dB',
    'volume@pre',
  ],
];

/// `af-command`s that move a chain's parked fade-out to start at [startSec]
/// for [lengthSec], in file time.
List<List<String>> fadeOutCommands(double startSec, double lengthSec) => [
  ['af-command', 'fade', 'st', secs(startSec), 'afade@out'],
  ['af-command', 'fade', 'd', secs(lengthSec), 'afade@out'],
];

/// The `af-command` that moves a chain's fade-in to start at [startSec], in
/// file time.
List<List<String>> fadeInCommands(double startSec) => [
  ['af-command', 'fade', 'st', secs(startSec), 'afade@in'],
];

/// One file's fade-out, moved into place with `af-command`, and when it has
/// to be sent again.
///
/// mpv builds a file's filters only once it has opened it, and refuses a
/// command for a filter that isn't there yet (media_kit only logs that), so
/// a fade moved as the file loads, as the next track's plan usually is, would
/// be lost and the track would end under the next one at full volume. A file
/// reports a position only once its filters exist, so a fade moved before
/// then is sent again at the first one. A seek rebuilds the filters from the
/// chain's string, parking the fade again, so it's sent after each too.
class LiveFadeOut {
  ({double startSec, double lengthSec})? _fade;

  /// The file has reported a position since it opened.
  var _built = false;

  /// [_fade] has been sent while the filters existed.
  var _sent = false;

  ({double startSec, double lengthSec})? get fade => _fade;

  List<List<String>> get _commands {
    final fade = _fade;
    return fade == null
        ? const []
        : fadeOutCommands(fade.startSec, fade.lengthSec);
  }

  /// Moves the fade to [startSec] for [lengthSec]: the commands to send now.
  List<List<String>> move(double startSec, double lengthSec) {
    _fade = (startSec: startSec, lengthSec: lengthSec);
    _sent = _built;
    return _commands;
  }

  /// Parks the fade past the end again: the commands to send now.
  List<List<String>> park() {
    _fade = null;
    return fadeOutCommands(fadeParkedSec, 1);
  }

  /// The file reported a position, so its filters exist: what's still to be
  /// sent.
  List<List<String>> positioned() {
    _built = true;
    if (_sent) return const [];
    _sent = true;
    return _commands;
  }

  /// A seek put the filters back as written: what has to be sent again.
  List<List<String>> seeked() => _built ? _commands : const [];
}

/// How far short of `start=` a file may open and still count as there.
const startToleranceSec = 0.25;

/// How far short of [askedSec] a file opened at [atSec], in seconds, or null
/// when it's where it was asked to be. mpv can't seek in a stream it can't
/// range over, as a session still encoding is, and plays one from its top,
/// ignoring `start=`.
double? startShortfallSec({required double askedSec, required double atSec}) {
  final short = askedSec - atSec;
  return short > startToleranceSec ? short : null;
}

/// Where a track's real audio lies in its file, for mpv's `start` and `end`.
///
/// mpv trims FLAC, Ogg (Opus pre-skip and end trim), MP3's LAME header and
/// an MP4 edit list itself. Bare AAC (ADTS) says nothing, so the encoder's
/// priming and padding are cut here from the server's counts. mpv also drops
/// an extra 1024 samples from an AAC M4A's edit list, which is why the
/// formats offered for AAC are ADTS, never M4A.
({double offsetSec, double? endSec}) gaplessTrim({
  required String container,
  required int sampleRate,
  required int encoderDelaySamples,
  int? durationSamples,
}) {
  if (container != 'ADTS' || sampleRate <= 0) {
    return (offsetSec: 0, endSec: null);
  }
  final offset = encoderDelaySamples / sampleRate;
  // Half a sample on, so rounding never cuts the last real one.
  final end = durationSamples == null
      ? null
      : (encoderDelaySamples + durationSamples + 0.5) / sampleRate;
  return (offsetSec: offset, endSec: end);
}
