// SPDX-License-Identifier: AGPL-3.0-only
//
// One player's state, a port of web/src/components/Player.svelte's logic. All of
// media_kit's streams are mirrored into signals here, once; the screen only
// reads signals.
//
// Everything the viewer sees (timeline, chapters, intro, reports, room sync) is
// in source time. A transcode's time zero is `startPositionMs` into the source,
// so source time is `offset + player position`.

import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:flutter/widgets.dart'
    show IconData, KeyEventResult, Orientation, Size;
import 'package:http/http.dart' as http;
import 'package:media_kit/media_kit.dart' hide SubtitleTrack;
import 'package:media_kit/media_kit.dart' as mk show SubtitleTrack;
import 'package:media_kit_video/media_kit_video.dart';
import 'package:phosphor_icons/phosphor_icons.dart';
import 'package:signals_flutter/signals_flutter.dart';
import 'package:window_manager/window_manager.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/mark_played.req.gql.dart';
import '../../graphql/queries/__generated__/report_progress.req.gql.dart';
import '../../graphql/queries/__generated__/set_playback_preferences.req.gql.dart';
import '../../graphql/queries/__generated__/set_subtitle_offset.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../services/watch_state.dart';
import '../../services/watch_sync.dart';
import '../../utils/tracks.dart';
import '../downloads/downloads_service.dart';
import 'decoder_probe.dart';
import 'decoders.dart';
import 'device_turn.dart';
import 'dialogue_boost.dart';
import 'segments.dart';
import 'ladder.dart';
import 'playback_position.dart';
import 'playback_service.dart';
import 'player_engine.dart';
import 'quality.dart';
import 'seek_run.dart';
import 'subtitle_timing.dart';
import 'video_surface.dart';
import 'watch_room_sync.dart';

/// How long a stream may take to produce its first playlist.
const _playlistPatience = Duration(minutes: 1);

const _chromeIdle = Duration(milliseconds: 2600);
const _heartbeat = Duration(seconds: 15);

const _streamLost = 'The stream stopped before the end.';

const _landingPatience = Duration(seconds: 30);

/// The server holds a segment request for up to 45 s while it encodes it.
const _segmentPatience = '50';

/// How long a subtitle shift rests before the server hears of it, so a run
/// of steps is one write (and one restart, where it's burned in).
const _shiftSettle = Duration(milliseconds: 600);

/// A subtitle shift the server is still to hear of.
typedef _ShiftSave = ({
  _Opened opened,
  String file,
  int index,
  int offsetMs,
  bool burned,
});

/// Which file [playback] plays, as its subtitle shifts know it.
String _fileOf(ActivePlayback playback) =>
    playback.version?.id ?? playback.offline?.mediaId ?? playback.url;

class PlaybackStats {
  const PlaybackStats({
    required this.decoder,
    required this.hardware,
    required this.size,
    required this.fps,
    required this.dropped,
    required this.bufferSeconds,
  });

  final String decoder;
  final bool hardware;
  final String size;
  final String fps;
  final String dropped;
  final double bufferSeconds;
}

/// One [ActivePlayback] as the controller opened it. Each new one (a title, a
/// restarted session, the other form of a ready file) gets its own, so nothing
/// about the last stream carries over, and an [PlayerController._open] that's
/// been overtaken sees it's no longer the one open.
class _Opened {
  _Opened(this.playback, this.profile);

  final ActivePlayback playback;
  final ActiveProfile profile;

  String? get serverId =>
      playback.offline?.serverId ?? playback.work?.server?.id;

  /// The stream's playlist covers the whole title, so every seek is native.
  bool wholeTitle = false;

  /// Where on an adaptive session's ladder libmpv is playing; see ladder.dart.
  LadderSteps? ladder;

  /// The viewer's audio and subtitle are set, once libmpv has listed tracks.
  /// Opening another of the ladder's variants lists them again.
  bool tracksApplied = false;

  /// Its end is reported and its session stopped: nothing more is said of it,
  /// and nothing replaces it.
  bool finished = false;

  /// Where a skip asked for before the file could seek goes once it can.
  int? heldSkipMs;
}

/// The controller's life, apart from which stream is open.
enum _Phase {
  /// Playing, or opening, whatever [PlaybackService.current] holds.
  active,

  /// Moving to another quality: a new session, or another of the ladder's
  /// variants. One move at a time.
  switching,

  /// Ending playback for good.
  closing,

  /// Released. Late callbacks find nothing to do.
  disposed,
}

class PlayerController {
  /// [engine] is media_kit's unless a test stands one in.
  PlayerController({PlayerEngine? engine})
    : _engine = engine ?? MediaKitEngine() {
    _engine.surface?.then(
      (surface) {
        if (!_disposed) surfaceHandle.value = surface.handle;
      },
      onError: (Object failure) {
        if (!_disposed) error.value = '$failure';
      },
    );
    _subscriptions.addAll([
      _engine.stream.position.listen(_onPosition),
      _engine.stream.duration.listen((_) {
        _updateDuration();
        _skipOnceSeekable();
      }),
      _engine.stream.buffer.listen(_onBuffer),
      _engine.stream.playing.listen(_onPlaying),
      _engine.stream.buffering.listen((value) {
        waiting.value = value || restarting.value != null;
        if (!value) {
          _auto.resumed();
          _opened?.ladder?.resumed();
        } else if (restarting.value == null && _engine.state.playing) {
          _auto.stalled();
          _opened?.ladder?.stalled();
        }
      }),
      _engine.stream.completed.listen((done) {
        // A stream on its way out running dry isn't the title ending.
        if (done && restarting.value == null) unawaited(_onEnded());
      }),
      _engine.stream.tracks.listen((tracks) {
        audioTracks.value = tracks.audio
            .where((t) => t.id != 'auto' && t.id != 'no')
            .toList();
        embeddedSubtitles.value = tracks.subtitle
            .where((t) => t.id != 'auto' && t.id != 'no')
            .toList();
        _applyTracks();
      }),
      _engine.stream.error.listen(_onError),
      _engine.stream.audioParams.listen((params) {
        _audioChannels = params.channelCount;
        unawaited(_applyBoost());
      }),
      _engine.stream.width.listen((_) => _onSize()),
      _engine.stream.height.listen((_) => _onSize()),
    ]);
    // Every new playback opens, even at the same address: the service replaces
    // it whole for a new title, session or form.
    _stopWatchingCurrent = effect(() {
      final playing = _service.current.value;
      if (playing == null || identical(playing, _opened?.playback)) return;
      untracked(() => unawaited(_open(playing)));
    });
    _stopFollowingBoost = effect(() {
      _boostHere.value;
      untracked(() => unawaited(_applyBoost()));
    });
    _qualityTimer = Timer.periodic(
      const Duration(seconds: 1),
      (_) => unawaited(_qualityTick()),
    );
    showChrome();
  }

  PlaybackService get _service => getIt<PlaybackService>();
  GraphqlService get _graphql => getIt<GraphqlService>();

  final PlayerEngine _engine;

  /// media_kit's texture, where the picture is one (see video_surface.dart).
  VideoController? get video => _engine.video;

