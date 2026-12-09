// SPDX-License-Identifier: AGPL-3.0-only
//
// The music playing here: one of the listener's play queues, kept on the
// server and followed live, played through the music engine. The server owns
// the order, shuffle and repeat; this device owns where it is, and says so as
// it moves on (`playQueuePosition`) so any other device can pick the queue up.
// What follows the current track, and how the two join, is worked out here
// and handed to the engine; the judgement of a sweet fade is the server's.

import 'dart:async';

import 'package:audio_service/audio_service.dart';
import 'package:ferry/ferry.dart';
import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/__generated__/schema.schema.gql.dart';
import '../../graphql/queries/__generated__/create_play_queue.req.gql.dart';
import '../../graphql/queries/__generated__/music_transition.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_add.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_clear_upcoming.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_move.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_position.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_remove.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_set_repeat.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_set_shuffle.req.gql.dart';
import '../../graphql/queries/__generated__/play_queue_updates.req.gql.dart';
import '../../graphql/queries/__generated__/report_progress.req.gql.dart';
import '../../graphql/queries/fragments/__generated__/play_queue_entry_fields.data.gql.dart';
import '../../graphql/queries/fragments/__generated__/play_queue_fields.data.gql.dart';
import '../../graphql/query.dart';
import '../../models/work.dart';
import '../../services/graphql.dart';
import '../../services/media_session.dart';
import '../../services/network_service.dart';
import '../../services/playback_focus.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';
import '../../utils/images.dart';
import 'engine/audio_chain.dart';
import 'engine/music_engine.dart';
import 'engine/mpv_music_engine.dart';
import 'engine/usb_bit_perfect.dart';
import 'music_models.dart';
import 'music_settings.dart';
import 'track_sources.dart';

/// How often the place is told to the server while playing.
const reportEvery = Duration(seconds: 10);

/// What a queue is made from.
GPlayQueueSourceInput albumSource(String id) =>
    GPlayQueueSourceInput((b) => b..album = id);
GPlayQueueSourceInput artistSource(String id) =>
    GPlayQueueSourceInput((b) => b..artist = id);
GPlayQueueSourceInput playlistSource(String id) =>
    GPlayQueueSourceInput((b) => b..playlist = id);
GPlayQueueSourceInput worksSource(List<String> ids) =>
    GPlayQueueSourceInput((b) => b..works.addAll(ids));

/// Maps a queue as any operation returned it.
PlayQueueState queueStateOf(
  GPlayQueueFields head,
  Iterable<GPlayQueueEntryFields> items,
) => PlayQueueState.head(
  head,
  items: [
    for (final item in items)
      QueueEntry(
        itemId: item.itemId,
        index: item.index,
        origin: item.origin,
        track: item.track == null ? null : MusicTrack.of(item.track!),
      ),
  ],
);

class MusicService implements MediaSessionSource {
  MusicService({
    MusicEngine Function()? engine,
    TrackSources? sources,
    MusicSettings? settings,
    this.followQueue = true,
    Future<Object?> Function(MediaSessionSource source)? showSession,
  }) : _showSession = showSession ?? AppMediaSession.show,
       _engineFactory = engine ?? MpvMusicEngine.new,
       sources = sources ?? ServerTrackSources(),
       settings = settings ?? MusicSettings() {
    _focus?.register(PlaybackKind.music, (
      pause: () => unawaited(pause()),
      resume: () => unawaited(resume()),
    ));
    // Someone else's music doesn't carry on when they switch profile.
    _stops.add(
      effect(() {
        final active = getIt<TokenStore>().activeId.value;
        if (_account != null && active != _account) untracked(close);
        _account = active;
      }),
    );
  }

  final MusicEngine Function() _engineFactory;
  final Future<Object?> Function(MediaSessionSource source) _showSession;

  /// Whether the queue is followed live; tests without a socket turn it off.
  final bool followQueue;
  final TrackSources sources;
  final MusicSettings settings;
  MusicEngine? _engine;
  final _stops = <void Function()>[];
  final _engineStops = <void Function()>[];
  String? _account;
  ActiveProfile? _profile;
  LiveQuery<PlayQueueState>? _live;
  void Function()? _liveStop;

