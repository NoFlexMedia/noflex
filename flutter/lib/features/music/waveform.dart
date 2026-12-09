// SPDX-License-Identifier: AGPL-3.0-only
//
// A track's waveform for the seek bar: the server's 200 bins of peak and RMS
// along the file. The server reads a file only when it's first asked, so the
// waveform is asked for the track playing and for one being downloaded,
// never for a list: every file never read starts a decode there.

import 'dart:async';
import 'dart:math' as math;

import 'package:ferry/ferry.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/track_editions.req.gql.dart';
import '../../graphql/queries/__generated__/track_waveform.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import 'music_models.dart';
import 'track_sources.dart';

class Waveform {
  const Waveform({
    required this.peaks,
    required this.rms,
    required this.durationMs,
  });

  /// Null for anything that isn't a waveform: bins of different lengths,
  /// none at all.
  static Waveform? tryParse(Object? json) {
    if (json is! Map) return null;
    final peaks = json['peaks'];
    final rms = json['rms'];
    final duration = json['durationMs'];
    if (peaks is! List || rms is! List || duration is! int) return null;
    if (peaks.isEmpty || peaks.length != rms.length) return null;
    return Waveform(
      peaks: [for (final value in peaks) (value as num).toInt()],
      rms: [for (final value in rms) (value as num).toInt()],
      durationMs: duration,
    );
  }

  /// Each bin's loudest sample, 0 to 255; 255 is the track's loudest.
  final List<int> peaks;

  /// Each bin's RMS on the scale of [peaks], never above its peak.
  final List<int> rms;

  /// The audio the bins span; bin `i` covers `durationMs * i / bins` on.
  final int durationMs;

  int get bins => peaks.length;

  Map<String, dynamic> toJson() => {
    'peaks': peaks,
    'rms': rms,
    'durationMs': durationMs,
  };

  /// [count] columns across [lengthMs] of playback, each the loudest peak
  /// and RMS of the bins it spans, from 0 to 1. A column past the bins' end
  /// is silent.
  ({List<double> peaks, List<double> rms}) columns(int count, int lengthMs) {
    final outPeaks = List<double>.filled(count, 0);
    final outRms = List<double>.filled(count, 0);
    if (count <= 0 || durationMs <= 0 || lengthMs <= 0) {
      return (peaks: outPeaks, rms: outRms);
    }
    final binMs = durationMs / bins;
    for (var c = 0; c < count; c++) {
      final fromMs = lengthMs * c / count;
      final toMs = lengthMs * (c + 1) / count;
      final first = (fromMs / binMs).floor();
      final last = math.max(first, (toMs / binMs).ceil() - 1);
      var peak = 0;
      var body = 0;
      for (var b = first; b <= last && b < bins; b++) {
        if (b < 0) continue;
        peak = math.max(peak, peaks[b]);
        body = math.max(body, rms[b]);
      }
      outPeaks[c] = peak / 255;
      outRms[c] = math.min(body, peak) / 255;
    }
    return (peaks: outPeaks, rms: outRms);
  }
}

/// Asks once for the waveform of [mediaFileId] in [editionId]; null while
/// the server hasn't read it yet, and for good when it can't.
Future<Waveform?> askWaveform(
  String editionId,
  String mediaFileId, {
  ServerRef? server,
}) async {
  final data = await getIt<GraphqlService>().run(
    GTrackWaveformReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.NetworkOnly
        ..vars.edition = editionId,
    ),
    server: server,
  );
  final file = data.mediaFiles.where((f) => f.id == mediaFileId).firstOrNull;
  final waveform = file?.waveform;
  if (waveform == null) return null;
  return Waveform.tryParse({
    'peaks': waveform.peaks.toList(),
    'rms': waveform.rms.toList(),
    'durationMs': waveform.durationMs,
  });
}

/// How long the server takes to read a file it's asked about for the
/// first time: under a second, so one more ask after this finds it.
const waveformReadTime = Duration(milliseconds: 1500);

/// The playing track's waveform: kept with a download, else asked of the
/// server, and asked once more when the first ask set the read going.
class TrackWaveforms {
  TrackWaveforms({
    Future<Waveform?> Function(MusicTrack track, String mediaFileId)? ask,
    this.retryAfter = waveformReadTime,
  }) : _ask = ask ?? _askServer;

  final Future<Waveform?> Function(MusicTrack track, String mediaFileId) _ask;
  final Duration retryAfter;

  /// Set by downloads: the waveform kept with [trackId], if it was.
  Waveform? Function(String trackId)? stored;

  /// Set by downloads: a waveform read for a track kept without one.
  void Function(String trackId, Waveform waveform)? onRead;

  /// The waveform of the file [follow] plays now; null until it's known,
  /// and for good when there's none.
  final current = signal<Waveform?>(null);

  /// The last few read, by media file, so going back a track doesn't ask
  /// again.
  final _read = <String, Waveform>{};
  String? _following;
  void Function()? _stop;

  /// Follows [prepared]: whatever file it opens, its waveform.
  void follow(ReadonlySignal<PreparedTrack?> prepared) {
    _stop?.call();
    _stop = effect(() {
      final ready = prepared.value;
      untracked(() => _show(ready?.track, ready?.mediaFileId));
    });
  }

  void _show(MusicTrack? track, String? mediaFileId) {
    if (mediaFileId == _following) return;
    _following = mediaFileId;
    if (track == null || mediaFileId == null) {
      current.value = null;
      return;
    }
    final known = _read[mediaFileId] ?? stored?.call(track.id);
    current.value = known;
    if (known != null) return;
    unawaited(_load(track, mediaFileId));
  }

  Future<void> _load(MusicTrack track, String mediaFileId) async {
    Future<Waveform?> ask() async {
      try {
        return await _ask(track, mediaFileId);
      } on Object {
        // No waveform is no loss: the bar draws plain.
        return null;
      }
    }

    var waveform = await ask();
    if (waveform == null && _following == mediaFileId) {
      await Future<void>.delayed(retryAfter);
      if (_following != mediaFileId) return;
      waveform = await ask();
    }
    if (waveform == null) return;
    _read[mediaFileId] = waveform;
    if (_read.length > 12) _read.remove(_read.keys.first);
    onRead?.call(track.id, waveform);
    if (_following == mediaFileId) current.value = waveform;
  }

  void dispose() => _stop?.call();
}

Future<Waveform?> _askServer(MusicTrack track, String mediaFileId) async {
  final server = track.work.server;
  final editions = await getIt<GraphqlService>().run(
    GTrackEditionsReq(
      (b) => b
        ..fetchPolicy = FetchPolicy.CacheFirst
        ..vars.id = track.id,
    ),
    server: server,
  );
  final edition = editions.editions.firstOrNull;
  if (edition == null) return null;
  return askWaveform(edition.id, mediaFileId, server: server);
}