  /// The native picture's surface handle on iOS, once it's ready.
  final surfaceHandle = signal<int?>(null);
  final _subscriptions = <StreamSubscription<dynamic>>[];
  late final void Function() _stopWatchingCurrent;
  late final void Function() _stopFollowingBoost;

  /// What's open, or opening.
  _Opened? _opened;
  _Phase _phase = _Phase.active;
  bool get _disposed => _phase == _Phase.disposed;
  bool get _ending => _phase == _Phase.closing || _disposed;

  /// The open stream may still be replaced: it isn't finished and the player
  /// isn't closing. A restart or quality move landing after that would start a
  /// server session nobody stops.
  bool get _replaceable => !_ending && _opened?.finished == false;

  /// The watch room playing here, if any.
  WatchRoomSync? _room;
  Timer? _idle;
  Timer? _heartbeatTimer;
  Timer? _countdownTimer;
  Timer? _restartTimer;
  Timer? _flashTimer;
  Timer? _runTimer;
  Timer? _statsTimer;
  Timer? _hwCheck;
  Timer? _qualityTimer;
  Timer? _shiftTimer;

  /// Auto's moves between the original and the ladder, one per file so that
  /// leaving the original holds across the sessions it opens.
  AutoQuality _auto = AutoQuality();
  String? _autoFor;

  /// Where playback has really got to, in source time.
  int _reached = 0;

  /// The last place asked for, where a jump is expected.
  int _requested = 0;
  DateTime? _landingUntil;

  final position = signal(0);
  final duration = signal(0);
  final buffered = signal(0);
  final playing = signal(false);

  /// The decoded picture's size, once there's a frame.
  final videoSize = signal<Size?>(null);
  final waiting = signal(true);
  final error = signal('');
  final chromeVisible = signal(true);
  final scrubbing = signal(false);

  /// Where a scrub is pointing, in source time.
  final scrubTarget = signal(0);
  final nextUp = signal<WorkSummary?>(null);
  final countdown = signal<int?>(null);
  final flash = signal<IconData?>(null);

  /// Words beside [flash], for feedback an icon can't give. They stay while
  /// it fades.
  final flashLabel = signal<String?>(null);

  /// The total of a run of skips by the viewer's step, in seconds, while the
  /// scrubber's playhead shows it.
  final seekRun = signal<int?>(null);
  final _run = SeekRun();
  final audioTracks = signal<List<AudioTrack>>(const []);
  final embeddedSubtitles = signal<List<mk.SubtitleTrack>>(const []);
  final subtitleIndex = signal<int?>(null);
  final burned = signal<int?>(null);

  /// The viewer's shift of each subtitle track of the file playing, by index.
  final _shifts = signal<Map<int, int>>(const {});
  String? _shiftsFor;
  _ShiftSave? _unsavedShift;

  /// How far the subtitle track showing is shifted, later when positive.
  late final subtitleShift = computed(
    () => _shifts.value[subtitleIndex.value] ?? 0,
  );

  final audioIndex = signal<int?>(null);
  final infoOpen = signal(false);
  final stats = signal<PlaybackStats?>(null);
  final fullscreen = signal(false);
  final volume = signal(100.0);
  final muted = signal(false);

  /// Source position (ms) a restarted transcode is coming up at.
  final restarting = signal<int?>(null);

  /// The ladder variant playing, for an adaptive session.
  final variant = signal<Variant?>(null);

  /// Throughput while the stream fills its buffer, in bits per second.
  final estimateBps = signal<int?>(null);

  /// The playing edition's recaps, intros, credits and previews.
  late final segments = computed(() {
    final found = _service.current.value?.edition?.segments;
    return [
      if (found != null)
        for (final s in found)
          Span(s.kind, s.startMs, s.endMs, source: s.source),
    ];
  });

  /// Skip what's playing, or play what's next once the credits run to the
  /// end (`lib/ts/segments.ts`).
  late final offer = computed(
    () => offerAt(
      segments.value,
      position.value,
      duration.value,
      hasNext: nextUp.value != null,
    ),
  );

  /// Segments of [_autoSkippedIn] skipped by themselves, by start, so seeking
  /// back into one plays it. A restart of the same edition keeps them.
  final _autoSkipped = <int>{};
  String? _autoSkippedIn;

  /// The marker provider whose segment is on offer to skip, as it named
  /// itself when it answered, to credit beside the button.
  late final markerProvider = computed<({String name, String? url})?>(() {
    final offered = offer.value;
    if (offered == null ||
        offered.next ||
        offered.span.source != GSegmentSource.REMOTE) {
      return null;
    }
    final fetch = _service.current.value?.edition?.segmentFetch;
    final name = fetch?.providerName ?? fetch?.provider;
    return name == null ? null : (name: name, url: fetch?.providerUrl);
  });

  /// What the viewer's skip preferences make of [offer]: skip it now, show
  /// its button, or neither. A guest follows the host, who skips for them.
  late final skipNow = computed(
    () => isGuest.value
        ? null
        : skipAction(
            offer.value,
            getIt<SessionService>().playbackPrefs.value.skip,
            skipped: (span) => _autoSkipped.contains(span.startMs),
          ),
  );

  /// Skips the segment on offer, if there's one to skip. Before the file can
  /// seek, the skip waits for it.
  void skipSegment() {
    final span = offer.value;
    if (span == null || span.next) return;
    if (!_seekable) {
      _opened?.heldSkipMs = span.span.endMs;
      return;
    }
    seekTo(span.span.endMs);
  }

  /// Whether libmpv has the file loaded, so a seek lands. media_kit reports
  /// the start (position 0, no length) the moment it's asked to open a file,
  /// and mpv refuses a seek until the file has loaded: a segment starting at
  /// 0:00 is on offer before then, and a skip sent that early is lost. The
  /// length arrives with the file.
  bool get _seekable => _engine.state.duration > Duration.zero;

  /// Skips what the viewer's preferences skip by themselves, marking it
  /// skipped only once the seek can land, so seeking back into it plays it.
  void _autoSkip() {
    final offered = offer.value;
    if (offered == null ||
        offered.next ||
        !_seekable ||
        skipNow.value != SkipAction.auto) {
      return;
    }
    if (_autoSkipped.add(offered.span.startMs)) skipSegment();
  }

  /// The file has loaded: a skip asked for before then lands now, and one
  /// the preferences make is made.
  void _skipOnceSeekable() {
    final opened = _opened;
    if (opened == null || !_seekable || restarting.value != null) return;
    if (opened.heldSkipMs case final held?) {
      opened.heldSkipMs = null;
      seekTo(held);
      return;
    }
    _autoSkip();
  }

  /// The ladder step playing, by the server's name for it.
  late final stepName = computed(() {
    final playing = variant.value;
    if (playing == null) return null;
    final steps = _service.current.value?.qualities ?? const [];
    return steps.where((q) => q.height == playing.height).firstOrNull?.label ??
        frameLabel(playing.width, playing.height);
  });

