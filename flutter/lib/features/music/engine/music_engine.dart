// SPDX-License-Identifier: AGPL-3.0-only
//
// What MusicService asks of libmpv, behind one seam so tests can stand a fake
// in: play a track, know what follows it and how the two join, and say what's
// sounding. Everything the engine knows of the queue is the track playing and
// the one after; the service hands it the next whenever that changes.

import 'package:signals_flutter/signals_flutter.dart';

import 'audio_chain.dart';

/// One track as the engine plays it: a delivered file and how to trim and
/// level it.
class EngineTrack {
  const EngineTrack({
    required this.key,
    required this.url,
    required this.durationMs,
    this.offsetSec = 0,
    this.endSec,
    this.gainDb,
  });

  /// Names this playthrough of a queue item; a repeat of the same item is
  /// another key.
  final String key;
  final String url;

  /// How long the real audio runs.
  final int durationMs;

  /// Where the real audio starts and ends in the file, for containers that
  /// don't say ([gaplessTrim]).
  final double offsetSec;
  final double? endSec;

  /// Leveling's gain, in dB; null for none.
  final double? gainDb;
}

/// How the track after this one joins it.
sealed class EngineJoin {
  const EngineJoin();
}

/// Back to back, sample to sample, in one player.
final class GaplessJoin extends EngineJoin {
  const GaplessJoin();
}

/// A sweet fade: the server's plan for the two tracks' edges, in each
/// track's own milliseconds.
final class CrossfadeJoin extends EngineJoin {
  const CrossfadeJoin({
    required this.outgoingEndMs,
    required this.fadeOutStartMs,
    required this.incomingStartMs,
    required this.fadeInMs,
    required this.overlapMs,
  });

  final int outgoingEndMs;
  final int fadeOutStartMs;
  final int incomingStartMs;
  final int fadeInMs;
  final int overlapMs;

  /// Where in the outgoing track the incoming one starts.
  int get startAtMs => outgoingEndMs - overlapMs;
}

/// Where the sound goes and how much of it is left alone.
class OutputConfig {
  const OutputConfig({
    this.device = 'auto',
    this.exclusive = false,
    this.bitPerfect = false,
    this.matchRate = false,
  });

  /// One of [AudioOutput.name], or `auto` for the system's choice.
  final String device;

  /// Takes the device for this app alone (WASAPI exclusive, CoreAudio hog
  /// mode, an ALSA `hw:` device).
  final bool exclusive;

  /// No filter touches the samples: no leveling, equalizer or fades, and
  /// the device opens at each track's own rate.
  final bool bitPerfect;

  /// The device reopens at each track's rate rather than converting to the
  /// first one's.
  final bool matchRate;

  /// Whether two players may sound at once, as a sweet fade needs.
  bool get crossfades => !exclusive && !bitPerfect;

  @override
  bool operator ==(Object other) =>
      other is OutputConfig &&
      other.device == device &&
      other.exclusive == exclusive &&
      other.bitPerfect == bitPerfect &&
      other.matchRate == matchRate;

  @override
  int get hashCode => Object.hash(device, exclusive, bitPerfect, matchRate);
}

/// A device libmpv can play to.
class AudioOutput {
  const AudioOutput(this.name, this.description);
  final String name;
  final String description;
}

/// What the device was opened at, against what the track decodes to.
class OutputParams {
  const OutputParams({
    required this.sourceRate,
    required this.sourceFormat,
    required this.outRate,
    required this.outFormat,
  });

  final int sourceRate;
  final String sourceFormat;
  final int outRate;
  final String outFormat;

  /// Samples reach the device as they were decoded.
  bool get untouched => sourceRate == outRate && sourceFormat == outFormat;
}

abstract interface class MusicEngine {
  /// The track sounding, by [EngineTrack.key]. A sweet fade moves it to the
  /// incoming track as that one starts.
  ReadonlySignal<String?> get currentKey;

  /// How far into [currentKey] the music is, in the track's own time.
  ReadonlySignal<int> get positionMs;
  ReadonlySignal<bool> get playing;
  ReadonlySignal<bool> get buffering;

  /// How far into [currentKey] the bytes have been read ahead, in the
  /// track's own time; 0 when the engine can't say.
  ReadonlySignal<int> get bufferedMs;

  /// A sweet fade is sounding: both tracks at once.
  ReadonlySignal<bool> get fading;

  /// The last track given ran to its end with nothing after it.
  ReadonlySignal<bool> get ended;
  ReadonlySignal<OutputParams?> get output;

  /// Why a track couldn't play; cleared as the next starts.
  ReadonlySignal<String?> get error;

  /// Plays [track] from [positionMs], dropping whatever was playing or next.
  Future<void> start(EngineTrack track, {int positionMs = 0, bool play = true});

  /// What follows the current track, and how; null for nothing.
  Future<void> setNext(EngineTrack? track, EngineJoin join);

  Future<void> play();
  Future<void> pause();

  /// Within the current track.
  Future<void> seek(int ms);

  /// From 0 to 1.
  Future<void> setVolume(double volume);

  /// The equalizer, changed live; tracks started later take it whole.
  Future<void> setEqualizer(EqSettings eq);
  Future<void> setOutput(OutputConfig config);
  Future<List<AudioOutput>> outputs();
  Future<void> stop();
  Future<void> dispose();
}