  GraphqlService get _graphql => getIt<GraphqlService>();
  ToastService get _toasts => getIt<ToastService>();
  PlaybackFocus? get _focus =>
      getIt.isRegistered<PlaybackFocus>() ? getIt<PlaybackFocus>() : null;

  /// The queue playing here, as the server last said, with this device's
  /// own idea of the current item laid over it.
  final queue = signal<PlayQueueState?>(null);

  /// The item sounding: this device's word, ahead of the server's.
  final currentItemId = signal<int?>(null);
  final position = signal(0);
  final playing = signal(false);
  final buffering = signal(false);
  final fading = signal(false);

  /// Something is being started, for the button that started it.
  final preparing = signal<String?>(null);

  /// The current track's file, delivery and loudness, once it's open.
  final prepared = signal<PreparedTrack?>(null);

  /// What the device was opened at.
  final output = signal<OutputParams?>(null);

  /// The gain leveling applies to the current track.
  final gainDb = signal<double?>(null);

  /// From 0 to 1.
  final volume = signal(1.0);

  /// Counts jumps, for whatever extrapolates [position] (the lock screen).
  final seeks = signal(0);

  late final current = computed(() {
    final state = queue.value;
    return state?.byItem(currentItemId.value);
  });

  late final currentTrack = computed(() => current.value?.track);

  /// Whether a queue is loaded here, for the bar to show.
  late final active = computed(() => queue.value != null);

  late final duration = computed(
    () => prepared.value?.durationMs ?? currentTrack.value?.durationMs ?? 0,
  );

  /// Prepared tracks by item, current and upcoming.
  final _prepared = <int, Future<PreparedTrack>>{};

  /// Which item each engine key plays.
  final _keys = <String, int>{};
  var _serial = 0;
  String? _currentKey;
  ({int itemId, String key})? _next;
  var _planning = 0;
  var _wanted = false;
  Timer? _beat;
  int _lastReported = -1;

  // ---- starting --------------------------------------------------------------

  /// A new queue of [source] on the server, played from [startWorkId].
  Future<void> playSource(
    GPlayQueueSourceInput source, {
    String? startWorkId,
    bool shuffle = false,
    String? label,
  }) async {
    if (preparing.value != null) return;
    preparing.value = label ?? startWorkId ?? '';
    try {
      final data = await _graphql.run(
        GCreatePlayQueueReq(
          (b) => b.vars
            ..source.replace(source)
            ..start = startWorkId
            ..shuffle = shuffle
            ..repeat = GRepeatMode.OFF,
        ),
      );
      final made = data.createPlayQueue;
      final state = queueStateOf(made, made.items);
      if (await _castQueue(state)) return;
      await _load(state, positionMs: 0, play: true);
    } on SessionExpired {
      return;
    } on Exception catch (error) {
      _toasts.show(error.toString(), kind: ToastKind.error);
    } finally {
      preparing.value = null;
    }
  }

  /// [work] as music: a track within its album, or an album's or artist's
  /// tracks from the top.
  Future<void> playWork(WorkSummary work, {bool shuffle = false}) {
    if (work.kind == GWorkKind.TRACK.name) {
      final album = work.parentId;
      return playSource(
        album == null ? worksSource([work.id]) : albumSource(album),
        startWorkId: work.id,
        shuffle: shuffle,
      );
    }
    return playSource(
      work.kind == GWorkKind.ARTIST.name
          ? artistSource(work.id)
          : albumSource(work.id),
      shuffle: shuffle,
      label: work.id,
    );
  }