  /// What the chip over the picture says: how this is reaching the screen.
  late final routeLabel = computed(() {
    final current = _service.current.value;
    final session = current?.session;
    if (current == null) return '';
    if (session == null) return 'Downloaded';
    final auto = current.quality == QualityChoice.auto;
    if (session.route == GPlaybackRouteKind.OPTIMIZED) return 'Optimized';
    // A remux, or a transcode of the audio alone, still shows the original picture.
    if (session.originalPicture) return auto ? 'Auto · original' : 'Direct';
    if (session.adaptive) {
      final step = stepName.value;
      return step == null ? 'Auto' : 'Auto · $step';
    }
    final pinned = current.quality.bitrateBps;
    return current.qualities
            .where((q) => pinned != null && q.bitrateBps == pinned)
            .firstOrNull
            ?.label ??
        'Transcoding';
  });

  late final isGuest = computed(() {
    final room = _service.current.value?.room;
    return room != null && !room.isHost;
  });

  ActivePlayback? get _current => _service.current.value;

  /// Hold until the encoder has written a playlist. libmpv gives up on the first
  /// failed fetch, with a timeout shorter than the server will hold the request
  /// for. Whatever's still wrong at the deadline is left for libmpv to report.
  /// Answers the master's variants, and whether the playlist is the whole title.
  Future<(List<Variant>, bool)> _awaitPlaylist(_Opened opening) async {
    final master = opening.playback.url;
    final Uri media;
    final List<Variant> variants;
    try {
      final uri = Uri.parse(master);
      final body = (await http.get(uri)).body;
      variants = parseMaster(body, uri);
      final entry = body
          .split('\n')
          .map((line) => line.trim())
          .where((line) => line.isNotEmpty && !line.startsWith('#'))
          .firstOrNull;
      if (entry == null) return (variants, false);
      media = uri.resolve(entry);
    } on Exception {
      return (const <Variant>[], false);
    }
    final deadline = DateTime.now().add(_playlistPatience);
    while (!_stale(opening) && DateTime.now().isBefore(deadline)) {
      try {
        final response = await http
            .get(media)
            .timeout(const Duration(seconds: 20));
        if (response.statusCode == 200) {
          return (variants, response.body.contains('#EXT-X-ENDLIST'));
        }
      } on Exception {
        // Not there yet, or the request was held too long. Both clear up.
      }
      await Future<void>.delayed(const Duration(milliseconds: 500));
    }
    return (variants, false);
  }

  /// [opened] has been overtaken by another playback, or the player is gone.
  bool _stale(_Opened opened) => _disposed || !identical(_opened, opened);

  Future<void> _open(ActivePlayback next) async {
    final opened = _opened = _Opened(
      next,
      _opened?.profile ?? _graphql.tokens.profile,
    );
    // One sync per room, kept across restarts so its sequence numbers carry on.
    if (next.room?.id != _room?.room.id) {
      _room?.dispose();
      _room = switch (next.room) {
        final room? => WatchRoomSync(room, _RoomSide(this)),
        null => null,
      };
    }
    if (next.edition?.id != _autoSkippedIn) {
      _autoSkipped.clear();
      _autoSkippedIn = next.edition?.id;
    }
    batch(() {
      error.value = '';
      waiting.value = true;
      _reached = next.resumeMs;
      _requested = next.resumeMs;
      _landingUntil = DateTime.now().add(_landingPatience);
      position.value = next.resumeMs;
      subtitleIndex.value = next.subtitleIndex;
      burned.value = next.burnedSubtitle;
      audioIndex.value = next.audioStream;
      variant.value = null;
      // A restart of the same file keeps what the viewer has moved since.
      final file = _fileOf(next);
      if (file != _shiftsFor) {
        _shiftsFor = file;
        _shifts.value = {
          ...next.subtitleOffsets,
          for (final track
              in next.session?.subtitles ?? const <DeliveredSubtitle>[])
            if (track.offsetMs != 0) track.index: track.offsetMs,
        };
      }
    });
    final title = next.version?.id ?? next.url;
    if (title != _autoFor) {
      _autoFor = title;
      _auto = AutoQuality();
    }
    _auto.settle();
    if (next.transcoding) {
      // A transcode's playlist grows as it encodes, which ffmpeg would take for
      // a live stream and join at the edge; its time zero is where to start.
      await _engine.setProperty('demuxer-lavf-o', 'live_start_index=0');
      await _engine.setProperty('force-seekable', 'yes');
    } else {
      await _engine.setProperty('demuxer-lavf-o', '');
      await _engine.setProperty('force-seekable', 'no');
    }
    await _engine.setProperty(
      'network-timeout',
      next.transcoding ? _segmentPatience : '5',
    );
    // SurfaceTexture's conversion knows nothing of PQ or HLG: HDR has to come
    // back to libmpv as frames for its tone-mapping.
    if (Platform.isAndroid && androidVo.isEmpty) {
      await _engine.setProperty(
        'hwdec',
        next.hdrPicture ? 'mediacodec-copy' : 'auto-safe',
      );
    }
    if (_engine.surface case final pending?) {
      final surface = await pending;
      await surface.hdr(next.hdrPicture);
      await VideoSurface.activateAudio();
      if (_stale(opened)) return;
    }
    if (next.transcoding) {
      // The server has dropped whatever's playing by now, and an encoder can
      // take longer to start than libmpv has left in its buffer. Hold the last
      // frame meanwhile, with the timeline on where this stream will start.
      batch(() {
        restarting.value ??= next.resumeMs;
        buffered.value = 0;
      });
      if (_engine.state.playing) await _engine.pause();
      final (variants, whole) = await _awaitPlaylist(opened);
      if (_stale(opened)) return;
      opened.wholeTitle = whole;
      if (next.session!.adaptive && variants.length > 1) {
        final ladder = LadderSteps(
          variants,
          LadderSteps.pick(variants, _service.measuredBps),
        );
        opened.ladder = ladder;
        variant.value = variants[ladder.at];
      }
    }
    // A linear transcode already starts at the resume point; everything else
    // seeks to it.
    final local = next.resumeMs - next.offsetMs;
    await _engine.open(
      Media(
        variant.value?.uri.toString() ?? next.url,
        start: local > 1000 ? Duration(milliseconds: local) : null,
      ),
    );
    // A restarted transcode's time zero is its target, so source time is right
    // again from here.
    if (restarting.value != null) restarting.value = null;
    _auto.settle();
    _updateDuration();
    if (next.work != null) {
      unawaited(
        _service.nextSibling(next.work!).then((item) {
          if (!_disposed) nextUp.value = item;
        }),
      );
    }
    _room?.follow();
    _hwCheck?.cancel();
    _hwCheck = Timer(const Duration(seconds: 4), _checkDecoder);
  }

  /// The measurement said hardware and libmpv fell back: believe libmpv, so the
  /// next choice between versions knows better.
  Future<void> _checkDecoder() async {
    final video = _current?.version?.probe.video;
    final probe = getIt<DecoderProbeService>();
    final profile = probe.profile.value;
    if (video == null || profile == null || _disposed) return;
    if (profile.tierOf(video) != DecodeTier.hardware) return;
    final used = await _engine.getProperty('hwdec-current');
    if (used == 'no') {
      debugPrint(
        'hardware decode fell back to software for ${video.codec} ${video.height}p',
      );
      unawaited(probe.noteSoftwareFallback(profile.withoutHardware(video)));
    }
  }

