// SPDX-License-Identifier: AGPL-3.0-only
//
// Where a track's bytes come from: the one place a playback URL is made, so
// downloads can stand a local file in front of the server (wrap
// [TrackSources] and answer from the device first).
//
// From the server, a track is its edition's file, delivered by an audio
// session: the file as stored, its stream in another container, or an Opus
// encode, each one progressive file the server starts making the moment the
// session opens. Upcoming tracks are prepared ahead, and their bytes copied
// to the device as they come, so a dropped connection doesn't stop the music.

import 'dart:async';
import 'dart:io';

import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'package:path_provider/path_provider.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/start_audio_session.data.gql.dart';
import '../../graphql/queries/__generated__/start_audio_session.req.gql.dart';
import '../../graphql/queries/__generated__/stop_playback.req.gql.dart';
import '../../graphql/queries/__generated__/track_editions.req.gql.dart';
import '../../graphql/queries/__generated__/track_media.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/local_route.dart';
import '../../services/tokens.dart';
import 'engine/audio_chain.dart';
import 'music_models.dart';
import 'music_settings.dart';

typedef AudioDelivery = GStartAudioSessionData_startPlaybackSession_audio;

/// A track ready to play: its file, how it's delivered and how loud it is.
class PreparedTrack {
  const PreparedTrack({
    required this.track,
    required this.mediaFileId,
    required this.url,
    required this.loudness,
    required this.durationMs,
    this.sessionId,
    this.delivery,
    this.server,
    this.offsetSec = 0,
    this.endSec,
  });

  final MusicTrack track;
  final String mediaFileId;
  final String? sessionId;

  /// What the player opens: a URL, or a file on this device.
  final String url;
  final AudioDelivery? delivery;
  final TrackLoudness loudness;
  final int durationMs;
  final ServerRef? server;
  final double offsetSec;
  final double? endSec;

  PreparedTrack withUrl(String url) => PreparedTrack(
    track: track,
    mediaFileId: mediaFileId,
    sessionId: sessionId,
    url: url,
    delivery: delivery,
    loudness: loudness,
    durationMs: durationMs,
    server: server,
    offsetSec: offsetSec,
    endSec: endSec,
  );
}

abstract interface class TrackSources {
  /// Opens [track] at [quality]; throws when it can't be played.
  Future<PreparedTrack> prepare(MusicTrack track, GAudioQuality quality);

  /// [prepared] with whatever of its bytes are on this device by now.
  PreparedTrack freshest(PreparedTrack prepared);

  /// Done with [prepared]: its session and its copy go.
  Future<void> release(PreparedTrack prepared);
}

class ServerTrackSources implements TrackSources {
  ServerTrackSources({http.Client? client}) : _http = client ?? http.Client();

  final http.Client _http;
  GraphqlService get _graphql => getIt<GraphqlService>();

  /// Copies of upcoming tracks, by session, once complete.
  final _copies = <String, String>{};
  final _copying = <String, Future<void>>{};

