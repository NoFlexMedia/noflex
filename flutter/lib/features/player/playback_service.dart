// SPDX-License-Identifier: AGPL-3.0-only
//
// Resolves a work down to a playable file and opens a session, a port of
// web/src/lib/playback.svelte.ts. Where the web takes the first edition and
// file, this ranks them for what the device decodes in hardware.

import 'dart:async';
import 'dart:io';

import 'package:ferry/ferry.dart';
import 'package:flutter/scheduler.dart';
import 'package:flutter/widgets.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/child_page.req.gql.dart';
import '../../graphql/queries/__generated__/media_files.req.gql.dart';
import '../../graphql/queries/__generated__/start_photo_playback.req.gql.dart';
import '../../graphql/queries/__generated__/start_playback.data.gql.dart';
import '../../graphql/queries/__generated__/start_playback.req.gql.dart';
import '../../graphql/queries/__generated__/stop_playback.req.gql.dart';
import '../../graphql/queries/__generated__/work_detail.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/edition_full.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/media_file_full.data.gql.dart';
import '../../models/media_probe.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/local_route.dart';
import '../../services/nav_service.dart';
import '../../services/pip_service.dart';
import '../../services/playback_focus.dart';
import '../../services/session.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../utils/tracks.dart';
import '../downloads/download_models.dart';
import '../music/music_models.dart';
import '../music/music_service.dart';
import '../books/audiobook_service.dart';
import '../books/books.dart';
import '../books/reader/reader_screen.dart';
import '../connect/connect_service.dart';
import '../downloads/downloads_service.dart';
import '../home/home_service.dart';
import 'capabilities.dart';
import 'decoder_probe.dart';
import 'decoders.dart';
import 'mini_geometry.dart';
import 'player_controller.dart';
import 'player_screen.dart';
import 'quality.dart';

typedef PlaybackDecision = GStartPlaybackData_startPlaybackSession_decision;

class DeliveredSubtitle {
  const DeliveredSubtitle({
    required this.index,
    required this.url,
    this.language,
    this.title,
    this.forced = false,
    this.isDefault = false,
    this.offsetMs = 0,
  });

  /// Position in the file's `subtitleTracks`.
  final int index;

  /// The track as the file has it, unshifted.
  final String url;
  final String? language;
  final String? title;
  final bool forced;
  final bool isDefault;

  /// How far the viewer shifts it, later when positive.
  final int offsetMs;
}

class SessionInfo {
  const SessionInfo({
    required this.sessionId,
    this.progressToken,
    required this.route,
    required this.url,
    this.startPositionMs = 0,
    this.decision,
    this.subtitles = const [],
    this.adaptive = false,
    this.qualities = const [],
    this.dialogueBoost = false,
  });

  final String sessionId;
  final String? progressToken;
  final GPlaybackRouteKind route;
  final String url;

  /// Source position of the stream's time zero: a transcode's start offset.
  final int startPositionMs;
  final PlaybackDecision? decision;
  final List<DeliveredSubtitle> subtitles;

  /// [url] is a ladder of variants rather than one stream.
  final bool adaptive;

  /// What this file can be transcoded to for this device, best first.
  final List<StreamQuality> qualities;

  /// The server shapes the audio for dialogue boost, so nothing here should.
  final bool dialogueBoost;

  bool get transcoding => route == GPlaybackRouteKind.TRANSCODE;

  /// The original picture, as it is or in new segments.
  bool get originalPicture =>
      !transcoding ||
      decision?.plan == GPlaybackPlanKind.REMUX ||
      decision?.plan == GPlaybackPlanKind.TRANSCODE_AUDIO;
}

class RoomRef {
  const RoomRef({required this.id, required this.isHost});
  final String id;
  final bool isHost;
}

/// What the player is playing. Replaced whole on a restart.
class ActivePlayback {
  const ActivePlayback({
    required this.title,
    required this.subtitle,
    this.work,
    this.server,
    this.edition,
    this.version,
    this.nextParts = const [],
    this.session,
    this.localPath,
    this.resumeMs = 0,
    this.audioStream,
    this.subtitleIndex,
    this.burnedSubtitle,
    this.subtitleTracks = const [],
    this.subtitleOffsets = const {},
    this.room,
    this.offline,
    this.quality = QualityChoice.original,
    this.leftOriginal = false,
    this.qualities = const [],
    this.sealed = false,
  });

  final WorkSummary? work;
  final String title;
  final String subtitle;
  final ServerRef? server;
  final GEditionFull? edition;
  final MediaVersion? version;

  /// Later parts of a multi-file cut, best version of each, in order.
  final List<MediaVersion> nextParts;
  final SessionInfo? session;

  /// A downloaded file; no session and nothing to tell the server until later.
  final String? localPath;
  final int resumeMs;

  /// Index among the file's audio streams.
  final int? audioStream;

  /// Index into [subtitleTracks] to show.
  final int? subtitleIndex;

  /// The same index, when it's burned into a transcode's picture.
  final int? burnedSubtitle;
  final List<SubtitleChoice> subtitleTracks;