  void _updateDuration() {
    final current = _current;
    if (current == null) return;
    // A transcode's growing duration would make the timeline creep; the
    // runtime is the real length.
    final own = _engine.state.duration.inMilliseconds;
    if (!current.transcoding) {
      // Reopening reads as no length at all until the new stream has one, and
      // the timeline shouldn't collapse under whoever just seeked on it.
      if (own > 0 || (restarting.value == null && _landingUntil == null)) {
        duration.value = own;
      }
      return;
    }
    // This file's own length first: versions of an edition can differ.
    final known =
        current.version?.probe.durationMs ??
        current.edition?.runtimeMs ??
        current.work?.runtimeMs ??
        0;
    duration.value = known > 0 ? known : current.offsetMs + own;
  }

  int get _sourceTime => restarting.value ?? _reached;

  /// A resume reads as the start of the file until it lands, and leaving then
  /// would lose the viewer's place. It gets a while, in case it never does.
  bool _isStillLanding(int at) {
    final until = _landingUntil;
    if (until == null) return false;
    if (isFarFrom(at, _requested) && DateTime.now().isBefore(until)) {
      return true;
    }
    _landingUntil = null;
    return false;
  }

  void _onPosition(Duration value) {
    if (restarting.value != null || scrubbing.value) return;
    final at = (_current?.offsetMs ?? 0) + value.inMilliseconds;
    final falseEnd = isFalseEnd(
      streamMs: value.inMilliseconds,
      streamLengthMs: _engine.state.duration.inMilliseconds,
      atMs: at,
      reachedMs: _reached,
      requestedMs: _requested,
    );
    if (falseEnd || _isStillLanding(at)) return;
    _reached = at;
    position.value = at;
    final offered = offer.value;
    // The mini player has no room for the countdown; the next episode still
    // follows once this one ends.
    if (offered != null &&
        offered.next &&
        _autoplayNext &&
        !_service.minimized.value &&
        countdown.value == null &&
        _countdownTimer == null &&
        _engine.state.playing) {
      _startCountdown();
    }
    _autoSkip();
  }

  void _onBuffer(Duration value) {
    if (restarting.value != null) return;
    buffered.value = (_current?.offsetMs ?? 0) + value.inMilliseconds;
  }

  void _onPlaying(bool isPlaying) {
    playing.value = isPlaying;
    _heartbeatTimer?.cancel();
    if (isPlaying) {
      unawaited(_report(GPlaybackState.PLAYING));
      _heartbeatTimer = Timer.periodic(
        _heartbeat,
        (_) => unawaited(_report(GPlaybackState.PLAYING)),
      );
      _room?.send(GWatchRoomAction.PLAY);
      showChrome();
    } else if (_opened?.finished == false && restarting.value == null) {
      unawaited(_report(GPlaybackState.PAUSED));
      _room?.send(GWatchRoomAction.PAUSE);
      showChrome();
    }
  }

  void _onSize() {
    final width = _engine.state.width;
    final height = _engine.state.height;
    videoSize.value = width != null && height != null && width > 0 && height > 0
        ? Size(width.toDouble(), height.toDouble())
        : null;
  }

  void _onError(String message) {
    // mpv plays on without the filters it couldn't build.
    if (_boostChannels != null && message.startsWith('Audio filter')) {
      _boostRefused();
      return;
    }
    debugPrint('player: $message');
    // libmpv reports recoverable things here too, like a hardware decoder it
    // then falls back from. It also still calls itself playing when a stream
    // has failed to open, so that has to be picked out by name.
    final state = _engine.state;
    if (state.duration > Duration.zero || state.position > Duration.zero) {
      return;
    }
    if (!state.playing || message.startsWith('Failed to open')) {
      error.value = 'This stream couldn’t be played.';
      waiting.value = false;
    }
  }

  bool _ownsProgress(_Opened opened) {
    final profile = opened.profile;
    final offline = opened.playback.offline;
    return profile.userId != null &&
        profile == _graphql.tokens.profile &&
        (offline == null || offline.accountId == profile.userId);
  }

  Future<void> _report(GPlaybackState state) async {
    final opened = _opened;
    final work = opened?.playback.work;
    if (opened == null ||
        work == null ||
        restarting.value != null ||
        !_ownsProgress(opened)) {
      return;
    }
    final profile = opened.profile;
    final serverId = opened.serverId;
    final positionMs = _sourceTime < 0 ? 0 : _sourceTime;
    final watch = getIt<WatchStateService>();
    final previous =
        watch.overrideFor(work.id) ?? work.userData ?? const WatchData();
    watch.set(work.id, previous.copyWith(positionMs: positionMs));
    final downloads = getIt<DownloadsService>();
    if (opened.playback.offline != null) {
      downloads.recordProgress(
        work.id,
        positionMs: positionMs,
        profile: profile,
        serverId: serverId,
      );
    }
    try {
      if (serverId != null && work.server == null) {
        throw const ServerUnreachable();
      }
      final data = await _graphql.run(
        GReportProgressReq(
          (b) => b
            ..context = profileRequest(profile)
            ..vars.id = work.id
            ..vars.position = positionMs
            ..vars.state = state,
        ),
        server: work.server,
      );
      if (!_ownsProgress(opened)) return;
      final answer = data.reportProgress;
      watch.set(
        work.id,
        WatchData(
          played: answer.played,
          positionMs: answer.positionMs,
          favorite: answer.favorite,
        ),
      );
      if (state == GPlaybackState.STOPPED &&
          getIt.isRegistered<WatchSyncService>()) {
        getIt<WatchSyncService>().scheduleSync();
      }
    } on Exception {
      // Carried to the server once it's back; see DownloadsService.
      if (!_ownsProgress(opened)) return;
      downloads.queueProgress(
        work.id,
        positionMs: positionMs,
        profile: profile,
        serverId: serverId,
      );
    }
  }

  Future<void> _finish() async {
    final opened = _opened;
    if (opened == null || opened.finished) return;
    opened.finished = true;
    _heartbeatTimer?.cancel();
    await _report(GPlaybackState.STOPPED);
    await _service.stopSession(
      opened.playback.session?.sessionId,
      server: opened.playback.server,
    );
  }

  /// Ends playback, from the full player or the mini one.
  Future<void> close() async {
    if (_ending) return;
    _phase = _Phase.closing;
    _restartTimer?.cancel();
    await leaveFullscreen();
    await _finish();
    _service.closed();
  }

  /// Holds the last picture, silently, once playback has ended but the player
  /// is still on its way off screen.
  void freeze() => unawaited(_engine.pause());

  /// Ends what's playing so another title can take its place.
  Future<void> handOver() async {
    cancelCountdown();
    _restartTimer?.cancel();
    _room?.dispose();
    _room = null;
    await _finish();
    if (_engine.state.playing) await _engine.pause();
    batch(() {
      nextUp.value = null;
      restarting.value = null;
    });
  }

  /// Off to the mini player, which has room for none of the full one's extras.
  void onMinimize() {
    cancelCountdown();
    if (infoOpen.value) toggleInfo();
    unawaited(leaveFullscreen());
  }

