// SPDX-License-Identifier: AGPL-3.0-only
//
// The audiobook playing: one recording's parts as one timeline. A playback
// session covers one file, so each part plays from its own file URL (or its
// download), queued in order; chapters, seeks and the place reported are
// whole-book positions, mapped onto parts by their running lengths.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:flutter/services.dart';
import 'package:sensors_plus/sensors_plus.dart';
import 'package:shared_preferences/shared_preferences.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/edition_chapters_updates.req.gql.dart';
import '../../graphql/queries/__generated__/reading_place.req.gql.dart';
import '../../graphql/queries/__generated__/report_progress.req.gql.dart';
import '../../graphql/queries/__generated__/set_playback_speed.req.gql.dart';
import '../../graphql/queries/__generated__/work_detail.req.gql.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/media_session.dart';
import '../../services/playback_focus.dart';
import '../../services/session.dart';
import '../../services/tokens.dart';
import '../../services/toast_service.dart';
import '../../services/watch_state.dart';
import '../../services/watch_sync.dart';
import '../downloads/downloads_service.dart';
import '../home/home_service.dart';
import 'audiobook_engine.dart';
import 'audiobook_session.dart';
import 'book_files.dart';
import 'books.dart';
import 'listening.dart';

/// How the sleep timer ends playback: after a while, or as a chapter ends.
sealed class SleepTimer {
  const SleepTimer();
}

/// Pauses at [at]; a paused book's timer waits with it.
final class SleepAt extends SleepTimer {
  const SleepAt(this.at, this.minutes);
  final DateTime at;
  final int minutes;
}

/// Pauses as chapter [until] begins: [count] chapters from the one playing
/// when it was set, that one included.
final class SleepAfterChapters extends SleepTimer {
  const SleepAfterChapters(this.until, this.count);
  final int until;
  final int count;
}

/// One recording, loaded.
class Audiobook {
  const Audiobook({
    required this.work,
    required this.editionId,
    required this.editionName,
    required this.parts,
    required this.chapters,
    required this.sources,
    this.authors = const [],
    this.narrators = const [],
    this.offlineServerId,
    this.profile,
  });

  final WorkSummary work;
  final String editionId;
  final String editionName;
  final List<BookPart> parts;
  final List<BookChapter> chapters;

  /// What each part plays from: a download, or its file URL.
  final List<String> sources;
  final List<BookPerson> authors;
  final List<BookPerson> narrators;
  final String? offlineServerId;
  final ActiveProfile? profile;

  int get totalMs => parts.isEmpty
      ? work.runtimeMs ?? 0
      : parts.last.offsetMs + parts.last.durationMs;

  Audiobook withChapters(List<BookChapter> chapters) => Audiobook(
    work: work,
    editionId: editionId,
    editionName: editionName,
    parts: parts,
    chapters: chapters,
    sources: sources,
    authors: authors,
    narrators: narrators,
    offlineServerId: offlineServerId,
    profile: profile,
  );
}

/// Whether [a] and [b] start and are named alike.
bool sameChapters(List<BookChapter> a, List<BookChapter> b) {
  if (a.length != b.length) return false;
  for (var i = 0; i < a.length; i++) {
    if (a[i].positionMs != b[i].positionMs || a[i].title != b[i].title) {
      return false;
    }
  }
  return true;
}

class AudiobookService {
  AudiobookService({BookAudio Function()? engine})
    : _engineFactory = engine ?? MediaKitBookAudio.new {
    unawaited(_loadShake());
    _focus?.register(PlaybackKind.book, (
      pause: () => unawaited(pause()),
      resume: () => unawaited(resume()),
    ));
    // Someone else's book doesn't carry on when they switch profile.
    _stopWatchingAccount = effect(() {
      final active = getIt<TokenStore>().activeId.value;
      if (_account != null && active != _account) untracked(close);
      _account = active;
    });
  }