  @override
  Future<PreparedTrack> prepare(MusicTrack track, GAudioQuality quality) async {
    final server = track.work.server;
    final editions = await _graphql.run(
      GTrackEditionsReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.CacheFirst
          ..vars.id = track.id,
      ),
      server: server,
    );
    final edition = editions.editions.firstOrNull;
    if (edition == null) {
      throw ApiError('“${track.title}” has nothing to play yet.');
    }
    final media = await _graphql.run(
      GTrackMediaReq(
        (b) => b
          // Loudness arrives with the sweep after a scan, so it's read fresh.
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.edition = edition.id,
      ),
      server: server,
    );
    final files = media.mediaFiles.toList()
      ..sort((a, b) => a.partIndex.compareTo(b.partIndex));
    final file = files.firstOrNull;
    if (file == null) {
      throw ApiError('“${track.title}” has nothing to play yet.');
    }
    final started = await _graphql.run(
      GStartAudioSessionReq(
        (b) => b.vars
          ..media = file.id
          ..capabilities.replace(noVideoCapabilities)
          ..audio.replace(audioOptions(quality)),
      ),
      server: server,
    );
    final session = started.startPlaybackSession;
    final delivery = session.audio;
    if (delivery == null) {
      throw ApiError('“${track.title}” can’t be played as audio.');
    }
    final trim = gaplessTrim(
      container: delivery.container.name,
      sampleRate: delivery.sampleRate,
      encoderDelaySamples: delivery.encoderDelaySamples,
      durationSamples: delivery.durationSamples,
    );
    final samples = delivery.durationSamples;
    final loudness = file.loudness;
    final prepared = PreparedTrack(
      track: track,
      mediaFileId: file.id,
      sessionId: session.sessionId,
      url: _absolute(delivery.url, server),
      delivery: delivery,
      loudness: loudnessOf(
        track,
        trackGainDb: loudness?.trackGainDb,
        albumGainDb: loudness?.albumGainDb,
        truePeakDb: loudness?.truePeakDb,
        albumTruePeakDb: loudness?.albumTruePeakDb,
      ),
      durationMs: samples != null && delivery.sampleRate > 0
          ? samples * 1000 ~/ delivery.sampleRate
          : track.durationMs,
      server: server,
      offsetSec: trim.offsetSec,
      endSec: trim.endSec,
    );
    _copy(prepared);
    return prepared;
  }

  @override
  PreparedTrack freshest(PreparedTrack prepared) {
    final copy = _copies[prepared.sessionId];
    return copy == null ? prepared : prepared.withUrl(copy);
  }

  /// [prepared]'s whole copy on the device, if it's here yet.
  String? copyOf(PreparedTrack prepared) => _copies[prepared.sessionId];

  @override
  Future<void> release(PreparedTrack prepared) async {
    final id = prepared.sessionId;
    if (id == null) return;
    _copies.remove(id);
    _copying.remove(id);
    final file = await _fileFor(id, create: false);
    if (file != null && file.existsSync()) {
      unawaited(file.delete().then((_) {}, onError: (_) {}));
    }
    try {
      await _graphql.run(
        GStopPlaybackReq((b) => b.vars.session = id),
        server: prepared.server,
      );
    } on Exception {
      // A dead session is already gone.
    }
  }

  /// Copies [prepared]'s bytes to the device in the background; the file
  /// stands in for the URL once it's whole.
  void _copy(PreparedTrack prepared) {
    final id = prepared.sessionId;
    if (id == null || _copying.containsKey(id)) return;
    _copying[id] = () async {
      final file = await _fileFor(id, create: true);
      if (file == null) return;
      final part = File('${file.path}.part');
      try {
        final response = await _http.send(
          http.Request('GET', Uri.parse(prepared.url)),
        );
        if (response.statusCode != 200) return;
        final sink = part.openWrite();
        await response.stream.pipe(sink);
        await part.rename(file.path);
        if (_copying.containsKey(id)) _copies[id] = file.path;
      } on Object catch (error) {
        debugPrint('music: copying ${prepared.track.title}: $error');
        if (part.existsSync()) {
          unawaited(part.delete().then((_) {}, onError: (_) {}));
        }
      }
    }();
  }

  Directory? _dir;

  Future<File?> _fileFor(String sessionId, {required bool create}) async {
    try {
      var dir = _dir;
      if (dir == null) {
        dir = Directory('${(await getTemporaryDirectory()).path}/music-ahead');
        // Whatever a previous run left behind is for sessions long gone.
        if (dir.existsSync()) dir.deleteSync(recursive: true);
        _dir = dir;
      }
      if (create) await dir.create(recursive: true);
      final safe = sessionId.replaceAll(RegExp('[^A-Za-z0-9_-]'), '_');
      return File('${dir.path}/$safe');
    } on Object {
      return null;
    }
  }

  /// Media from the home server takes its local route when there is one.
  String _absolute(String url, ServerRef? server) => url.startsWith('/')
      ? (server != null
            ? '${server.origin}$url'
            : getIt<LocalRoute>().media(url))
      : url;
}

/// An audio session needs capabilities, but none of them is about audio
/// delivery, which `audio` describes: this asks for no video at all.
final noVideoCapabilities = GClientCapabilities(
  (b) => b
    ..directPlay.clear()
    ..hls.clear()
    ..videoCodecs.clear()
    ..audioCodecs.clear()
    ..subtitleCodecs.clear(),
);