  Future<void> _onEnded() async {
    final opened = _opened;
    if (opened == null || opened.finished) return;
    final current = opened.playback;
    // libmpv reports a stream it lost the same way, so a server or network going
    // away mid-film would otherwise mark it watched and close the player.
    if (endedEarly(lengthMs: duration.value, reachedMs: _sourceTime)) {
      batch(() {
        error.value = _streamLost;
        waiting.value = false;
      });
      return;
    }
    if (current.nextParts.isNotEmpty) {
      await _finish();
      if (await _service.playNextPart()) return;
    }
    final work = current.work;
    if (work != null && _ownsProgress(opened)) {
      final profile = opened.profile;
      final serverId = opened.serverId;
      // The server infers completion from progress, but only with a known runtime.
      final watch = getIt<WatchStateService>();
      final previous =
          watch.overrideFor(work.id) ?? work.userData ?? const WatchData();
      watch.set(work.id, previous.copyWith(played: true));
      getIt<DownloadsService>().recordProgress(
        work.id,
        positionMs: 0,
        played: true,
        profile: profile,
        serverId: serverId,
      );
      try {
        if (serverId != null && work.server == null) {
          throw const ServerUnreachable();
        }
        await _graphql.run(
          GMarkPlayedReq(
            (b) => b
              ..context = profileRequest(profile)
              ..vars.id = work.id,
          ),
          server: work.server,
        );
      } on Exception {
        if (_ownsProgress(opened)) {
          getIt<DownloadsService>().queueProgress(
            work.id,
            positionMs: 0,
            played: true,
            profile: profile,
            serverId: serverId,
          );
        }
      }
    }
    if (nextUp.value != null && _autoplayNext) {
      await playNext();
    } else {
      await close();
    }
  }

  /// Whether the viewer wants the next episode or track to follow on its own.
  bool get _autoplayNext =>
      getIt<SessionService>().playbackPrefs.peek().autoplayNext;

  Future<void> playNext() async {
    final target = nextUp.value;
    cancelCountdown();
    if (target == null) return close();
    await _finish();
    nextUp.value = null;
    if (!await _service.playNextWork(target)) await close();
  }

  void _startCountdown() {
    countdown.value = 10;
    _countdownTimer = Timer.periodic(const Duration(seconds: 1), (_) {
      final left = (countdown.value ?? 1) - 1;
      countdown.value = left;
      if (left <= 0) unawaited(playNext());
    });
  }

  void cancelCountdown() {
    _countdownTimer?.cancel();
    _countdownTimer = null;
    countdown.value = null;
  }

  // ---- controls ---------------------------------------------------------

  void toggle() {
    if (isGuest.value || restarting.value != null) return;
    unawaited(_engine.playOrPause());
    showChrome();
  }

  /// Stops where it is, as leaving it in the background does. A guest follows
  /// the host, so it has nothing to pause.
  void pause() {
    if (isGuest.value) return;
    unawaited(_engine.pause());
  }

  void seekTo(int ms) {
    final current = _current;
    if (current == null || isGuest.value) return;
    _seekMedia(ms);
    showChrome();
  }

  void skip(int deltaMs) => seekTo(_sourceTime + deltaMs);

  /// A skip by the viewer's step, from a button, a key or a double tap: only
  /// these count toward [seekRun]. Scrubbing, chapters, a remote and the
  /// picture-in-picture window seek without it.
  void skipByStep({required bool forward}) {
    final current = _current;
    if (current == null || isGuest.value) return;
    final step = _service.skipStep.value * (forward ? 1 : -1);
    skip(step * 1000);
    seekRun.value = _run.add(step);
    _runTimer?.cancel();
    _runTimer = Timer(SeekRun.hold, _endRun);
  }

  void _endRun() {
    _runTimer?.cancel();
    _run.end();
    seekRun.value = null;
  }

  /// Within what's buffered a seek is native. Before a transcode's offset or
  /// past its buffer, a new session starting at the target beats waiting for
  /// ffmpeg to get there.
  void _seekMedia(int ms) {
    final current = _current!;
    final opened = _opened!;
    final limit = duration.value > 0 ? duration.value : ms;
    final target = ms.clamp(0, limit);
    position.value = target;
    _requested = target;
    _reached = target;
    _landingUntil = null;
    final local = target - current.offsetMs;
    final buffered = local >= 0 && local <= _engine.state.buffer.inMilliseconds;
    final reachable =
        !current.transcoding || buffered || (local >= 0 && opened.wholeTitle);
    if (reachable) {
      _restartTimer?.cancel();
      if (restarting.value == null) {
        _auto.settle();
        opened.ladder?.settle();
        unawaited(_engine.seek(Duration(milliseconds: local)));
        _room?.send(
          _engine.state.playing
              ? GWatchRoomAction.SEEK
              : GWatchRoomAction.PAUSE,
        );
      } else {
        _restartAt(target);
      }
      return;
    }
    _restartAt(target);
  }

  /// Debounced so a run of skips or a drag opens one session, not several.
  void _restartAt(int target) {
    batch(() {
      restarting.value = target;
      waiting.value = true;
    });
    _restartTimer?.cancel();
    _restartTimer = Timer(const Duration(milliseconds: 350), () async {
      if (!_replaceable) return;
      _heartbeatTimer?.cancel();
      final ok = await _service.restart(positionMs: target);
      if (!ok) {
        batch(() {
          restarting.value = null;
          waiting.value = false;
          // Nothing's left playing to report this when it runs out.
          if (_engine.state.completed) error.value = _streamLost;
        });
      }
    });
  }

  /// A new session can pick up where a lost one stopped. A download has none to
  /// start.
  bool get canRetry {
    final current = _current;
    return current != null &&
        current.session != null &&
        current.version != null;
  }

  void retry() {
    final at = _sourceTime;
    error.value = '';
    _restartAt(at);
  }

  void startScrub(int ms) {
    if (isGuest.value) return;
    // The playhead follows the finger now, not a run's total.
    _endRun();
    scrubTarget.value = ms;
    scrubbing.value = true;
    showChrome();
  }

  void moveScrub(int ms) {
    scrubTarget.value = ms;
    position.value = ms;
  }

  void endScrub() {
    if (!scrubbing.value) return;
    scrubbing.value = false;
    seekTo(scrubTarget.value);
  }

  void showChrome() {
    chromeVisible.value = true;
    _idle?.cancel();
    _idle = Timer(_chromeIdle, () {
      // The scrubber stays up until a run's bubble has settled back.
      if (seekRun.value != null) {
        showChrome();
      } else if (_engine.state.playing && !scrubbing.value && !infoOpen.value) {
        chromeVisible.value = false;
      }
    });
  }

  void toggleChrome() {
    if (chromeVisible.value) {
      _idle?.cancel();
      chromeVisible.value = false;
    } else {
      showChrome();
    }
  }

  void pulse(IconData icon, {String? label}) {
    batch(() {
      flash.value = icon;
      flashLabel.value = label;
    });
    _flashTimer?.cancel();
    _flashTimer = Timer(
      Duration(milliseconds: label == null ? 500 : 1200),
      () => flash.value = null,
    );
  }

  Future<void> setVolume(double value) async {
    volume.value = value.clamp(0, 100).toDouble();
    muted.value = false;
    await _engine.setVolume(volume.value);
  }