  final BookAudio Function() _engineFactory;
  late final _sessionSource = AudiobookSessionSource(this);
  BookAudio? _engine;
  final _subscriptions = <StreamSubscription<Object?>>[];
  StreamSubscription<Object?>? _chapterFeed;
  String? _account;
  ActiveProfile? _bookProfile;
  late final void Function() _stopWatchingAccount;

  final book = signal<Audiobook?>(null);
  final playing = signal(false);
  final buffering = signal(false);

  /// Whole-book position, in milliseconds.
  final position = signal(0);
  final speed = signal(1.0);
  final sleep = signal<SleepTimer?>(null);

  /// Counts the viewer's jumps, for whatever extrapolates [position] between
  /// ticks (the lock screen) to hear of one.
  final seeks = signal(0);

  /// Which work is being opened, for its button to show it's busy.
  final preparing = signal<String?>(null);

  var _part = 0;
  Timer? _report;
  int _lastReported = -1;

  late final chapterIndex = computed(
    () => chapterIndexOf(book.value?.chapters ?? const [], position.value),
  );

  late final chapter = computed(() {
    final chapters = book.value?.chapters ?? const <BookChapter>[];
    final index = chapterIndex.value;
    return index >= 0 && index < chapters.length ? chapters[index] : null;
  });

  /// The span of the chapter playing, or the whole book without chapters.
  late final chapterSpanNow = computed(() {
    final current = book.value;
    if (current == null) return (start: 0, end: 0);
    if (current.chapters.isEmpty) return (start: 0, end: current.totalMs);
    return chapterSpan(
      current.chapters,
      chapterIndex.value < 0 ? 0 : chapterIndex.value,
      current.totalMs,
    );
  });

  GraphqlService get _graphql => getIt<GraphqlService>();
  PlaybackFocus? get _focus =>
      getIt.isRegistered<PlaybackFocus>() ? getIt<PlaybackFocus>() : null;

  /// Whether the viewer wants the book playing. A pause lands here at once,
  /// while the engine's own state follows later: a part reopened in between
  /// plays only if this still says so, so a pause or the sleep timer is never
  /// undone by a seek.
  var _wanted = false;

  // ---- starting ----------------------------------------------------------------

  /// Plays [work] from where the viewer left it, or [positionMs].
  Future<void> play(
    WorkSummary work, {
    String? editionId,
    int? positionMs,
    bool fromStart = false,
  }) async {
    final profile = getIt<TokenStore>().profile;
    final current = book.value;
    if (current != null &&
        _bookProfile == profile &&
        current.work.id == work.id &&
        (editionId == null || editionId == current.editionId)) {
      if (positionMs != null) await seekTo(positionMs);
      if (!playing.value) await resume();
      return;
    }
    if (preparing.value != null) return;
    preparing.value = work.id;
    try {
      final remembered = _speedFor(work);
      final loaded = await _load(work, profile, editionId: editionId);
      final savedSpeed = await remembered;
      if (getIt<TokenStore>().profile != profile) return;
      speed.value = savedSpeed;
      final watch = getIt<WatchStateService>().of(work);
      final saved = watch.played ? 0 : watch.positionMs ?? 0;
      final start = fromStart ? 0 : positionMs ?? saved;
      await startBook(loaded, start);
    } on SessionExpired {
      return;
    } on Exception catch (error) {
      getIt<ToastService>().show(error.toString(), kind: ToastKind.error);
    } finally {
      preparing.value = null;
    }
  }

  /// The speed [work] plays at for this viewer, on whichever device they set
  /// it: its own, else their default. Read fresh, and not waited on for long.
  Future<double> _speedFor(WorkSummary work) async {
    final fallback = getIt<SessionService>().playbackPrefs
        .peek()
        .audiobookSpeed;
    try {
      final data = await _graphql
          .run(
            GReadingPlaceReq(
              (b) => b
                ..fetchPolicy = FetchPolicy.NetworkOnly
                ..vars.id = work.id,
            ),
            server: work.server,
          )
          .timeout(const Duration(seconds: 3));
      return clampSpeed(data.work?.userData?.playbackSpeed ?? fallback);
    } on Object {
      return clampSpeed(fallback);
    }
  }

