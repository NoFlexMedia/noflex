// SPDX-License-Identifier: AGPL-3.0-only
//
// How this device plays music: quality on each kind of network, sweet fades,
// leveling, the equalizer and the output. Per device, as they're about its
// connection and its speakers, kept as one JSON value.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../graphql/__generated__/schema.schema.gql.dart';
import 'engine/audio_chain.dart';
import 'engine/music_engine.dart';

const _key = 'noflex.music';

/// The longest a sweet fade's overlap may run, and its steps.
const overlapChoicesMs = [2000, 4000, 6000, 8000, 10000, 12000];

const _mb = 1024 * 1024;
const defaultCacheBytes = 1024 * _mb;

/// What the cache of recently played music may grow to.
const cacheChoicesBytes = [
  0,
  256 * _mb,
  512 * _mb,
  1024 * _mb,
  2048 * _mb,
  5120 * _mb,
];

String cacheLabel(int bytes) => bytes == 0
    ? 'Off'
    : bytes >= 1024 * _mb
    ? '${bytes ~/ (1024 * _mb)} GB'
    : '${bytes ~/ _mb} MB';

class MusicPrefs {
  const MusicPrefs({
    this.wifiQuality = GAudioQuality.ORIGINAL,
    this.mobileQuality = GAudioQuality.MEDIUM,
    this.downloadQuality = GAudioQuality.ORIGINAL,
    this.sweetFades = true,
    this.maxOverlapMs = 10000,
    this.leveling = LevelingMode.auto,
    this.eq = const EqSettings(),
    this.output = const OutputConfig(),
    this.receive = false,
    this.autoplay = true,
    this.cacheBytes = defaultCacheBytes,
  });

  factory MusicPrefs.fromJson(Map<String, Object?> json) {
    GAudioQuality quality(Object? name, GAudioQuality fallback) =>
        GAudioQuality.values.where((value) => value.name == name).firstOrNull ??
        fallback;
    final output = json['output'];
    final outputJson = output is Map ? output.cast<String, Object?>() : null;
    final eq = json['eq'];
    return MusicPrefs(
      wifiQuality: quality(json['wifi'], GAudioQuality.ORIGINAL),
      mobileQuality: quality(json['mobile'], GAudioQuality.MEDIUM),
      downloadQuality: quality(json['downloads'], GAudioQuality.ORIGINAL),
      sweetFades: json['sweetFades'] as bool? ?? true,
      maxOverlapMs: ((json['maxOverlapMs'] as num?)?.toInt() ?? 10000).clamp(
        overlapChoicesMs.first,
        overlapChoicesMs.last,
      ),
      leveling:
          LevelingMode.values
              .where((mode) => mode.name == json['leveling'])
              .firstOrNull ??
          LevelingMode.auto,
      eq: eq is Map
          ? EqSettings.fromJson(eq.cast<String, Object?>())
          : const EqSettings(),
      output: outputJson == null
          ? const OutputConfig()
          : OutputConfig(
              device: outputJson['device'] as String? ?? 'auto',
              exclusive: outputJson['exclusive'] == true,
              bitPerfect: outputJson['bitPerfect'] == true,
              matchRate: outputJson['matchRate'] == true,
            ),
      receive: json['receive'] == true,
      autoplay: json['autoplay'] as bool? ?? true,
      cacheBytes: (json['cacheBytes'] as num?)?.toInt() ?? defaultCacheBytes,
    );
  }

  final GAudioQuality wifiQuality;
  final GAudioQuality mobileQuality;
  final GAudioQuality downloadQuality;
  final bool sweetFades;
  final int maxOverlapMs;
  final LevelingMode leveling;
  final EqSettings eq;
  final OutputConfig output;

  /// Other devices of the listener's may play music here (Connect).
  final bool receive;

  /// A queue that runs out goes on with similar tracks.
  final bool autoplay;

  /// How much recently played music is kept to play again without the
  /// network; 0 keeps none.
  final int cacheBytes;

  Map<String, Object?> toJson() => {
    'wifi': wifiQuality.name,
    'mobile': mobileQuality.name,
    'downloads': downloadQuality.name,
    'sweetFades': sweetFades,
    'maxOverlapMs': maxOverlapMs,
    'leveling': leveling.name,
    'eq': eq.toJson(),
    'output': {
      'device': output.device,
      'exclusive': output.exclusive,
      'bitPerfect': output.bitPerfect,
      'matchRate': output.matchRate,
    },
    'receive': receive,
    'autoplay': autoplay,
    'cacheBytes': cacheBytes,
  };

  MusicPrefs copyWith({
    GAudioQuality? wifiQuality,
    GAudioQuality? mobileQuality,
    GAudioQuality? downloadQuality,
    bool? sweetFades,
    int? maxOverlapMs,
    LevelingMode? leveling,
    EqSettings? eq,
    OutputConfig? output,
    bool? receive,
    bool? autoplay,
    int? cacheBytes,
  }) => MusicPrefs(
    wifiQuality: wifiQuality ?? this.wifiQuality,
    mobileQuality: mobileQuality ?? this.mobileQuality,
    downloadQuality: downloadQuality ?? this.downloadQuality,
    sweetFades: sweetFades ?? this.sweetFades,
    maxOverlapMs: maxOverlapMs ?? this.maxOverlapMs,
    leveling: leveling ?? this.leveling,
    eq: eq ?? this.eq,
    output: output ?? this.output,
    receive: receive ?? this.receive,
    autoplay: autoplay ?? this.autoplay,
    cacheBytes: cacheBytes ?? this.cacheBytes,
  );
}