  Future<void> toggleMute() async {
    muted.value = !muted.value;
    await _engine.setVolume(muted.value ? 0 : volume.value);
  }

  Future<void> toggleFullscreen() async {
    fullscreen.value = !fullscreen.value;
    if (isDesktop) {
      await windowManager.setFullScreen(fullscreen.value);
    } else {
      await SystemChrome.setEnabledSystemUIMode(
        fullscreen.value
            ? SystemUiMode.immersiveSticky
            : SystemUiMode.edgeToEdge,
      );
    }
  }

  /// A phone's picture takes the whole screen sideways, with the system's
  /// bars away; upright, the bars stay over the page under the picture.
  Future<void> setImmersive(bool immersive) async {
    if (isDesktop) return;
    fullscreen.value = immersive;
    await SystemChrome.setEnabledSystemUIMode(
      immersive ? SystemUiMode.immersiveSticky : SystemUiMode.edgeToEdge,
    );
  }

  /// The way the viewer has held the player, whatever the device's rotation
  /// says; null follows the device, auto-rotate or the system's rotate
  /// button. It outlives the mini player, which lets the app turn freely.
  final heldOrientation = signal<Orientation?>(null);

  Future<void> holdOrientation(Orientation? orientation) async {
    heldOrientation.value = orientation;
    _endTurn();
    await applyOrientation();
  }

  /// Where the fullscreen buttons have turned the player against the device,
  /// until the phone is held that way.
  Orientation? _turning;

  /// The fullscreen buttons. With the rotation held, this moves the hold.
  /// Otherwise the turn lets go once the phone is held that way and turns by
  /// itself, so auto-rotate carries on; where that can't be known, or the
  /// phone doesn't rotate by itself, the turn stays until turned back.
  Future<void> turn(Orientation to) async {
    if (heldOrientation.value != null) return holdOrientation(to);
    _turning = to;
    await applyOrientation();
    await DeviceTurn.watch((held, autoRotate) {
      if (_turning == null || held != _turning || !autoRotate) return;
      _endTurn();
      unawaited(applyOrientation());
    });
  }

  void _endTurn() {
    _turning = null;
    unawaited(DeviceTurn.unwatch());
  }

  Future<void> applyOrientation() async {
    if (isDesktop) return;
    await SystemChrome.setPreferredOrientations(switch (heldOrientation.value ??
        _turning) {
      Orientation.portrait => const [DeviceOrientation.portraitUp],
      Orientation.landscape => const [
        DeviceOrientation.landscapeLeft,
        DeviceOrientation.landscapeRight,
      ],
      null => const [],
    });
  }

  Future<void> leaveFullscreen() async {
    if (isDesktop) {
      if (fullscreen.value) await windowManager.setFullScreen(false);
    } else {
      _endTurn();
      await SystemChrome.setEnabledSystemUIMode(SystemUiMode.edgeToEdge);
      await SystemChrome.setPreferredOrientations(const []);
    }
    fullscreen.value = false;
  }

  // ---- tracks -----------------------------------------------------------

  void _applyTracks() {
    final opened = _opened;
    if (opened == null || opened.tracksApplied) return;
    final current = opened.playback;
    if (audioTracks.value.isEmpty && embeddedSubtitles.value.isEmpty) return;
    opened.tracksApplied = true;
    if (!current.transcoding) {
      final audio = current.audioStream;
      if (audio != null) unawaited(_selectEmbeddedAudio(audio));
    }
    unawaited(_applySubtitle(subtitleIndex.value));
  }

  Future<void> _selectEmbeddedAudio(int index) async {
    for (final track in audioTracks.value) {
      // libmpv numbers each type's tracks from 1, in container order.
      if (track.id == '${index + 1}') {
        await _engine.setAudioTrack(track);
        return;
      }
    }
  }

  Future<void> _applySubtitle(int? index) async {
    final current = _current;
    if (current == null) return;
    await _setSubDelay(index == null ? 0 : _shifts.peek()[index] ?? 0);
    if (index == null || burned.value == index) {
      await _engine.setSubtitleTrack(mk.SubtitleTrack.no());
      return;
    }
    if (current.offline != null) {
      final subtitle = current.offline!.subtitles
          .where((s) => s.index == index)
          .firstOrNull;
      final path = subtitle == null
          ? null
          : await getIt<DownloadsService>().localSubtitlePath(
              current.offline!,
              subtitle,
            );
      if (path != null) {
        await _engine.setSubtitleTrack(
          mk.SubtitleTrack.uri(
            path,
            title: subtitle!.title,
            language: subtitle.language,
          ),
        );
      }
      return;
    }
    final choice = current.subtitleTracks
        .where((t) => t.index == index)
        .firstOrNull;
    // On direct play the container's own tracks are right there, styling and
    // bitmaps intact.
    if (!current.transcoding && choice?.streamIndex != null) {
      for (final track in embeddedSubtitles.value) {
        if (track.id == '${choice!.streamIndex! + 1}') {
          await _engine.setSubtitleTrack(track);
          return;
        }
      }
    }
    final delivered = current.session?.subtitles
        .where((s) => s.index == index)
        .firstOrNull;
    if (delivered != null) {
      await _engine.setSubtitleTrack(
        mk.SubtitleTrack.uri(
          delivered.url,
          title: delivered.title,
          language: delivered.language,
        ),
      );
    }
  }

  /// A subtitle to show. Only a transcode ever needs the server's help, and only
  /// for a track it can't deliver as text.
  Future<void> chooseSubtitle(int? index) async {
    subtitleIndex.value = index;
    final current = _current;
    if (current == null) return;
    final choice = index == null
        ? null
        : current.subtitleTracks.where((t) => t.index == index).firstOrNull;
    final needsBurn =
        current.transcoding &&
        choice != null &&
        !(current.session?.subtitles.any((s) => s.index == index) ?? false);
    if (needsBurn) {
      burned.value = index;
      await _replaceStream(burn: index);
      return;
    }
    if (burned.value != null) {
      burned.value = null;
      await _replaceStream(clearBurn: true);
    }
    await _applySubtitle(index);
  }

  Future<void> chooseAudio(int index) async {
    audioIndex.value = index;
    final current = _current;
    if (current == null) return;
    if (current.transcoding) {
      await _replaceStream(audio: index);
    } else {
      await _selectEmbeddedAudio(index);
    }
  }

  /// The same place in a stream the server makes differently.
  Future<bool> _replaceStream({
    int? burn,
    bool clearBurn = false,
    int? audio,
    QualityChoice? quality,
    bool? leftOriginal,
  }) async {
    if (!_replaceable) return false;
    final at = _sourceTime;
    restarting.value = at;
    _heartbeatTimer?.cancel();
    final ok = await _service.restart(
      positionMs: at,
      burn: burn,
      clearBurn: clearBurn,
      audio: audio,
      quality: quality,
      leftOriginal: leftOriginal,
    );
    if (!ok) restarting.value = null;
    return ok;
  }

  // ---- subtitle timing --------------------------------------------------

  /// libmpv shifts every track it draws, embedded, sidecar, downloaded or
  /// fetched, by `sub-delay`.
  Future<void> _setSubDelay(int ms) =>
      _engine.setProperty('sub-delay', '${ms / 1000}');