  Future<Audiobook> _load(
    WorkSummary work,
    ActiveProfile profile, {
    String? editionId,
  }) async {
    // On this device, it plays with no server at all.
    final downloads = getIt<DownloadsService>();
    final item = downloads.completedFor(work.id);
    final offline = await offlineBook(work.id);
    if (offline != null && offline.parts.isNotEmpty) {
      final paths = await offlinePaths(work.id, parts: offline.parts.length);
      if (paths != null) {
        final parts = timeline([
          for (final part in offline.parts)
            (
              id: '${work.id}-${part.partIndex}',
              partIndex: part.partIndex,
              probe: {'duration_ms': part.durationMs},
              url: null,
            ),
        ]);
        return Audiobook(
          work: item == null
              ? work
              : work.withServer(downloads.workOf(item).server),
          offlineServerId: item?.serverId,
          profile: profile,
          editionId: editionId ?? '',
          editionName: '',
          parts: parts,
          chapters: chaptersOf(offline.chapters, parts),
          sources: [for (final part in parts) paths[part.index]!],
        );
      }
    }
    if (getIt<TokenStore>().profile != profile) throw const SessionExpired();
    final detail = await _graphql.run(
      GWorkDetailReq(
        (b) => b
          ..fetchPolicy = FetchPolicy.CacheFirst
          ..vars.id = work.id,
      ),
      server: work.server,
    );
    final editions = detail.editions.toList();
    if (editions.isEmpty) {
      throw ApiError('“${work.title}” has nothing to play yet.');
    }
    final edition =
        editions.where((item) => item.id == editionId).firstOrNull ??
        editions.first;
    final files = await fetchBookFiles(edition.id, server: work.server);
    final parts = timeline([
      for (final file in files)
        if (file.url != null)
          (
            id: file.id,
            partIndex: file.partIndex,
            probe: {'duration_ms': file.durationMs},
            url: file.url,
          ),
    ]);
    if (parts.isEmpty) {
      throw ApiError('“${work.title}” has nothing to play yet.');
    }
    final credits = [
      for (final credit in [...?detail.work?.credits])
        (personId: credit.personId, name: credit.name, role: credit.role),
    ];
    return Audiobook(
      work: work.updatedBy(
        detail.work == null ? null : WorkSummary.fromCard(detail.work!),
      ),
      profile: profile,
      editionId: edition.id,
      editionName: edition.name,
      parts: parts,
      chapters: chaptersOf([
        for (final chapter in edition.chapters)
          BookChapter(chapter.positionMs, chapter.title),
      ], parts),
      sources: [for (final part in parts) part.url!],
      authors: credited(credits, 'Author'),
      narrators: credited(credits, 'Narrator'),
    );
  }

  @visibleForTesting
  Future<void> startBook(Audiobook loaded, int startMs) async {
    final tokens = getIt<TokenStore>();
    final profile = loaded.profile ?? tokens.profile;
    if (tokens.profile != profile) return;
    await _stopEngine(report: true);
    if (tokens.profile != profile) return;
    _bookProfile = profile;
    final engine = _engineFactory();
    _engine = engine;
    final total = loaded.totalMs;
    // A finished book starts over rather than at its last second.
    final at = total > 0 && startMs >= total - 5000 ? 0 : startMs;
    final spot = locate(loaded.parts, at) ?? (part: 0, offsetMs: 0);
    _part = spot.part;
    batch(() {
      book.value = loaded;
      position.value = at;
      playing.value = false;
      buffering.value = true;
      sleep.value = null;
    });
    _lastReported = -1;
    _wanted = true;
    _listen(engine);
    await engine.open(
      loaded.sources,
      index: spot.part,
      start: Duration(milliseconds: spot.offsetMs),
      play: true,
    );
    await engine.setRate(speed.value);
    _report?.cancel();
    _report = Timer.periodic(
      const Duration(seconds: 10),
      (_) =>
          playing.value ? unawaited(_reportNow(GPlaybackState.PLAYING)) : null,
    );
    // A video playing pauses as the book claims the focus (PlaybackFocus);
    // the book shows on the lock screen.
    unawaited(AppMediaSession.show(_sessionSource));
    _followChapters(loaded);
  }