class MusicSettings {
  MusicSettings() {
    unawaited(_load());
  }

  final prefs = signal(const MusicPrefs());

  /// Read from storage, so a screen showing the settings knows they're real.
  final loaded = signal(false);

  Future<void> _load() async {
    try {
      final stored = (await SharedPreferences.getInstance()).getString(_key);
      if (stored != null) {
        final json = jsonDecode(stored);
        if (json is Map) {
          prefs.value = MusicPrefs.fromJson(json.cast<String, Object?>());
        }
      }
    } on Object catch (error) {
      debugPrint('music settings: $error');
    } finally {
      loaded.value = true;
    }
  }

  Timer? _save;

  /// Applies at once; written a moment later, so dragging a slider is one
  /// write.
  void update(MusicPrefs Function(MusicPrefs prefs) change) {
    prefs.value = change(prefs.peek());
    _save?.cancel();
    _save = Timer(const Duration(milliseconds: 400), () async {
      try {
        final store = await SharedPreferences.getInstance();
        await store.setString(_key, jsonEncode(prefs.peek().toJson()));
      } on Object catch (error) {
        debugPrint('music settings: $error');
      }
    });
  }
}

/// What this platform offers of exclusive and bit-perfect output.
enum OutputSupport {
  /// Exclusive device access and a chosen device (Windows, macOS, Linux).
  desktop,

  /// Bit-perfect to a USB DAC, from Android 14.
  usbDac,
  none,
}

OutputSupport get outputSupport {
  if (kIsWeb) return OutputSupport.none;
  if (Platform.isWindows || Platform.isMacOS || Platform.isLinux) {
    return OutputSupport.desktop;
  }
  if (Platform.isAndroid) return OutputSupport.usbDac;
  return OutputSupport.none;
}

/// The highest rate worth sending here: Android and iOS mix at 48 kHz and
/// cap a stream at 192 kHz; desktops open a device at whatever the track is.
int? get deviceMaxSampleRate {
  if (kIsWeb) return 48000;
  if (Platform.isAndroid || Platform.isIOS) return 192000;
  return null;
}

/// The containers and codecs libmpv plays, best first: a remux or encode
/// goes into the first that carries its codec, so encodes land in Ogg Opus.
/// AAC is offered bare (ADTS), never in M4A: mpv cuts an extra 1024 samples
/// from an M4A's edit list, which gaps an album; bare AAC is trimmed here.
List<GAudioFormatSupport> get playableAudioFormats => [
  _format(GAudioContainer.FLAC, [GAudioCodec.FLAC]),
  _format(GAudioContainer.OGG, [
    GAudioCodec.OPUS,
    GAudioCodec.VORBIS,
    GAudioCodec.FLAC,
  ]),
  _format(GAudioContainer.MP3, [GAudioCodec.MP3]),
  _format(GAudioContainer.M4A, [GAudioCodec.ALAC]),
  _format(GAudioContainer.ADTS, [GAudioCodec.AAC]),
  _format(GAudioContainer.WAV, [GAudioCodec.PCM]),
  _format(GAudioContainer.MATROSKA, [
    GAudioCodec.OPUS,
    GAudioCodec.FLAC,
    GAudioCodec.VORBIS,
  ]),
];

GAudioFormatSupport _format(
  GAudioContainer container,
  List<GAudioCodec> codecs,
) => GAudioFormatSupport(
  (b) => b
    ..container = container
    ..codecs.addAll(codecs),
);

/// The tier this device asks for now: the network's, or the file as stored
/// when nothing may touch the samples.
GAudioQuality streamingQuality(MusicPrefs prefs, {required bool unmetered}) {
  if (prefs.output.bitPerfect) return GAudioQuality.ORIGINAL;
  return unmetered ? prefs.wifiQuality : prefs.mobileQuality;
}

GAudioPlaybackOptions audioOptions(GAudioQuality quality) =>
    GAudioPlaybackOptions(
      (b) => b
        ..quality = quality
        ..formats.addAll(playableAudioFormats)
        ..maxSampleRate = deviceMaxSampleRate,
    );

/// How a tier reads in settings.
String qualityLabel(GAudioQuality quality) => switch (quality) {
  GAudioQuality.ORIGINAL => 'Original',
  GAudioQuality.HIGH => 'High · 256 kb/s',
  GAudioQuality.MEDIUM => 'Normal · 160 kb/s',
  GAudioQuality.LOW => 'Low · 96 kb/s',
  GAudioQuality.MINIMUM => 'Data saver · 64 kb/s',
  _ => quality.name,
};

String levelingLabel(LevelingMode mode) => switch (mode) {
  LevelingMode.off => 'Off',
  LevelingMode.track => 'By track',
  LevelingMode.album => 'By album',
  LevelingMode.auto => 'Automatic',
};