  /// One of the listener's queues, from where it was left (or [positionMs],
  /// at [itemId]), as a resume or a device handing it over. [here] plays it
  /// on this device whatever Connect has chosen, as a queue sent here must.
  Future<void> resumeQueue(
    String queueId, {
    int? itemId,
    int? positionMs,
    bool play = true,
    bool here = false,
  }) async {
    try {
      final data = await _graphql.run(
        GPlayQueueReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = queueId,
        ),
      );
      final found = data.playQueue;
      if (found == null) throw const ApiError('That queue is gone.');
      var state = queueStateOf(found, found.items);
      if (itemId != null) state = state.withCurrent(itemId);
      if (!here && await _castQueue(state, positionMs: positionMs)) return;
      await _load(
        state,
        positionMs: positionMs ?? (itemId == null ? state.positionMs : 0),
        play: play,
      );
    } on SessionExpired {
      return;
    } on Exception catch (error) {
      _toasts.show(error.toString(), kind: ToastKind.error);
    }
  }

  /// A device chosen in Connect plays the queue rather than this one.
  Future<bool> _castQueue(PlayQueueState state, {int? positionMs}) async {
    final remote = castHandler;
    if (remote == null) return false;
    return remote(state, positionMs);
  }

  /// Set by Connect: hands a queue to the chosen device, or returns false
  /// to play here.
  Future<bool> Function(PlayQueueState state, int? positionMs)? castHandler;

  Future<void> _load(
    PlayQueueState state, {
    required int positionMs,
    required bool play,
  }) async {
    _profile = getIt<TokenStore>().profile;
    await _clearPlayback();
    queue.value = state;
    if (followQueue) _follow(state.id);
    final first =
        state.current ??
        state.items.where((entry) => entry.track != null).firstOrNull;
    if (first == null) {
      _toasts.show('Nothing in this queue can be played.');
      return;
    }
    _wanted = play;
    await _startAt(first, positionMs: positionMs, play: play);
    unawaited(_showSession(this));
  }

  MusicEngine _ensureEngine() {
    final existing = _engine;
    if (existing != null) return existing;
    final engine = _engineFactory();
    _engine = engine;
    _engineStops.addAll([
      effect(() {
        final prefs = settings.prefs.value;
        untracked(() async {
          await engine.setOutput(prefs.output);
          await engine.setEqualizer(prefs.eq);
        });
      }),
      // Leveling and fades shape the track after this one.
      effect(() {
        final prefs = settings.prefs.value;
        prefs.leveling;
        prefs.sweetFades;
        prefs.maxOverlapMs;
        untracked(() {
          if (_currentKey != null) unawaited(_planNext(force: true));
        });
      }),
      effect(() {
        final key = engine.currentKey.value;
        untracked(() => _moved(key));
      }),
      effect(() {
        final at = engine.positionMs.value;
        untracked(() => position.value = at);
      }),
      effect(() {
        final now = engine.playing.value;
        untracked(() => _playingChanged(now));
      }),
      effect(() {
        final now = engine.buffering.value;
        untracked(() => buffering.value = now);
      }),
      effect(() {
        final now = engine.fading.value;
        untracked(() => fading.value = now);
      }),
      // A USB DAC on Android takes the music untouched only at the track's
      // own rate, so the mixer is asked for each rate as it changes.
      effect(() {
        final bitPerfect = settings.prefs.value.output.bitPerfect;
        final rate = engine.output.value?.sourceRate;
        untracked(() {
          if (!bitPerfect) {
            unawaited(clearBitPerfect());
          } else if (rate != null) {
            unawaited(applyBitPerfect(rate));
          }
        });
      }),
      effect(() {
        final now = engine.output.value;
        untracked(() => output.value = now);
      }),
      effect(() {
        if (engine.ended.value) untracked(_ended);
      }),
      effect(() {
        final message = engine.error.value;
        if (message != null) untracked(() => _failed(message));
      }),
    ]);
    return engine;
  }

  GAudioQuality get _quality => streamingQuality(
    settings.prefs.peek(),
    unmetered: getIt.isRegistered<NetworkService>()
        ? getIt<NetworkService>().unmetered.peek()
        : true,
  );

  Future<PreparedTrack> _prepare(QueueEntry entry) =>
      _prepared[entry.itemId] ??= sources
          .prepare(entry.track!, _quality)
          .catchError((Object error) {
            _prepared.remove(entry.itemId);
            throw error;
          });

  EngineTrack _engineTrack(QueueEntry entry, PreparedTrack ready) {
    final key = '${entry.itemId}#${++_serial}';
    _keys[key] = entry.itemId;
    final fresh = sources.freshest(ready);
    return EngineTrack(
      key: key,
      url: fresh.url,
      durationMs: fresh.durationMs,
      offsetSec: fresh.offsetSec,
      endSec: fresh.endSec,
      gainDb: _gainFor(fresh),
    );
  }

  double? _gainFor(PreparedTrack ready) {
    final prefs = settings.prefs.peek();
    if (prefs.output.bitPerfect) return null;
    return levelingGain(
      prefs.leveling,
      ready.loudness,
      albumInOrder: queue.peek()?.albumInOrder ?? false,
    );
  }

  Future<void> _startAt(
    QueueEntry entry, {
    int positionMs = 0,
    bool play = true,
  }) async {
    final engine = _ensureEngine();
    final profile = _profile;
    batch(() {
      currentItemId.value = entry.itemId;
      position.value = positionMs;
      seeks.value++;
    });
    _next = null;
    PreparedTrack ready;
    try {
      ready = await _prepare(entry);
    } on Exception catch (error) {
      if (currentItemId.peek() != entry.itemId) return;
      _toasts.show(
        'Couldn’t play “${entry.track?.title}”: $error',
        kind: ToastKind.error,
      );
      return;
    }
    if (currentItemId.peek() != entry.itemId ||
        getIt<TokenStore>().profile != profile) {
      return;
    }
    final track = _engineTrack(entry, ready);
    _currentKey = track.key;
    batch(() {
      prepared.value = ready;
      gainDb.value = track.gainDb;
    });
    await engine.start(track, positionMs: positionMs, play: play);
    if (play) _focus?.claim(PlaybackKind.music);
    _startReporting();
    unawaited(_tellPosition(entry.itemId, positionMs));
    await _planNext();
  }

  // ---- what comes next ---------------------------------------------------------

  /// Hands the engine the track after the current one, and how they join;
  /// starts the sessions of the two after it, so they're encoded and on
  /// their way by the time they play.
  Future<void> _planNext({bool force = false}) async {
    final engine = _engine;
    final state = queue.peek();
    final now = current.peek();
    if (engine == null || state == null || now == null) return;
    final next = entryAfter(state, now) ?? await _fetchAfter(state, now);
    final plan = ++_planning;
    if (next == null) {
      if (_next != null || force) {
        _next = null;
        await engine.setNext(null, const GaplessJoin());
      }
      return;
    }
    if (!force && _next?.itemId == next.itemId) {
      _precache(state, next);
      return;
    }
    try {
      final from = await _prepare(now);
      final to = await _prepare(next);
      final join = await _joinFor(from, to);
      if (plan != _planning || current.peek()?.itemId != now.itemId) return;
      final track = _engineTrack(next, to);
      _next = (itemId: next.itemId, key: track.key);
      await engine.setNext(track, join);
    } on Exception catch (error) {
      debugPrint('music: next track: $error');
    }
    _precache(state, next);
  }

  /// The track after [next], prepared ahead.
  void _precache(PlayQueueState state, QueueEntry next) {
    final after = entryAfter(state, next);
    if (after != null && after.itemId != next.itemId) {
      unawaited(_prepare(after).then((_) {}, onError: (_) {}));
    }
    _releaseStale(state, {?currentItemId.peek(), next.itemId, ?after?.itemId});
  }

  void _releaseStale(PlayQueueState state, Set<int> keep) {
    for (final itemId in [..._prepared.keys]) {
      if (keep.contains(itemId)) continue;
      final ready = _prepared.remove(itemId);
      unawaited(ready?.then(sources.release, onError: (_) {}).then((_) {}));
    }
  }

  /// The next item when the window held none: further on, or the first on
  /// repeat.
  Future<QueueEntry?> _fetchAfter(PlayQueueState state, QueueEntry now) async {
    final wraps = state.repeat == GRepeatMode.ALL;
    final atEnd = now.index >= state.length - 1;
    if (atEnd && !wraps) return null;
    try {
      final data = await _graphql.run(
        GPlayQueueReq(
          (b) => b
            ..fetchPolicy = FetchPolicy.NetworkOnly
            ..vars.id = state.id
            ..vars.offset = atEnd ? 0 : now.index
            ..vars.first = 200,
        ),
      );
      final found = data.playQueue;
      if (found == null || queue.peek()?.id != state.id) return null;
      final fetched = queueStateOf(found, found.items);
      final merged = state.withItems(_merge(state.items, fetched.items));
      queue.value = merged;
      return entryAfter(merged, now) ??
          (atEnd
              ? fetched.items.where((e) => e.track != null).firstOrNull
              : null);
    } on Exception {
      return null;
    }
  }

  List<QueueEntry> _merge(List<QueueEntry> a, List<QueueEntry> b) {
    final byIndex = {for (final entry in a) entry.index: entry};
    for (final entry in b) {
      byIndex[entry.index] = entry;
    }
    return byIndex.values.toList()..sort((x, y) => x.index.compareTo(y.index));
  }

  Future<EngineJoin> _joinFor(PreparedTrack from, PreparedTrack to) async {
    final prefs = settings.prefs.peek();
    if (!prefs.sweetFades || !prefs.output.crossfades) {
      return const GaplessJoin();
    }
    try {
      final data = await _graphql.run(
        GMusicTransitionReq(
          (b) => b.vars
            ..from = from.mediaFileId
            ..to = to.mediaFileId
            ..maxOverlapMs = prefs.maxOverlapMs,
        ),
      );
      final plan = data.musicTransition;
      if (plan == null || plan.mode != GTransitionMode.SWEET) {
        return const GaplessJoin();
      }
      return CrossfadeJoin(
        outgoingEndMs: plan.outgoingEndMs,
        fadeOutStartMs: plan.fadeOutStartMs,
        incomingStartMs: plan.incomingStartMs,
        fadeInMs: plan.fadeInMs,
        overlapMs: plan.overlapMs,
      );
    } on Exception {
      // Without a plan, the tracks simply follow each other.
      return const GaplessJoin();
    }
  }

  /// The engine moved on to [key]: a gapless join or a sweet fade.
  void _moved(String? key) {
    if (key == null || key == _currentKey) return;
    final itemId = _keys[key];
    if (itemId == null) return;
    final before = current.peek();
    final beforeLength = duration.peek();
    _currentKey = key;
    _next = null;
    final entry = queue.peek()?.byItem(itemId);
    batch(() {
      currentItemId.value = itemId;
      seeks.value++;
    });
    unawaited(() async {
      // The engine needs the track after this one before this one ends, so
      // it's lined up first and the server told after.
      if (entry != null) {
        try {
          final ready = await _prepare(entry);
          if (currentItemId.peek() == itemId) {
            batch(() {
              prepared.value = ready;
              gainDb.value = _gainFor(ready);
            });
            await _planNext();
          }
        } on Exception catch (error) {
          debugPrint('music: moving on: $error');
        }
      }
      if (before != null && before.track != null) {
        await _report(before.track!.work, beforeLength, GPlaybackState.STOPPED);
      }
      _lastReported = -1;
      await _tellPosition(itemId, position.peek());
    }());
  }

  void _playingChanged(bool now) {
    final was = playing.peek();
    playing.value = now;
    if (now && !was) _focus?.claim(PlaybackKind.music);
    final track = currentTrack.peek();
    if (was && !now && track != null) {
      unawaited(_report(track.work, position.peek(), GPlaybackState.PAUSED));
      unawaited(_tellPosition(currentItemId.peek(), position.peek()));
    }
  }

  void _ended() {
    final track = currentTrack.peek();
    playing.value = false;
    _wanted = false;
    if (track != null) {
      unawaited(_report(track.work, duration.peek(), GPlaybackState.STOPPED));
    }
  }

  DateTime _lastFailure = DateTime.fromMillisecondsSinceEpoch(0);

  /// A track that can't play is skipped, unless everything is failing.
  void _failed(String message) {
    final now = DateTime.now();
    final again = now.difference(_lastFailure) < const Duration(seconds: 3);
    _lastFailure = now;
    _toasts.show('This track couldn’t play: $message', kind: ToastKind.error);
    if (!again) unawaited(next());
  }

  // ---- transport ---------------------------------------------------------------

  Future<void> resume() async {
    final engine = _engine;
    if (engine == null || queue.peek() == null) return;
    _wanted = true;
    if (engine.ended.peek() || engine.currentKey.peek() == null) {
      final entry = current.peek();
      if (entry != null) await _startAt(entry);
      return;
    }
    await engine.play();
  }

  Future<void> pause() async {
    _wanted = false;
    await _engine?.pause();
  }

  Future<void> toggle() => playing.peek() ? pause() : resume();

  Future<void> seek(int ms) async {
    final length = duration.peek();
    final at = ms.clamp(0, length > 0 ? length : ms).toInt();
    batch(() {
      position.value = at;
      seeks.value++;
    });
    await _engine?.seek(at);
    unawaited(_tellPosition(currentItemId.peek(), at));
  }

  Future<void> next() async {
    final state = queue.peek();
    final now = current.peek();
    if (state == null || now == null) return;
    final after =
        entryAfter(state, now, skipping: true) ?? await _fetchAfter(state, now);
    if (after == null) {
      await pause();
      await _engine?.seek(duration.peek());
      return;
    }
    await _skipTo(after);
  }

  Future<void> previous() async {
    final state = queue.peek();
    final now = current.peek();
    if (state == null || now == null) return;
    final before = entryBefore(state, now);
    if (restartsTrack(position.peek()) || before == null) {
      await seek(0);
      return;
    }
    await _skipTo(before);
  }

  /// Plays [itemId] of the queue from its start.
  Future<void> skipTo(int itemId) async {
    final entry = queue.peek()?.byItem(itemId);
    if (entry == null || entry.track == null) return;
    await _skipTo(entry);
  }

  Future<void> _skipTo(QueueEntry entry) async {
    final track = currentTrack.peek();
    if (track != null) {
      unawaited(_report(track.work, position.peek(), GPlaybackState.STOPPED));
    }
    await _startAt(entry, play: _wanted || playing.peek());
  }

  /// The devices libmpv can play to here, for Settings.
  Future<List<AudioOutput>> outputDevices() => _ensureEngine().outputs();

  Future<void> setVolume(double value) async {
    volume.value = value.clamp(0, 1);
    await _engine?.setVolume(volume.value);
  }

  // ---- the queue ---------------------------------------------------------------

  /// Takes a changed queue from a mutation's answer.
  void _changed(GPlayQueueFields head, Iterable<GPlayQueueEntryFields> items) {
    if (queue.peek()?.id != head.id) return;
    queue.value = queueStateOf(head, items);
    unawaited(_planNext());
  }

  Future<void> setShuffle(bool on) async {
    final state = queue.peek();
    if (state == null) return;
    final data = await _toasts.attempt(
      () => _graphql.run(
        GPlayQueueSetShuffleReq(
          (b) => b.vars
            ..id = state.id
            ..shuffle = on,
        ),
      ),
    );
    final changed = data?.playQueueSetShuffle;
    if (changed != null) _changed(changed, changed.items);
  }

  /// Off, all, one, off.
  Future<void> cycleRepeat() async {
    final state = queue.peek();
    if (state == null) return;
    final next = switch (state.repeat) {
      GRepeatMode.OFF => GRepeatMode.ALL,
      GRepeatMode.ALL => GRepeatMode.ONE,
      _ => GRepeatMode.OFF,
    };
    final data = await _toasts.attempt(
      () => _graphql.run(
        GPlayQueueSetRepeatReq(
          (b) => b.vars
            ..id = state.id
            ..repeat = next,
        ),
      ),
    );
    final changed = data?.playQueueSetRepeat;
    if (changed != null) _changed(changed, changed.items);
  }

  /// [source]'s tracks after the current one (and anything already added to
  /// play next), or at the end. Nothing playing starts a queue of them.
  Future<void> add(GPlayQueueSourceInput source, {required bool next}) async {
    final state = queue.peek();
    if (state == null) {
      await playSource(source);
      return;
    }
    final data = await _toasts.attempt(
      () => _graphql.run(
        GPlayQueueAddReq(
          (b) => b.vars
            ..id = state.id
            ..source.replace(source)
            ..placement = next ? GQueuePlacement.NEXT : GQueuePlacement.LAST,
        ),
      ),
      success: next ? 'Playing next' : 'Added to the queue',
    );
    final changed = data?.playQueueAdd;
    if (changed != null) _changed(changed, changed.items);
  }

  Future<void> remove(int itemId) => removeAll([itemId]);

  /// Takes [itemIds] out of the queue; the playing one stays.
  Future<void> removeAll(List<int> itemIds) async {
    final state = queue.peek();
    final ids = {...itemIds}..remove(currentItemId.peek());
    if (state == null || ids.isEmpty) return;
    queue.value = state.withItems([
      for (final entry in state.items)
        if (!ids.contains(entry.itemId)) entry,
    ]);
    final data = await _toasts.attempt(
      () => _graphql.run(
        GPlayQueueRemoveReq(
          (b) => b.vars
            ..id = state.id
            ..items.addAll(ids),
        ),
      ),
    );
    final changed = data?.playQueueRemove;
    if (changed != null) _changed(changed, changed.items);
  }

  /// Moves [itemId] to just after [afterItemId], or to the front.
  Future<void> move(int itemId, int? afterItemId) async {
    final state = queue.peek();
    if (state == null) return;
    final moving = state.byItem(itemId);
    if (moving == null) return;
    final rest = [
      for (final entry in state.items)
        if (entry.itemId != itemId) entry,
    ];
    final at = afterItemId == null
        ? 0
        : rest.indexWhere((entry) => entry.itemId == afterItemId) + 1;
    rest.insert(at.clamp(0, rest.length), moving);
    queue.value = state.withItems(rest);
    final data = await _toasts.attempt(
      () => _graphql.run(
        GPlayQueueMoveReq(
          (b) => b.vars
            ..id = state.id
            ..item = itemId
            ..after = afterItemId,
        ),
      ),
    );
    final changed = data?.playQueueMove;
    if (changed != null) _changed(changed, changed.items);
  }

  Future<void> clearUpcoming() async {
    final state = queue.peek();
    if (state == null) return;
    final data = await _toasts.attempt(
      () =>
          _graphql.run(GPlayQueueClearUpcomingReq((b) => b.vars.id = state.id)),
    );
    final changed = data?.playQueueClearUpcoming;
    if (changed != null) _changed(changed, changed.items);
  }

  /// Follows the queue as other devices change it: the head on every push,
  /// the items again whenever the version moves.
  void _follow(String id) {
    _live?.dispose();
    late final LiveQuery<PlayQueueState> live;
    live = LiveQuery<PlayQueueState>(
      _graphql,
      feeds: [
        LiveFeed.of(
          GPlayQueueUpdatesReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NoCache
              ..vars.id = id,
          ),
          (PlayQueueState? value, data) {
            final head = data.playQueue;
            final had = queue.peek() ?? value;
            final moved = had == null || had.version != head.version;
            final next = PlayQueueState.head(
              head,
              items: had?.items ?? const [],
            );
            if (moved) scheduleMicrotask(live.refetch);
            return next;
          },
        ),
      ],
      fetch: () async {
        final data = await _graphql.run(
          GPlayQueueReq(
            (b) => b
              ..fetchPolicy = FetchPolicy.NetworkOnly
              ..vars.id = id,
          ),
        );
        final found = data.playQueue;
        if (found == null) throw const ApiError('That queue is gone.');
        return queueStateOf(found, found.items);
      },
      every: (_) => const Duration(seconds: 15),
    );
    _live = live;
    _liveStop?.call();
    _liveStop = effect(() {
      final fresh = live.data.value;
      if (fresh == null) return;
      untracked(() {
        final had = queue.peek();
        if (had == null || had.id != fresh.id) return;
        final itemsChanged = had.version != fresh.version || had.items.isEmpty;
        queue.value = fresh.items.isEmpty ? fresh.withItems(had.items) : fresh;
        if (itemsChanged) unawaited(_planNext());
      });
    });
  }

  // ---- reporting ---------------------------------------------------------------

  void _startReporting() {
    _beat?.cancel();
    _beat = Timer.periodic(reportEvery, (_) {
      if (!playing.peek()) return;
      final track = currentTrack.peek();
      final at = position.peek();
      if (track == null || at == _lastReported) return;
      _lastReported = at;
      unawaited(_report(track.work, at, GPlaybackState.PLAYING));
      unawaited(_tellPosition(currentItemId.peek(), at));
    });
  }

  /// Progress on the track, as every player reports it: what plays count
  /// and scrobbles are made from.
  Future<void> _report(WorkSummary work, int at, GPlaybackState state) async {
    final profile = _profile;
    if (profile == null ||
        profile.userId == null ||
        getIt<TokenStore>().profile != profile) {
      return;
    }
    try {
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
    } on Exception {
      // The next report carries the place.
    }
  }

  /// Where this device is in the queue, for any other to pick it up from.
  Future<void> _tellPosition(int? itemId, int at) async {
    final state = queue.peek();
    if (state == null || itemId == null) return;
    try {
      await _graphql.run(
        GPlayQueuePositionReq(
          (b) => b.vars
            ..id = state.id
            ..item = itemId
            ..position = at,
        ),
      );
    } on Exception {
      // Said again at the next beat.
    }
  }

  // ---- ending ------------------------------------------------------------------

  Future<void> _clearPlayback() async {
    _beat?.cancel();
    _liveStop?.call();
    _liveStop = null;
    _live?.dispose();
    _live = null;
    _next = null;
    _currentKey = null;
    _keys.clear();
    await _engine?.stop();
    final releasing = [..._prepared.values];
    _prepared.clear();
    for (final ready in releasing) {
      unawaited(ready.then(sources.release, onError: (_) {}).then((_) {}));
    }
  }

  /// Stops the music and lets the bar go. The queue stays on the server,
  /// for Resume.
  Future<void> close() async {
    if (queue.peek() == null) return;
    final track = currentTrack.peek();
    if (track != null) {
      unawaited(_report(track.work, position.peek(), GPlaybackState.STOPPED));
      unawaited(_tellPosition(currentItemId.peek(), position.peek()));
    }
    await _clearPlayback();
    batch(() {
      queue.value = null;
      currentItemId.value = null;
      prepared.value = null;
      playing.value = false;
      buffering.value = false;
      fading.value = false;
      position.value = 0;
      output.value = null;
      gainDb.value = null;
    });
    _focus?.release(PlaybackKind.music);
  }

  Future<void> dispose() async {
    for (final stop in [..._stops, ..._engineStops]) {
      stop();
    }
    await _clearPlayback();
    await _engine?.dispose();
  }

  // ---- the system's media session ---------------------------------------------

  @override
  late final ReadonlySignal<MediaItem?> sessionItem = computed(() {
    final track = currentTrack.value;
    if (track == null) return null;
    final art = pickImage(track.work.images, ArtKind.poster);
    return MediaItem(
      id: '${currentItemId.value}',
      title: track.title,
      artist: track.artistCredit.isEmpty ? null : track.artistCredit,
      album: queue.value?.title,
      duration: Duration(milliseconds: duration.value),
      artUri: art == null
          ? null
          : Uri.tryParse(getIt<TokenStore>().absolute(art)),
    );
  });

  @override
  late final ReadonlySignal<PlaybackState> sessionState = computed(() {
    final loaded = queue.value != null;
    final now = playing.value;
    seeks.value;
    currentItemId.value;
    return PlaybackState(
      processingState: !loaded
          ? AudioProcessingState.idle
          : buffering.value
          ? AudioProcessingState.buffering
          : AudioProcessingState.ready,
      playing: now,
      controls: [
        MediaControl.skipToPrevious,
        if (now) MediaControl.pause else MediaControl.play,
        MediaControl.skipToNext,
      ],
      androidCompactActionIndices: const [0, 1, 2],
      systemActions: const {
        MediaAction.seek,
        MediaAction.playPause,
        MediaAction.stop,
      },
      // Read, not followed: the system runs the clock between changes.
      updatePosition: Duration(milliseconds: position.peek()),
    );
  });

  @override
  Future<void> sessionPlay() => resume();

  @override
  Future<void> sessionPause() => pause();

  @override
  Future<void> sessionStop() => close();

  @override
  Future<void> sessionSeek(Duration to) => seek(to.inMilliseconds);

  @override
  Future<void> sessionNext() => next();

  @override
  Future<void> sessionPrevious() => previous();

  @override
  Future<void> sessionFastForward() => seek(position.peek() + 30000);

  @override
  Future<void> sessionRewind() => seek(position.peek() - 15000);

  @override
  Future<void> sessionSpeed(double speed) async {}
}