  /// Moves the subtitle track showing [steps] steps later, or earlier when
  /// negative.
  void nudgeSubtitles(int steps) =>
      setSubtitleShift(subtitleShift.peek() + steps * subtitleStepMs);

  /// Shifts the subtitle track showing by [ms], later when positive. libmpv
  /// moves its track at once; a burned-in one is redrawn by a new session
  /// once the viewer stops moving it. The shift is the viewer's own, kept on
  /// the server for every device and never sent to a watch room.
  void setSubtitleShift(int ms) {
    final opened = _opened;
    final index = subtitleIndex.peek();
    if (opened == null || index == null) return;
    final shift = clampSubtitleShift(ms);
    if (shift == (_shifts.peek()[index] ?? 0)) return;
    _shifts.value = {..._shifts.peek(), index: shift};
    final isBurned = burned.peek() == index;
    if (!isBurned) unawaited(_setSubDelay(shift));
    final file = _fileOf(opened.playback);
    final previous = _unsavedShift;
    if (previous != null &&
        (previous.index != index || previous.file != file)) {
      unawaited(_saveShift(previous));
    }
    _unsavedShift = (
      opened: opened,
      file: file,
      index: index,
      offsetMs: shift,
      burned: isBurned,
    );
    _shiftTimer?.cancel();
    _shiftTimer = Timer(_shiftSettle, _settleShift);
  }

  void _settleShift() {
    final pending = _unsavedShift;
    _unsavedShift = null;
    if (pending != null) unawaited(_saveShift(pending));
  }

  /// Tells the server, on the one the file is from, and plays what it kept. A
  /// download keeps the shift too, and tells the server once it's back.
  Future<void> _saveShift(_ShiftSave save) async {
    final opened = save.opened;
    final playback = opened.playback;
    if (!_ownsProgress(opened)) return;
    final mediaId = playback.version?.id ?? playback.offline?.mediaId;
    var kept = save.offsetMs;
    var saved = false;
    if (mediaId != null) {
      try {
        if (opened.serverId != null && playback.server == null) {
          throw const ServerUnreachable();
        }
        final data = await _graphql.run(
          GSetSubtitleOffsetReq(
            (b) => b
              ..context = profileRequest(opened.profile)
              ..vars.media = mediaId
              ..vars.index = save.index
              ..vars.offsetMs = save.offsetMs,
          ),
          server: playback.server,
        );
        kept = data.setSubtitleOffset;
        saved = true;
      } on SessionExpired {
        return;
      } on Exception catch (error) {
        // A download's shift waits for the server; see DownloadsService.
        if (playback.offline == null) {
          getIt<ToastService>().show('$error', kind: ToastKind.error);
        }
      }
    }
    if (playback.offline case final item? when _ownsProgress(opened)) {
      getIt<DownloadsService>().recordSubtitleShift(
        item,
        save.index,
        kept,
        profile: opened.profile,
        saved: saved,
      );
    }
    if (_disposed || _shiftsFor != save.file) return;
    final showing = subtitleIndex.peek() == save.index;
    if (kept != save.offsetMs && _shifts.peek()[save.index] == save.offsetMs) {
      _shifts.value = {..._shifts.peek(), save.index: kept};
      if (showing && burned.peek() != save.index) {
        unawaited(_setSubDelay(kept));
      }
    }
    if (saved && save.burned && showing && burned.peek() == save.index) {
      await _replaceStream();
    }
  }

  // ---- dialogue boost ---------------------------------------------------

  /// libmpv shapes the sound for dialogue boost, rather than the server.
  late final _boostHere = computed(
    () =>
        getIt<SessionService>().playbackPrefs.value.dialogueBoost &&
        !(_service.current.value?.session?.dialogueBoost ?? false),
  );

  /// The playing audio's channels, as decoded.
  int? _audioChannels;

  /// The channels the boost's filter in `af` is built for; null while off.
  int? _boostChannels;

  /// Boost by the playing track's channels, or take the filter off. libmpv
  /// decodes to PCM throughout, so there's always sound to filter.
  Future<void> _applyBoost() async {
    if (_disposed) return;
    final channels = _audioChannels ?? 0;
    final wanted = _boostHere.peek() && !_service.boostOnServer && channels > 0
        ? channels
        : null;
    if (wanted == _boostChannels) return;
    _boostChannels = wanted;
    await _engine.setProperty(
      'af',
      wanted == null ? '' : dialogueBoostFilter(wanted),
    );
  }

  /// This libmpv's FFmpeg lacks a filter the boost needs: the server boosts
  /// from here on, starting with this stream where it was.
  void _boostRefused() {
    debugPrint('dialogue boost: libmpv refused its filters; the server boosts');
    _service.boostOnServer = true;
    _boostChannels = null;
    unawaited(_engine.setProperty('af', ''));
    if (canRetry) unawaited(_replaceStream());
  }

  /// The viewer's dialogue boost, on every device until they turn it off.
  /// Where the server shapes the sound, the stream restarts where it was.
  Future<void> setDialogueBoost(bool on) async {
    final session = getIt<SessionService>();
    final before = session.playbackPrefs.peek();
    if (before.dialogueBoost == on) return;
    session.playbackPrefs.value = before.withDialogueBoost(on);
    final data = await getIt<ToastService>().attempt(
      () => _graphql.run(
        GSetPlaybackPreferencesReq((b) => b.vars.input.dialogueBoost = on),
      ),
    );
    session.playbackPrefs.value = data == null
        ? before
        : PlaybackPrefs.fromFields(data.setPlaybackPreferences);
    final playing = _current?.session;
    if (_service.boostOnServer &&
        canRetry &&
        playing != null &&
        playing.dialogueBoost != session.playbackPrefs.peek().dialogueBoost) {
      await _replaceStream();
    }
  }

  // ---- quality ----------------------------------------------------------

  /// Kept for this device, and played from here on.
  Future<void> setQuality(QualityChoice next) async {
    unawaited(_service.rememberQuality(next));
    if (next == _current?.quality) return;
    await _switch(() => _replaceStream(quality: next));
  }

  /// One quality move at a time, and none once the stream is finished or the
  /// player is closing.
  Future<void> _switch(Future<void> Function() move) async {
    if (_phase != _Phase.active || !_replaceable) return;
    _phase = _Phase.switching;
    try {
      await move();
    } finally {
      if (_phase == _Phase.switching) _phase = _Phase.active;
    }
  }

  /// Auto's moves, once a second. Between the original and the ladder is a new
  /// session; along the ladder, another of this session's variants.
  Future<void> _qualityTick() async {
    final current = _current;
    if (_disposed || current == null || current.session == null) return;
    await _sampleBandwidth();
    if (current.quality != QualityChoice.auto || current.room != null) return;
    if (_phase != _Phase.active ||
        !_replaceable ||
        restarting.value != null ||
        !_engine.state.playing) {
      return;
    }
    final session = current.session!;
    // Once the original has been left, a session that still isn't a ladder had
    // none to give.
    if (!session.adaptive && !current.leftOriginal && _auto.struggling()) {
      _auto.leftOriginal();
      await _changeQuality(
        leftOriginal: true,
        message: 'Lowered the quality to keep up with your connection',
      );
    } else if (session.adaptive &&
        current.leftOriginal &&
        _auto.recovered(
          estimateBps.value,
          session.decision?.source.bitrateBps,
        )) {
      await _changeQuality(
        leftOriginal: false,
        message: 'Back to the original quality',
      );
    } else if (_opened?.ladder?.next(estimateBps.value) case final to?) {
      await _switch(() => _stepTo(to));
    }
  }