  /// The viewer's shift of each track they've shifted, by index, as the file
  /// or the download knew it.
  final Map<int, int> subtitleOffsets;
  final RoomRef? room;
  final OfflineItem? offline;
  final QualityChoice quality;

  /// Auto moved this title off the original because it struggled.
  final bool leftOriginal;

  /// The first session's ladder. Later ones are asked with a limit, and what a
  /// session offers depends on it.
  final List<StreamQuality> qualities;

  /// From the Locked Folder: it stops when the folder locks.
  final bool sealed;

  String get url => localPath ?? session!.url;

  /// The picture arrives in HDR: an HDR master, unless the server tone-maps it.
  bool get hdrPicture =>
      (version?.probe.video?.isHdr ?? false) &&
      session?.decision?.tonemap != true;
  bool get transcoding => session?.transcoding ?? false;
  int get offsetMs => transcoding ? session!.startPositionMs : 0;

  ActivePlayback copyWith({
    SessionInfo? session,
    int? resumeMs,
    int? audioStream,
    int? burnedSubtitle,
    bool clearBurned = false,
    int? subtitleIndex,
    bool clearSubtitle = false,
    QualityChoice? quality,
    bool? leftOriginal,
  }) => ActivePlayback(
    title: title,
    subtitle: subtitle,
    work: work,
    server: server,
    edition: edition,
    version: version,
    nextParts: nextParts,
    session: session ?? this.session,
    localPath: localPath,
    resumeMs: resumeMs ?? this.resumeMs,
    audioStream: audioStream ?? this.audioStream,
    burnedSubtitle: clearBurned
        ? null
        : (burnedSubtitle ?? this.burnedSubtitle),
    subtitleIndex: clearSubtitle ? null : (subtitleIndex ?? this.subtitleIndex),
    subtitleTracks: subtitleTracks,
    subtitleOffsets: subtitleOffsets,
    room: room,
    offline: offline,
    quality: quality ?? this.quality,
    leftOriginal: leftOriginal ?? this.leftOriginal,
    qualities: qualities.isNotEmpty
        ? qualities
        : (session ?? this.session)?.qualities ?? const [],
    sealed: sealed,
  );
}

MediaVersion versionFromFile(GMediaFileFull file) => MediaVersion(
  id: file.id,
  editionId: file.editionId,
  partIndex: file.partIndex,
  sizeBytes: file.sizeBytes,
  path: file.path,
  container: file.container,
  probe: MediaProbe.fromJson(file.probe.value),
);

List<SubtitleChoice> subtitleChoicesOf(GMediaFileFull file) => [
  for (var i = 0; i < file.subtitleTracks.length; i++)
    SubtitleChoice(
      index: i,
      codec: file.subtitleTracks[i].codec,
      language: file.subtitleTracks[i].language,
      title: file.subtitleTracks[i].title,
      isDefault: file.subtitleTracks[i].Gdefault,
      forced: file.subtitleTracks[i].forced,
      streamIndex: file.subtitleTracks[i].streamIndex,
      external: file.subtitleTracks[i].external,
    ),
];

/// Physical pixels of the screen, the most picture a version can usefully have.
/// The screen rather than the window: a small window may yet go fullscreen.
int displayPixels() {
  final views = WidgetsBinding.instance.platformDispatcher.views;
  if (views.isEmpty) return pixels1080p;
  final view = views.first;
  final window = view.physicalSize.width * view.physicalSize.height;
  final screen = view.display.size.width * view.display.size.height;
  final pixels = (screen > window ? screen : window).round();
  return pixels > 0 ? pixels : pixels1080p;
}

const _qualityKey = 'noflex.quality';
const _skipStepKey = 'noflex.skipStep';

/// The steps, in seconds, the viewer can skip by.
const skipSteps = [5, 10, 15, 30];
const _backdropKey = 'noflex.playerBackdrop';
const _keepMiniKey = 'noflex.miniPlayer';
const _miniCornerKey = 'noflex.miniCorner';
const _miniInsetKey = 'noflex.miniInset';
const _miniWidthKey = 'noflex.miniWidth';
const _miniCompactWidthKey = 'noflex.miniCompactWidth';

class PlaybackService {
  PlaybackService() {
    unawaited(_loadPrefs());
    _bridgePip();
    _bridgeFocus();
  }

  /// A video playing holds the one playback focus (PlaybackFocus): it pauses
  /// a book, and a book, a call or another app pauses it.
  void _bridgeFocus() {
    if (!getIt.isRegistered<PlaybackFocus>()) return;
    final focus = getIt<PlaybackFocus>()
      ..register(PlaybackKind.video, (
        pause: () => player.peek()?.pause(),
        resume: () {
          final playing = player.peek();
          if (playing != null && !playing.playing.peek()) playing.toggle();
        },
      ));
    effect(() {
      final playing = player.value;
      if (playing == null) {
        untracked(() => focus.release(PlaybackKind.video));
      } else if (playing.playing.value) {
        untracked(() => focus.claim(PlaybackKind.video));
      }
    });
  }