  /// Takes up the chapters of [loaded]'s recording as the server pushes them,
  /// so an administrator's edit shows in a book already playing. A book
  /// played from this device without its edition has nothing to follow.
  void _followChapters(Audiobook loaded) {
    unawaited(_chapterFeed?.cancel());
    _chapterFeed = null;
    if (loaded.editionId.isEmpty) return;
    _chapterFeed = _graphql
        .clientFor(loaded.work.server)
        .request(
          GEditionChaptersUpdatesReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NoCache
              ..vars.edition = loaded.editionId,
          ),
        )
        .listen(
          (response) {
            final data = response.data;
            final current = book.peek();
            if (data == null ||
                response.hasErrors ||
                current == null ||
                current.editionId != loaded.editionId) {
              return;
            }
            final chapters = chaptersOf([
              for (final chapter in data.editionChapters)
                BookChapter(chapter.positionMs, chapter.title),
            ], current.parts);
            if (sameChapters(chapters, current.chapters)) return;
            book.value = current.withChapters(chapters);
          },
          // Without the feed the chapters stay as they were opened.
          onError: (Object _) {},
        );
  }

  void _listen(BookAudio engine) {
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel());
    }
    _subscriptions
      ..clear()
      ..addAll([
        engine.index.listen((index) {
          if (index == _part) return;
          _part = index;
          final parts = book.value?.parts ?? const <BookPart>[];
          if (index < parts.length) position.value = parts[index].offsetMs;
        }),
        engine.position.listen((at) {
          final parts = book.value?.parts ?? const <BookPart>[];
          if (_part >= parts.length) return;
          position.value = parts[_part].offsetMs + at.inMilliseconds;
        }),
        engine.duration.listen(_learnDuration),
        engine.playing.listen((now) {
          final was = playing.value;
          playing.value = now;
          if (now && !was) _focus?.claim(PlaybackKind.book);
          if (was && !now) unawaited(_reportNow(GPlaybackState.PAUSED));
        }),
        engine.buffering.listen((now) => buffering.value = now),
        engine.completed.listen((done) {
          final parts = book.value?.parts ?? const <BookPart>[];
          if (done && _part >= parts.length - 1) unawaited(_finished());
        }),
        engine.error.listen((message) {
          if (message.isEmpty) return;
          getIt<ToastService>().show(
            'This part couldn’t play: $message',
            kind: ToastKind.error,
          );
        }),
      ]);
  }

  /// A part nobody measured gets its length from the player, so the parts
  /// after it start where they really do.
  void _learnDuration(Duration length) {
    final current = book.value;
    if (current == null || length <= Duration.zero) return;
    final part = current.parts[_part];
    if (part.durationMs > 0) return;
    final parts = <BookPart>[];
    var offset = 0;
    for (final item in current.parts) {
      final ms = item.id == part.id ? length.inMilliseconds : item.durationMs;
      parts.add(
        BookPart(
          id: item.id,
          index: item.index,
          url: item.url,
          durationMs: ms,
          offsetMs: offset,
        ),
      );
      offset += ms;
    }
    book.value = Audiobook(
      work: current.work,
      editionId: current.editionId,
      editionName: current.editionName,
      parts: parts,
      chapters: current.chapters,
      sources: current.sources,
      authors: current.authors,
      narrators: current.narrators,
      offlineServerId: current.offlineServerId,
      profile: current.profile,
    );
  }

  Future<void> _finished() async {
    final current = book.value;
    if (current == null) return;
    _sleepTick?.cancel();
    _sleepTick = null;
    batch(() {
      playing.value = false;
      position.value = current.totalMs;
      sleep.value = null;
    });
    await _reportNow(GPlaybackState.STOPPED);
  }

  /// [loaded] again at [positionMs], as it was before the bar was put away.
  Future<void> restore(
    Audiobook loaded, {
    required int positionMs,
    required bool play,
  }) async {
    if (book.peek() != null) return;
    await startBook(loaded, positionMs);
    if (!play) await pause();
  }

  // ---- transport ---------------------------------------------------------------

  Future<void> resume() async {
    final current = book.value;
    if (current == null) return;
    _wanted = true;
    // Played to the end, it starts over.
    if (position.value >= current.totalMs - 1000) {
      await seekTo(0);
    }
    await _engine?.play();
  }

  Future<void> pause() async {
    _wanted = false;
    await _engine?.pause();
  }

  Future<void> toggle() => playing.value ? pause() : resume();

  /// To whole-book [ms]: within the part playing, or into another.
  Future<void> seekTo(int ms) async {
    final current = book.value;
    final engine = _engine;
    if (current == null || engine == null) return;
    final total = current.totalMs;
    final at = ms.clamp(0, total > 0 ? total : ms).toInt();
    final spot = locate(current.parts, at);
    if (spot == null) return;
    batch(() {
      position.value = at;
      seeks.value++;
    });
    if (spot.part == _part) {
      await engine.seek(Duration(milliseconds: spot.offsetMs));
      return;
    }
    _part = spot.part;
    // mpv can't seek into a part that isn't open yet, so the queue opens
    // again at it, as it is.
    await engine.open(
      current.sources,
      index: spot.part,
      start: Duration(milliseconds: spot.offsetMs),
      play: _wanted,
    );
  }

  Future<void> skip(int deltaMs) => seekTo(position.value + deltaMs);

  /// The next chapter's start; nothing past the last.
  Future<void> nextChapter() async {
    final chapters = book.value?.chapters ?? const <BookChapter>[];
    final index = chapterIndex.value + 1;
    if (index < chapters.length) await seekTo(chapters[index].positionMs);
  }

  /// This chapter's start, or the one before when it's only just begun.
  Future<void> previousChapter() async {
    final chapters = book.value?.chapters ?? const <BookChapter>[];
    final index = chapterIndex.value;
    if (index < 0) return seekTo(0);
    final into = position.value - chapters[index].positionMs;
    final target = into < 3000 && index > 0 ? index - 1 : index;
    await seekTo(chapters[target].positionMs);
  }

  Timer? _speedSave;

  /// This book's speed, here at once and, once a run of steps settles, on
  /// every device the viewer uses.
  Future<void> setSpeed(double value) async {
    final current = book.peek();
    final profile = _bookProfile;
    final next = clampSpeed(value);
    speed.value = next;
    await _engine?.setRate(next);
    if (current == null ||
        profile == null ||
        profile.userId == null ||
        getIt<TokenStore>().profile != profile) {
      return;
    }
    _speedSave?.cancel();
    _speedSave = Timer(
      const Duration(milliseconds: 600),
      () => unawaited(_saveSpeed(current, profile, next)),
    );
  }

  Future<void> _saveSpeed(
    Audiobook current,
    ActiveProfile profile,
    double value,
  ) async {
    if (getIt<TokenStore>().profile != profile) return;
    final work = current.work;
    final server = work.server;
    if (current.offlineServerId != null &&
        current.offlineServerId != server?.id) {
      return;
    }
    try {
      await _graphql.run(
        GSetPlaybackSpeedReq(
          (b) => b
            ..context = profileRequest(profile)
            ..vars.id = work.id
            ..vars.speed = value,
        ),
        server: server,
      );
    } on Exception {
      // Offline, the speed holds for this listen.
    }
  }

  // ---- sleep timer -------------------------------------------------------------

  Timer? _sleepTick;
  StreamSubscription<UserAccelerometerEvent>? _shakes;
  DateTime _lastShake = DateTime.fromMillisecondsSinceEpoch(0);

  /// Whether shaking the phone adds time to a running timer, per device and
  /// off until the viewer turns it on.
  final shakeToExtend = signal(false);
  static const _shakeKey = 'noflex.sleepShake';

  Future<void> _loadShake() async {
    try {
      final prefs = await SharedPreferences.getInstance();
      shakeToExtend.value = prefs.getBool(_shakeKey) ?? false;
    } on Exception {
      // Off it is.
    }
  }

  Future<void> rememberShakeToExtend(bool value) async {
    shakeToExtend.value = value;
    _followShakes();
    try {
      final prefs = await SharedPreferences.getInstance();
      await prefs.setBool(_shakeKey, value);
    } on Exception {
      // Kept until the app closes.
    }
  }

  /// Pauses after [minutes].
  void sleepIn(int minutes) {
    final length = clampSleepMinutes(minutes);
    _startSleep(SleepAt(DateTime.now().add(Duration(minutes: length)), length));
  }

  /// Pauses as [count] chapters from this one end, this one included.
  void sleepAfterChapters(int count) {
    final n = count.clamp(1, sleepChaptersMax);
    final at = chapterIndex.peek();
    _startSleep(SleepAfterChapters((at < 0 ? 0 : at) + n, n));
  }

  void _startSleep(SleepTimer timer) {
    sleep.value = timer;
    unawaited(_engine?.setVolume(1));
    _sleepTick?.cancel();
    _sleepTick = Timer.periodic(
      const Duration(milliseconds: 250),
      (_) => _checkSleep(),
    );
    _followShakes();
  }

  /// "+5 min", or one more chapter.
  void extendSleep() {
    final now = DateTime.now();
    sleep.value = switch (sleep.peek()) {
      null => null,
      SleepAt(:final at, :final minutes) => SleepAt(
        DateTime.fromMillisecondsSinceEpoch(
          extendSleepEnd(at.millisecondsSinceEpoch, now.millisecondsSinceEpoch),
        ),
        minutes,
      ),
      SleepAfterChapters(:final until, :final count) => SleepAfterChapters(
        until + 1,
        count + 1,
      ),
    };
    unawaited(_engine?.setVolume(1));
  }

  void cancelSleep() {
    _sleepTick?.cancel();
    _sleepTick = null;
    sleep.value = null;
    unawaited(_engine?.setVolume(1));
    _followShakes();
  }

  /// A phone's shake, while a timer runs and the viewer has it on.
  void _followShakes() {
    final want =
        shakeToExtend.peek() &&
        sleep.peek() != null &&
        !kIsWeb &&
        (defaultTargetPlatform == TargetPlatform.android ||
            defaultTargetPlatform == TargetPlatform.iOS);
    if (!want) {
      unawaited(_shakes?.cancel());
      _shakes = null;
      return;
    }
    _shakes ??= userAccelerometerEventStream().listen(
      (event) {
        final force = event.x * event.x + event.y * event.y + event.z * event.z;
        final now = DateTime.now();
        // A deliberate shake, about 1.3 g beyond gravity, once a second at
        // most: a phone set down on a bedside table never reaches it.
        if (force < 13 * 13 ||
            now.difference(_lastShake) < const Duration(seconds: 1)) {
          return;
        }
        _lastShake = now;
        extendSleep();
        unawaited(HapticFeedback.mediumImpact());
        getIt<ToastService>().show(switch (sleep.peek()) {
          SleepAfterChapters() => 'Sleep timer: one more chapter',
          _ => 'Sleep timer: 5 more minutes',
        });
      },
      onError: (Object _) {},
      cancelOnError: true,
    );
  }

  void _checkSleep() {
    final timer = sleep.peek();
    final current = book.peek();
    if (timer == null || current == null) return;
    switch (timer) {
      case SleepAt(:final at, :final minutes):
        // A paused book's timer waits with it.
        if (!playing.peek()) {
          sleep.value = SleepAt(
            at.add(const Duration(milliseconds: 250)),
            minutes,
          );
          return;
        }
        final left = at.difference(DateTime.now()).inMilliseconds;
        unawaited(_engine?.setVolume(sleepVolume(left)));
        if (left <= 0) _sleepNow();
      case SleepAfterChapters(:final until):
        final chapters = current.chapters;
        final end = until < chapters.length
            ? chapters[until].positionMs
            : current.totalMs;
        // Just before the next chapter begins, so the next listen starts on
        // its first word.
        if (position.peek() >= end - 400) _sleepNow();
    }
  }

  void _sleepNow() {
    _sleepTick?.cancel();
    _sleepTick = null;
    sleep.value = null;
    _followShakes();
    unawaited(pause().then((_) => _engine?.setVolume(1)));
    getIt<ToastService>().show('Sleep timer paused the book');
  }

  // ---- reporting ---------------------------------------------------------------

  Future<void> _reportNow(GPlaybackState state) async {
    final current = book.value;
    final profile = _bookProfile;
    final tokens = getIt<TokenStore>();
    if (current == null ||
        profile == null ||
        profile.userId == null ||
        tokens.profile != profile) {
      return;
    }
    final serverId = current.offlineServerId ?? current.work.server?.id;
    final at = position.value;
    if (state == GPlaybackState.PLAYING && at == _lastReported) return;
    _lastReported = at;
    final watch = getIt<WatchStateService>();
    final work = current.work;
    watch.set(work.id, watch.of(work).copyWith(positionMs: at));
    try {
      if (serverId != null && work.server == null) {
        throw const ServerUnreachable();
      }
      await _graphql.run(
        GReportProgressReq(
          (b) => b
            ..context = profileRequest(profile)
            ..vars.id = work.id
            ..vars.position = at
            ..vars.state = state,
        ),
        server: work.server,
      );
      if (state == GPlaybackState.STOPPED &&
          getIt.isRegistered<WatchSyncService>()) {
        getIt<WatchSyncService>().scheduleSync();
      }
    } on ServerUnreachable {
      if (tokens.profile != profile) return;
      getIt<DownloadsService>().queueProgress(
        work.id,
        positionMs: at,
        profile: profile,
        serverId: serverId,
      );
    } on Exception {
      // The next report carries the place.
    }
  }

  // ---- ending ------------------------------------------------------------------

  Future<void> _stopEngine({required bool report}) async {
    _report?.cancel();
    _sleepTick?.cancel();
    _sleepTick = null;
    _wanted = false;
    if (report && book.value != null) {
      await _reportNow(GPlaybackState.STOPPED);
    }
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel());
    }
    _subscriptions.clear();
    unawaited(_chapterFeed?.cancel());
    _chapterFeed = null;
    final engine = _engine;
    _engine = null;
    await engine?.dispose();
  }

  /// Stops the book and lets the bar go.
  Future<void> close() async {
    if (book.value == null) return;
    await _stopEngine(report: true);
    batch(() {
      book.value = null;
      playing.value = false;
      buffering.value = false;
      sleep.value = null;
    });
    _followShakes();
    _focus?.release(PlaybackKind.book);
    // Continue listening moves on with the place it was put down at.
    if (getIt.isRegistered<HomeService>()) getIt<HomeService>().refresh();
  }

  Future<void> dispose() async {
    _stopWatchingAccount();
    await _stopEngine(report: false);
  }
}

/// [chapterIndex] under another name, so the service's own signal of that
/// name doesn't hide it.
int chapterIndexOf(List<BookChapter> chapters, int ms) =>
    chapterIndex(chapters, ms);