  Future<void> _changeQuality({
    required bool leftOriginal,
    required String message,
  }) => _switch(() async {
    if (await _replaceStream(leftOriginal: leftOriginal)) {
      getIt<ToastService>().show(message);
    }
  });

  /// libmpv's input rate, taken only while the buffer is filling: once it's
  /// full the stream is read as fast as it plays, which says nothing of the
  /// connection. Before anything has arrived it's the server starting up.
  Future<void> _sampleBandwidth() async {
    final Object? state;
    try {
      state = jsonDecode(await _engine.getProperty('demuxer-cache-state'));
    } on FormatException {
      return;
    }
    if (state is! Map<String, dynamic>) return;
    final rate = state['raw-input-rate'];
    final forward = state['fw-bytes'];
    if (rate is! num || forward is! num || state['idle'] == true) return;
    if (forward <= 0 || forward >= bufferBytes * 0.9) return;
    final sample = (rate * 8).round();
    final previous = estimateBps.value;
    final next = previous == null
        ? sample
        : (previous * 0.7 + sample * 0.3).round();
    estimateBps.value = next;
    _service.measuredBps = next;
  }

  /// Reopen at another of the ladder's variants, at the same place.
  Future<void> _stepTo(int index) async {
    final opened = _opened;
    final ladder = opened?.ladder;
    if (opened == null || ladder == null) return;
    final at = _sourceTime;
    final next = ladder.variants[index];
    batch(() {
      restarting.value = at;
      waiting.value = true;
      variant.value = next;
    });
    _requested = at;
    _reached = at;
    _landingUntil = DateTime.now().add(_landingPatience);
    opened.tracksApplied = false;
    await _engine.open(
      Media(next.uri.toString(), start: Duration(milliseconds: at)),
    );
    if (!_disposed) {
      restarting.value = null;
      _auto.settle();
      ladder.settle();
    }
  }

  // ---- playback info ----------------------------------------------------

  void toggleInfo() {
    infoOpen.value = !infoOpen.value;
    _statsTimer?.cancel();
    if (infoOpen.value) {
      unawaited(_tickStats());
      _statsTimer = Timer.periodic(
        const Duration(seconds: 1),
        (_) => unawaited(_tickStats()),
      );
    } else {
      showChrome();
    }
  }

  Future<void> _tickStats() async {
    if (_disposed) return;
    final decoder = await _engine.getProperty('hwdec-current');
    final fps = await _engine.getProperty('estimated-vf-fps');
    final vo = await _engine.getProperty('frame-drop-count');
    final dec = await _engine.getProperty('decoder-frame-drop-count');
    final width = _engine.state.width;
    final height = _engine.state.height;
    final ahead = (buffered.value - position.value) / 1000;
    stats.value = PlaybackStats(
      decoder: decoder.isEmpty || decoder == 'no' ? 'Software' : decoder,
      hardware: decoder.isNotEmpty && decoder != 'no',
      size: width != null && height != null ? '$width×$height' : '—',
      fps: double.tryParse(fps)?.toStringAsFixed(2) ?? '—',
      dropped:
          '${vo.isEmpty ? 0 : vo} output, ${dec.isEmpty ? 0 : dec} decoder',
      bufferSeconds: ahead < 0 ? 0 : ahead,
    );
  }

  // ---- keyboard ---------------------------------------------------------

  KeyEventResult onKey(KeyEvent event) {
    if (event is KeyUpEvent) return KeyEventResult.ignored;
    final key = event.logicalKey;
    void Function()? action;
    if (key == LogicalKeyboardKey.space || key == LogicalKeyboardKey.keyK) {
      action = toggle;
    } else if (key == LogicalKeyboardKey.arrowLeft ||
        key == LogicalKeyboardKey.keyJ) {
      action = () => skipByStep(forward: false);
    } else if (key == LogicalKeyboardKey.arrowRight ||
        key == LogicalKeyboardKey.keyL) {
      action = () => skipByStep(forward: true);
    } else if (key == LogicalKeyboardKey.arrowUp) {
      action = () => unawaited(setVolume(volume.value + 5));
    } else if (key == LogicalKeyboardKey.arrowDown) {
      action = () => unawaited(setVolume(volume.value - 5));
    } else if (key == LogicalKeyboardKey.keyM) {
      action = () => unawaited(toggleMute());
    } else if (key == LogicalKeyboardKey.keyF) {
      action = () => unawaited(toggleFullscreen());
    } else if (key == LogicalKeyboardKey.keyN) {
      action = () {
        if (nextUp.value != null) unawaited(playNext());
      };
    } else if (key == LogicalKeyboardKey.keyS) {
      action = () {
        if (!isGuest.value) skipSegment();
      };
    } else if (key == LogicalKeyboardKey.keyG ||
        key == LogicalKeyboardKey.keyH) {
      if (subtitleIndex.value == null) return KeyEventResult.ignored;
      nudgeSubtitles(key == LogicalKeyboardKey.keyH ? 1 : -1);
      pulse(
        PhosphorIconsRegular.subtitles,
        label: subtitleTiming(subtitleShift.value),
      );
      return KeyEventResult.handled;
    } else if (key == LogicalKeyboardKey.keyI) {
      action = toggleInfo;
    } else if (key == LogicalKeyboardKey.escape) {
      action = () {
        if (fullscreen.value && isDesktop) {
          unawaited(toggleFullscreen());
        } else {
          unawaited(_service.leave());
        }
      };
    } else if (key == LogicalKeyboardKey.home) {
      action = () => seekTo(0);
    }
    if (action == null) return KeyEventResult.ignored;
    action();
    showChrome();
    return KeyEventResult.handled;
  }

  void dispose() {
    _phase = _Phase.disposed;
    _stopWatchingCurrent();
    _stopFollowingBoost();
    _settleShift();
    for (final timer in [
      _idle,
      _heartbeatTimer,
      _countdownTimer,
      _restartTimer,
      _flashTimer,
      _runTimer,
      _statsTimer,
      _hwCheck,
      _qualityTimer,
      _shiftTimer,
    ]) {
      timer?.cancel();
    }
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel());
    }
    _room?.dispose();
    unawaited(_engine.dispose());
  }
}

/// What a watch room moves on this player: a guest's seeks and pauses come
/// from the room rather than the viewer.
class _RoomSide implements RoomPlayer {
  _RoomSide(this._controller);

  final PlayerController _controller;

  @override
  int get positionMs => _controller._sourceTime;

  @override
  bool get playing => _controller._engine.state.playing;

  @override
  void seek(int ms) => _controller._seekMedia(ms);

  @override
  Future<void> play() => _controller._engine.play();

  @override
  Future<void> pause() => _controller._engine.pause();

  @override
  Future<void> ended() async {
    getIt<ToastService>().show('The host ended the watch room');
    await _controller.close();
  }
}