  /// Picture-in-picture follows whatever's playing: the window's shape,
  /// whether leaving the app opens it, and its buttons. iOS's window and Now
  /// Playing also show the title and how far through it is.
  void _bridgePip() {
    final pip = getIt<PipService>();
    if (!pip.supported) return;
    final ios = Platform.isIOS;
    effect(() {
      final playing = player.value;
      if (playing == null) return pip.update(const PipState());
      final guest = playing.isGuest.value;
      final failed = playing.error.value.isNotEmpty;
      final now = current.value;
      pip.update(
        PipState(
          playing: playing.playing.value,
          video: playing.videoSize.value,
          canPause: !guest && !failed,
          canSeek: !guest && !failed,
          step: skipStep.value,
          positionMs: ios ? playing.position.value : 0,
          durationMs: ios ? playing.duration.value : 0,
          title: now?.title,
        ),
      );
    });
    pip
      // The window's skips aren't the viewer's on-screen ones, so they seek
      // without growing the seek bubble.
      ..onAction = (action) {
        final playing = player.peek();
        final step = skipStep.peek() * 1000;
        switch (action) {
          case PipAction.back:
            playing?.skip(-step);
          case PipAction.toggle:
            playing?.toggle();
          case PipAction.forward:
            playing?.skip(step);
        }
      }
      // Putting the window away stops the sound with it; a guest leaves the
      // room's playback, having nothing to pause.
      ..onDismissed = () {
        final playing = player.peek();
        if (playing == null) return;
        if (playing.isGuest.peek()) {
          unawaited(playing.close());
        } else {
          playing.pause();
        }
      }
      // Opening the window back up lands in the full player, as it does from
      // the mini one.
      ..onReturned = expand;
  }

  GraphqlService get _graphql => getIt<GraphqlService>();
  DecoderProbeService get _decoders => getIt<DecoderProbeService>();
  ToastService get _toasts => getIt<ToastService>();

  final current = signal<ActivePlayback?>(null);

  /// The player for whatever's playing, from the first title until playback
  /// ends: it outlives the full player's route, so minimizing and expanding
  /// keep the stream and the picture as they are.
  final player = signal<PlayerController?>(null);

  /// Playing in the mini player while the viewer browses.
  final minimized = signal(false);

  /// The full player is on screen, over everything else.
  late final covering = computed(
    () => player.value != null && !minimized.value,
  );

  /// Whether leaving the full player keeps playing in the mini player.
  final keepMini = signal(true);

  /// Where the floating mini player sits, and how wide it is. Per device:
  /// they're about this screen.
  final miniPlace = signal(const MiniPlace(MiniCorner.bottomRight));
  final miniWidth = signal(miniDefaultWidth);

  /// A phone's card is sized apart from a wider window's, so unfolding a
  /// foldable doesn't carry one over to the other. Null until it's resized.
  final miniCompactWidth = signal<double?>(null);

  FullWindowRoute<void>? _fullRoute;

  /// Playback ending in the full player, until it's gone to black.
  Future<void>? _ending;
  void Function()? _stopWatchingShell;

  /// The id of the work a session is being opened for.
  final preparing = signal<String?>(null);

  /// What the viewer picked on this device, as `encodeChoice` keeps it; null
  /// until they pick.
  final _pickedQuality = signal<String?>(null);

  /// The quality this device streams at: the viewer's pick here, else where
  /// their preferences start.
  late final quality = computed(
    () => decodeChoice(
      _pickedQuality.value,
      unpicked: startingChoice(
        getIt<SessionService>().playbackPrefs.value.quality,
      ),
    ),
  );

  /// Seconds the skip buttons, double taps, arrow keys and picture-in-picture's
  /// buttons move by on this device.
  final skipStep = signal(10);

  /// Whether the title's art, blurred, fills the bars around the picture on
  /// this device, rather than black.
  final backdrop = signal(true);

  /// The last stream's bandwidth estimate, so the next starts at a step it
  /// can hold.
  int? measuredBps;

  Future<void> _loadPrefs() async {
    final prefs = await SharedPreferences.getInstance();
    _pickedQuality.value = prefs.getString(_qualityKey);
    final step = prefs.getInt(_skipStepKey);
    skipStep.value = skipSteps.contains(step) ? step! : 10;
    backdrop.value = prefs.getBool(_backdropKey) ?? true;
    keepMini.value = prefs.getBool(_keepMiniKey) ?? true;
    final inset = prefs.getStringList(_miniInsetKey)?.map(double.tryParse);
    miniPlace.value = MiniPlace(
      MiniCorner.parse(prefs.getString(_miniCornerKey)),
      inset != null && inset.length == 2 && !inset.contains(null)
          ? Offset(inset.first!, inset.last!)
          : Offset.zero,
    );
    miniWidth.value = prefs.getDouble(_miniWidthKey) ?? miniDefaultWidth;
    miniCompactWidth.value = prefs.getDouble(_miniCompactWidthKey);
  }

  Future<void> rememberKeepMini(bool value) async {
    keepMini.value = value;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_keepMiniKey, value);
  }

  Future<void> rememberMiniPlace({
    MiniPlace? place,
    double? width,
    bool compact = false,
  }) async {
    batch(() {
      if (place != null) miniPlace.value = place;
      if (width != null && compact) miniCompactWidth.value = width;
      if (width != null && !compact) miniWidth.value = width;
    });
    final prefs = await SharedPreferences.getInstance();
    if (place != null) {
      await prefs.setString(_miniCornerKey, place.corner.name);
      await prefs.setStringList(_miniInsetKey, [
        '${place.inset.dx}',
        '${place.inset.dy}',
      ]);
    }
    if (width != null) {
      await prefs.setDouble(
        compact ? _miniCompactWidthKey : _miniWidthKey,
        width,
      );
    }
  }

  Future<void> rememberSkipStep(int seconds) async {
    skipStep.value = seconds;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setInt(_skipStepKey, seconds);
  }

  Future<void> rememberBackdrop(bool value) async {
    backdrop.value = value;
    final prefs = await SharedPreferences.getInstance();
    await prefs.setBool(_backdropKey, value);
  }

  Future<void> rememberQuality(QualityChoice value) async {
    _pickedQuality.value = encodeChoice(value);
    final prefs = await SharedPreferences.getInstance();
    await prefs.setString(_qualityKey, encodeChoice(value));
  }

  /// Media from the home server takes its local route when there is one.
  String _absolute(String url, ServerRef? server) => url.startsWith('/')
      ? (server != null
            ? '${server.origin}$url'
            : getIt<LocalRoute>().media(url))
      : url;

  /// Dialogue boost is the server's to do on this device: libmpv here
  /// couldn't build its filters.
  bool boostOnServer = false;

  /// Open a session. A transcode starts at [startMs] so far seeks don't wait on
  /// ffmpeg. [device] is what another device decodes, when it will play rather
  /// than this one (Cast), which can't shape sound, so the server boosts
  /// dialogue for it.
  Future<SessionInfo> startSession(
    String mediaFileId, {
    ServerRef? server,
    int? burn,
    int startMs = 0,
    int? audio,
    SessionQuality? quality,
    GClientCapabilities? device,
  }) async {
    final asked = quality ?? sessionQuality(this.quality.value, null);
    final capabilities = device != null
        ? device.rebuild((b) => b..maxBitrateBps = asked.maxBitrateBps)
        : buildCapabilities(
            await _decoders.ready(),
            maxBitrateBps: asked.maxBitrateBps,
          );
    final boost =
        getIt<SessionService>().playbackPrefs.peek().dialogueBoost &&
        (device != null || boostOnServer);
    final data = await _graphql.run(
      GStartPlaybackReq(
        (b) => b.vars
          ..media = mediaFileId
          ..capabilities.replace(capabilities)
          ..subtitle = burn
          ..start = startMs < 0 ? 0 : startMs
          ..audio = audio
          ..adaptive = asked.adaptive
          ..dialogueBoost = boost,
      ),
      server: server,
    );
    final session = data.startPlaybackSession;
    return SessionInfo(
      sessionId: session.sessionId,
      progressToken: session.progressToken,
      route: session.route,
      url: _absolute(session.url, server),
      startPositionMs: session.startPositionMs,
      decision: session.decision,
      adaptive: session.adaptive,
      dialogueBoost: boost,
      qualities: [
        for (final step in session.qualities)
          StreamQuality(
            label: step.label,
            width: step.width,
            height: step.height,
            bitrateBps: step.bitrateBps,
          ),
      ],
      subtitles: [
        for (final track in session.subtitles)
          DeliveredSubtitle(
            index: track.index,
            url: _absolute(track.url, server),
            language: track.language,
            title: track.title,
            forced: track.forced,
            isDefault: track.Gdefault,
            offsetMs: track.offsetMs,
          ),
      ],
    );
  }

  /// Best effort: a dead session is already gone.
  Future<void> stopSession(String? sessionId, {ServerRef? server}) async {
    if (sessionId == null) return;
    try {
      await _graphql.run(
        GStopPlaybackReq((b) => b.vars.session = sessionId),
        server: server,
      );
    } on Exception {
      // Nothing to do about it.
    }
  }

  /// Resolve a work to a file, open a session, and bring up the player.
  /// [editionId] and [mediaFileId] are what the viewer chose; left out, this
  /// picks what the device decodes in hardware.
  Future<bool> playWork(
    WorkSummary work, {
    String? editionId,
    String? mediaFileId,
    int? audioStream,
    int? subtitleIndex,
    bool subtitleChosen = false,
    bool fromStart = false,
    int? positionMs,
    RoomRef? room,
  }) async {
    // Music plays from a queue of its own, beside whatever's on screen.
    if (room == null && isMusicKind(work.kind)) {
      await getIt<MusicService>().playWork(work);
      return true;
    }
    // A book reads in the reader, an audiobook plays in a player of its own.
    if (room == null && isAudiobookKind(work.kind)) {
      await getIt<AudiobookService>().play(
        work,
        editionId: editionId,
        positionMs: positionMs,
        fromStart: fromStart,
      );
      return true;
    }
    if (room == null && isEbookKind(work.kind)) {
      await openReader(work, editionId: editionId, fileId: mediaFileId);
      return true;
    }
    if (preparing.value != null) return false;
    preparing.value = work.id;
    final profile = _graphql.tokens.profile;
    try {
      // A chosen device plays it, resuming from the viewer's place unless told otherwise.
      if (room == null && getIt<ConnectService>().target.peek() != null) {
        return await getIt<ConnectService>().cast(
          work,
          editionId: editionId,
          mediaFileId: mediaFileId,
          positionMs: fromStart ? 0 : positionMs,
        );
      }
      final downloaded = getIt<DownloadsService>().completedFor(work.id);
      if (downloaded != null && editionId == null && mediaFileId == null) {
        return await _playDownloaded(
          downloaded,
          fromStart: fromStart,
          positionMs: positionMs,
        );
      }
      final next = await _resolve(
        work,
        editionId: editionId,
        mediaFileId: mediaFileId,
        audioStream: audioStream,
        subtitleIndex: subtitleIndex,
        subtitleChosen: subtitleChosen,
        fromStart: fromStart,
        positionMs: positionMs,
        room: room,
      );
      return await _show(next, profile: profile);
    } on SessionExpired {
      return false;
    } on Exception catch (error) {
      _toasts.show(error.toString(), kind: ToastKind.error);
      return false;
    } finally {
      preparing.value = null;
    }
  }

  Future<ActivePlayback> _resolve(
    WorkSummary work, {
    String? editionId,
    String? mediaFileId,
    int? audioStream,
    int? subtitleIndex,
    bool subtitleChosen = false,
    bool fromStart = false,
    int? positionMs,
    RoomRef? room,
  }) async {
    final server = work.server;
    final detail = await _graphql.run(
      GWorkDetailReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.NetworkOnly
          ..vars.id = work.id,
      ),
      server: server,
    );
    final editions = detail.editions.toList();
    if (editions.isEmpty) {
      throw ApiError('“${work.title}” has nothing playable attached yet.');
    }

    // Asked of every edition only when one hasn't been chosen.
    final candidates = editionId != null
        ? editions.where((e) => e.id == editionId).toList()
        : editions;
    final filesByEdition = <String, List<GMediaFileFull>>{};
    await Future.wait([
      for (final edition in candidates)
        _graphql
            .run(
              // From the network: the viewer's subtitle shifts may have
              // moved since the page cached these, here or on another device.
              GMediaFilesReq(
                (b) => b
                  ..fetchPolicy = FetchPolicy.NetworkOnly
                  ..vars.edition = edition.id,
              ),
              server: server,
            )
            .then(
              (data) => filesByEdition[edition.id] = data.mediaFiles.toList(),
            ),
    ]);

    final profile = await _decoders.ready();
    final pixels = displayPixels();
    GMediaFileFull? file;
    if (mediaFileId != null) {
      for (final files in filesByEdition.values) {
        for (final candidate in files) {
          if (candidate.id == mediaFileId) file = candidate;
        }
      }
    } else {
      final choice = pickEdition(
        [
          for (final edition in candidates)
            (
              edition.id,
              [
                for (final f
                    in filesByEdition[edition.id] ?? const <GMediaFileFull>[])
                  versionFromFile(f),
              ],
            ),
        ],
        profile,
        displayPixels: pixels,
      );
      final best = choice?.best;
      if (best != null) {
        file = filesByEdition[choice!.editionId]!.firstWhere(
          (f) => f.id == best.id,
        );
      }
    }
    if (file == null) {
      throw const ApiError('This edition has no media files on disk.');
    }
    final chosenFile = file;

    final edition = editions.firstWhere((e) => e.id == chosenFile.editionId);
    final version = versionFromFile(chosenFile);
    final session = getIt<SessionService>();
    final prefs = session.playbackPrefs.value;
    final audio = audioStream ?? preferredAudio(version.probe.audio, prefs);
    final tracks = subtitleChoicesOf(chosenFile);
    final subtitle = subtitleChosen
        ? subtitleIndex
        : preferredSubtitle(tracks, prefs);
    final userData = detail.work?.userData;
    final resume =
        positionMs ??
        (fromStart || (userData?.played ?? false)
            ? 0
            : userData?.positionMs ?? 0);

    // Everything plays through libmpv, which switches in-file tracks and draws
    // image subtitles itself. Only a transcode needs the server to do either.
    final quality = this.quality.value;
    final asked = sessionQuality(quality, null);
    var opened = await startSession(
      chosenFile.id,
      server: server,
      startMs: resume,
      quality: asked,
    );
    final burn =
        opened.transcoding && subtitle != null && tracks[subtitle].isImage
        ? subtitle
        : null;
    final defaultAudio = preferredAudio(
      version.probe.audio,
      const PlaybackPrefs(),
      device: const [],
    );
    if (opened.transcoding &&
        (burn != null || (audio != null && audio != defaultAudio))) {
      await stopSession(opened.sessionId, server: server);
      opened = await startSession(
        chosenFile.id,
        server: server,
        burn: burn,
        startMs: resume,
        audio: audio,
        quality: asked,
      );
    }

    final laterParts = _laterParts(
      filesByEdition[edition.id] ?? const [],
      chosenFile.partIndex,
      profile,
      pixels,
    );
    final title = detail.work?.title ?? work.title;
    return ActivePlayback(
      work: work,
      title: title,
      subtitle: work.subtitle,
      server: server,
      edition: edition,
      version: version,
      nextParts: laterParts,
      session: opened,
      resumeMs: resume,
      audioStream: audio,
      subtitleIndex: subtitle,
      burnedSubtitle: burn,
      subtitleTracks: tracks,
      subtitleOffsets: {
        for (final shift in chosenFile.subtitleOffsets)
          shift.index: shift.offsetMs,
      },
      room: room,
      quality: quality,
      qualities: opened.qualities,
    );
  }

  List<MediaVersion> _laterParts(
    List<GMediaFileFull> files,
    int after,
    DecoderProfile profile,
    int pixels,
  ) {
    final versions = [for (final file in files) versionFromFile(file)];
    final parts =
        versions
            .map((v) => v.partIndex)
            .where((part) => part > after)
            .toSet()
            .toList()
          ..sort();
    return [
      for (final part in parts)
        rankVersions(
          [
            for (final v in versions)
              if (v.partIndex == part) v,
          ],
          profile,
          displayPixels: pixels,
        ).first,
    ];
  }

  Future<bool> _playDownloaded(
    OfflineItem item, {
    bool fromStart = false,
    int? positionMs,
  }) async {
    final downloads = getIt<DownloadsService>();
    final profile = _graphql.tokens.profile;
    if (profile.userId != item.accountId) return false;
    final path = await downloads.localPathOf(item);
    if (profile != _graphql.tokens.profile) return false;
    if (path == null || !File(path).existsSync()) {
      _toasts.show(
        'That download is missing from this device.',
        kind: ToastKind.error,
      );
      return false;
    }
    final resume =
        positionMs ?? (fromStart || item.played ? 0 : item.positionMs);
    final work = downloads.workOf(item);
    return _show(
      ActivePlayback(
        work: work,
        server: work.server,
        title: item.work.title,
        subtitle: item.work.subtitle,
        localPath: path,
        resumeMs: resume,
        offline: item,
        subtitleTracks: [
          for (final subtitle in item.subtitles)
            SubtitleChoice(
              index: subtitle.index,
              codec: 'webvtt',
              language: subtitle.language,
              title: subtitle.title,
              isDefault: subtitle.isDefault,
              forced: subtitle.forced,
              external: true,
            ),
        ],
        subtitleOffsets: {
          for (final subtitle in item.subtitles)
            if (subtitle.offsetMs != 0) subtitle.index: subtitle.offsetMs,
        },
      ),
      profile: profile,
    );
  }

  /// Play the photo video [workId] of the viewer's Photos, or one shared
  /// with them, through a session as a title's file plays: the original
  /// where this device decodes it, which libmpv nearly always does,
  /// otherwise a stream transcoded live. It keeps no progress. A [sealed]
  /// one (the Locked Folder's) stops with [closeSealed], and its session
  /// when the folder locks.
  Future<void> playPhoto({
    required String workId,
    required String title,
    bool sealed = false,
  }) async {
    final decoders = await _decoders.ready();
    final data = await _graphql.run(
      GStartPhotoPlaybackReq(
        (b) => b.vars
          ..work = workId
          ..capabilities.replace(
            buildCapabilities(
              decoders,
              maxBitrateBps: sessionQuality(quality.value, null).maxBitrateBps,
            ),
          ),
      ),
    );
    final session = data.startPhotoPlayback;
    await _show(
      ActivePlayback(
        title: title,
        subtitle: '',
        session: SessionInfo(
          sessionId: session.sessionId,
          route: session.route,
          url: _absolute(session.url, null),
          startPositionMs: session.startPositionMs,
        ),
        sealed: sealed,
      ),
    );
  }

  /// Play a file with no session, from this device. A [sealed] one (the
  /// Locked Folder's) stops with [closeSealed].
  Future<void> playFile({
    required String url,
    required String title,
    bool sealed = false,
  }) async {
    await _show(
      ActivePlayback(
        title: title,
        subtitle: '',
        localPath: url,
        sealed: sealed,
      ),
    );
  }

  /// Stop what's playing, full window or mini, when it's from the Locked
  /// Folder: locking it mustn't leave its video playing from the buffer.
  Future<void> closeSealed() async {
    if (current.value?.sealed != true) return;
    await player.value?.close();
  }

  /// Play one room's edition (or locked file); guests follow the host.
  Future<void> playRoom({
    required RoomRef room,
    required String editionId,
    String? mediaFileId,
    required int positionMs,
    WorkSummary? work,
  }) async {
    if (work == null) {
      _toasts.show(
        'This watch room’s title is unavailable.',
        kind: ToastKind.error,
      );
      return;
    }
    await playWork(
      work,
      editionId: editionId,
      mediaFileId: mediaFileId,
      positionMs: positionMs,
      room: room,
    );
  }

  Future<bool> _show(ActivePlayback next, {ActiveProfile? profile}) async {
    bool currentProfile() =>
        profile == null || profile == _graphql.tokens.profile;
    if (_ending case final ending?) await ending;
    // A video starting pauses the book.
    if (getIt.isRegistered<AudiobookService>()) {
      await getIt<AudiobookService>().pause();
    }
    if (!currentProfile()) return false;
    final playing = player.value;
    if (playing == null) {
      current.value = next;
      player.value = PlayerController();
      _watchShell();
      _pushFull(theater: true);
      return true;
    }
    // Another title in place of one still playing ends that one first, as moving
    // on to the next episode does.
    await playing.handOver();
    if (!currentProfile()) return false;
    current.value = next;
    expand();
    return true;
  }

  /// The mini player lives in the shell, so playback can't outlast it there.
  void _watchShell() {
    _stopWatchingShell?.call();
    _stopWatchingShell = effect(() {
      final session = getIt<SessionService>();
      final shell =
          session.phase.value == AppPhase.app && !session.welcome.value;
      if (!shell && minimized.value) {
        untracked(() => unawaited(player.value?.close()));
      }
    });
  }

  bool get _inShell {
    final session = getIt<SessionService>();
    return session.phase.peek() == AppPhase.app && !session.welcome.peek();
  }

  /// Leaving the full player: to the mini player, unless the viewer would
  /// rather it closed, or there's no shell to keep it in.
  Future<void> leave() async {
    final playing = player.value;
    if (playing == null || minimized.value) return;
    if (keepMini.value && _inShell) {
      minimize();
    } else {
      await playing.close();
    }
  }

  void minimize() {
    final playing = player.value;
    if (playing == null || minimized.value) return;
    minimized.value = true;
    playing.onMinimize();
    final route = _fullRoute;
    _fullRoute = null;
    if (route != null) _dismiss(route);
  }

  void expand() {
    if (player.value == null || !minimized.value || _fullRoute != null) return;
    _pushFull();
  }

  /// The full player, with the lights going down on the page under it when
  /// [theater], or flying the picture up from the mini player.
  void _pushFull({bool theater = false}) {
    final route = FullWindowRoute<void>(const PlayerScreen(), theater: theater);
    _fullRoute = route;
    unawaited(rootNavigatorKey.currentState!.push(route));
    // The mini player stays under the full one until it's covered, so the
    // picture has somewhere to fly from. A route reads as complete while the
    // hero controller holds it offstage to measure it.
    final animation = route.animation!;
    bool covered() => animation.isCompleted && !route.offstage;
    void settle() {
      if (_fullRoute == route) minimized.value = false;
    }

    if (covered()) return settle();
    void onStatus(AnimationStatus _) {
      if (!covered()) return;
      animation.removeStatusListener(onStatus);
      settle();
    }

    animation.addStatusListener(onStatus);
  }

  /// A sheet can be over the player when playback ends under it.
  void _dismiss(PageRoute<void> route) {
    if (!route.isActive) return;
    final navigator = route.navigator!;
    if (route.isCurrent) {
      navigator.pop();
    } else {
      navigator.removeRoute(route);
    }
  }

  /// Replace the session with one starting at [positionMs]: to burn in a
  /// different subtitle, change a transcode's audio, seek one far from its
  /// offset, or play at another quality. False (after a toast) when no new
  /// session could be opened.
  Future<bool> restart({
    required int positionMs,
    int? burn,
    bool clearBurn = false,
    int? audio,
    QualityChoice? quality,
    bool? leftOriginal,
  }) async {
    final playing = current.value;
    final version = playing?.version;
    if (playing == null || version == null) return false;
    final choice = quality ?? playing.quality;
    // A new choice starts on what it asks for; Auto leaves the original only on its own.
    final left =
        leftOriginal ?? (quality != null ? false : playing.leftOriginal);
    try {
      await stopSession(playing.session?.sessionId, server: playing.server);
      final session = await startSession(
        version.id,
        server: playing.server,
        burn: clearBurn ? null : (burn ?? playing.burnedSubtitle),
        startMs: positionMs,
        audio: audio ?? playing.audioStream,
        quality: sessionQuality(
          choice,
          playing.session?.decision?.source.bitrateBps,
          leftOriginal: left,
        ),
      );
      current.value = playing.copyWith(
        session: session,
        resumeMs: positionMs,
        audioStream: audio,
        burnedSubtitle: burn,
        clearBurned: clearBurn,
        quality: choice,
        leftOriginal: left,
      );
      return true;
    } on Exception catch (error) {
      _toasts.show(error.toString(), kind: ToastKind.error);
      return false;
    }
  }

  /// Move on to the next part of a multi-file cut.
  Future<bool> playNextPart() async {
    final playing = current.value;
    if (playing == null || playing.nextParts.isEmpty) return false;
    final next = playing.nextParts.first;
    try {
      await stopSession(playing.session?.sessionId, server: playing.server);
      final session = await startSession(next.id, server: playing.server);
      current.value = ActivePlayback(
        work: playing.work,
        title: playing.title,
        subtitle: 'Part ${next.partIndex + 1}',
        server: playing.server,
        edition: playing.edition,
        version: next,
        nextParts: playing.nextParts.sublist(1),
        session: session,
        room: playing.room,
        quality: playing.quality,
        qualities: session.qualities,
      );
      return true;
    } on Exception catch (error) {
      _toasts.show(error.toString(), kind: ToastKind.error);
      return false;
    }
  }

  /// Swap the player over to another work.
  Future<bool> playNextWork(WorkSummary next) async {
    preparing.value = next.id;
    try {
      final downloaded = getIt<DownloadsService>().completedFor(next.id);
      if (downloaded != null) {
        return await _playDownloaded(downloaded, fromStart: true);
      }
      current.value = await _resolve(next, fromStart: true);
      return true;
    } on Exception catch (error) {
      _toasts.show(error.toString(), kind: ToastKind.error);
      return false;
    } finally {
      preparing.value = null;
    }
  }

  void closed() {
    final route = _fullRoute;
    // Ending in the full player brings the lights up on the page beneath, and
    // the player holds on to its picture until it's gone to black.
    if (route != null && route.isCurrent) {
      _fullRoute = null;
      _ending = route.lightsUp().whenComplete(() {
        _ending = null;
        player.value?.freeze();
        // Tearing the player down and reloading Home can each hold up a
        // frame, so they wait for the lights to be all the way up.
        _release(after: route.completed);
      });
      return;
    }
    _fullRoute = null;
    _release();
    if (route != null) _dismiss(route);
  }

  void _release({Future<void>? after}) {
    final playing = player.value;
    _stopWatchingShell?.call();
    _stopWatchingShell = null;
    batch(() {
      current.value = null;
      player.value = null;
      minimized.value = false;
    });
    unawaited(_tidy(playing, after));
  }

  Future<void> _tidy(PlayerController? playing, Future<void>? after) async {
    await after;
    if (playing != null) await _disposeAfterFrame(playing);
    if (getIt<SessionService>().phase.value == AppPhase.app) {
      getIt<HomeService>().refresh();
      unawaited(getIt<DownloadsService>().reconcile());
    }
  }

  /// The pictures showing [playing] go with the next frame, and disposing it
  /// first would pull its texture out from under them. A backgrounded app may
  /// draw no frame for a while.
  Future<void> _disposeAfterFrame(PlayerController playing) async {
    await SchedulerBinding.instance.endOfFrame.timeout(
      const Duration(seconds: 1),
      onTimeout: () {},
    );
    playing.dispose();
  }

  /// Every direct child of [parentId], in index order. Pages through the cursor
  /// because the request-complexity budget caps a page at 60 cards.
  Future<List<WorkSummary>> fetchChildren(
    String libraryId,
    String parentId, {
    ServerRef? server,
  }) async {
    final items = <WorkSummary>[];
    String? cursor;
    do {
      final page = await _graphql.run(
        GChildPageReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.library = libraryId
            ..vars.parent = parentId
            ..vars.after = cursor,
        ),
        server: server,
      );
      items.addAll([
        for (final node in page.works.nodes)
          WorkSummary.fromCard(node, overview: node.overview, server: server),
      ]);
      cursor = page.works.pageInfo.hasNextPage
          ? page.works.pageInfo.endCursor
          : null;
    } while (cursor != null);
    items.sort(byIndex);
    return items;
  }

  /// The episode or track after [work] within its parent, if any.
  Future<WorkSummary?> nextSibling(WorkSummary work) async {
    final parent = work.parentId;
    if (parent == null || !(work.kind == 'EPISODE' || work.kind == 'TRACK')) {
      return null;
    }
    try {
      final siblings = await fetchChildren(
        work.libraryId,
        parent,
        server: work.server,
      );
      final index = siblings.indexWhere((item) => item.id == work.id);
      return index >= 0 && index + 1 < siblings.length
          ? siblings[index + 1]
          : null;
    } on Exception {
      return null;
    }
  }
}

int byIndex(WorkSummary a, WorkSummary b) {
  final byParent = (a.parentIndex ?? 0).compareTo(b.parentIndex ?? 0);
  if (byParent != 0) return byParent;
  final byNumber = (a.indexNumber ?? 1000000000).compareTo(
    b.indexNumber ?? 1000000000,
  );
  if (byNumber != 0) return byNumber;
  return a.title.compareTo(b.title);
}
