// SPDX-License-Identifier: AGPL-3.0-only
//
// What plays on the lock screen, in the notification and under the media keys,
// through audio_service (MPRIS on Linux, SMTC on Windows). The OS has one
// session per app, so music and audiobooks share it: whichever started
// playing last is attached, and the session follows its signals. On Android
// the session is also a media browser: Android Auto lists, searches and plays
// what [AppMediaSession.library] offers, with the app off screen.

import 'dart:async';

import 'package:audio_service/audio_service.dart';
import 'package:flutter/foundation.dart';
import 'package:rxdart/rxdart.dart';
import 'package:signals_flutter/signals_flutter.dart';

/// Something the system's session can show and steer.
abstract interface class MediaSessionSource {
  /// What the lock screen names; null once nothing is loaded.
  ReadonlySignal<MediaItem?> get sessionItem;

  /// Playing, paused, where, and which buttons.
  ReadonlySignal<PlaybackState> get sessionState;

  Future<void> sessionPlay();
  Future<void> sessionPause();
  Future<void> sessionStop();
  Future<void> sessionSeek(Duration position);
  Future<void> sessionNext();
  Future<void> sessionPrevious();
  Future<void> sessionFastForward();
  Future<void> sessionRewind();
  Future<void> sessionSpeed(double speed);

  /// One of the source's own [MediaControl.custom]s was pressed.
  Future<void> sessionCustom(String name);
}

/// What the system can browse and play with the app off screen: Android
/// Auto's lists, its search and voice, and the system's media resumption.
abstract interface class MediaLibrary {
  /// [parentId]'s items; [AudioService.browsableRootId] is the top, and
  /// [AudioService.recentRootId] what the system offers to resume.
  Future<List<MediaItem>> children(String parentId);

  Future<MediaItem?> item(String id);

  Future<List<MediaItem>> search(String query);

  /// Plays a playable item from [children] or [search].
  Future<void> play(String id);

  /// A spoken or typed "play …". [extras] may say what it's after
  /// (`android.intent.extra.focus`, `.artist`, `.album`, `.title`); an
  /// empty [query] means "play some music".
  Future<void> playFromSearch(String query, Map<String, dynamic>? extras);

  /// Changes whenever every list may read differently: the server went
  /// away or came back.
  ReadonlySignal<Object?> get shape;
}

/// Why a [MediaLibrary] can't answer, in words the car shows in place of
/// its lists.
class MediaLibraryUnavailable implements Exception {
  const MediaLibraryUnavailable(this.message);
  final String message;

  @override
  String toString() => message;
}

class AppMediaSession extends BaseAudioHandler with SeekHandler {
  AppMediaSession._();

  static Future<AppMediaSession>? _started;

  /// What Android Auto browses; set before [start].
  static MediaLibrary? library;

  static Future<AppMediaSession> _init() => _started ??= AudioService.init(
    builder: AppMediaSession._,
    config: const AudioServiceConfig(
      androidNotificationChannelId: 'dev.noflex.app.playing',
      androidNotificationChannelName: 'Playing',
      androidNotificationOngoing: true,
      fastForwardInterval: Duration(seconds: 30),
      rewindInterval: Duration(seconds: 15),
      // Android Auto: search in the browse view, and lists unless an item
      // asks for a grid of its children.
      androidBrowsableRootExtras: {
        'android.media.browse.SEARCH_SUPPORTED': true,
        'android.media.browse.CONTENT_STYLE_SUPPORTED': true,
        'android.media.browse.CONTENT_STYLE_BROWSABLE_HINT': 1,
        'android.media.browse.CONTENT_STYLE_PLAYABLE_HINT': 1,
      },
    ),
  );

  /// Starts the session as the app starts, for a browser to find with
  /// nothing playing: Android Auto starts the app through it, and asks
  /// for lists before anything plays. Platforms without one start it at
  /// the first play ([show]).
  static Future<void> start() async {
    try {
      final session = await _init();
      session._followLibrary();
      session.playbackState.add(session._browsable(PlaybackState()));
    } on Object catch (error) {
      debugPrint('No media session: $error');
    }
  }

  /// Starts the system's session the first time something plays, rather
  /// than for every viewer at launch, and shows [source] in it. Null where
  /// the platform has none to offer, or it failed to start: playback goes on
  /// regardless.
  static Future<AppMediaSession?> show(MediaSessionSource source) async {
    try {
      final session = await _init();
      session._attach(source);
      return session;
    } on Object catch (error) {
      debugPrint('No media session: $error');
      return null;
    }
  }

  MediaSessionSource? _source;
  void Function()? _stop;

  void _attach(MediaSessionSource source) {
    if (identical(source, _source)) return;
    _stop?.call();
    _source = source;
    final stopItem = effect(() {
      final item = source.sessionItem.value;
      untracked(() => mediaItem.add(item));
    });
    final stopState = effect(() {
      final state = source.sessionState.value;
      untracked(() => playbackState.add(_browsable(state)));
    });
    _stop = () {
      stopItem();
      stopState();
    };
  }

  @override
  Future<void> play() async => _source?.sessionPlay();

  @override
  Future<void> pause() async => _source?.sessionPause();

  @override
  Future<void> stop() async => _source?.sessionStop();

  @override
  Future<void> seek(Duration position) async => _source?.sessionSeek(position);

  @override
  Future<void> fastForward() async => _source?.sessionFastForward();

  @override
  Future<void> rewind() async => _source?.sessionRewind();

  @override
  Future<void> skipToNext() async => _source?.sessionNext();

  @override
  Future<void> skipToPrevious() async => _source?.sessionPrevious();

  @override
  Future<void> setSpeed(double speed) async => _source?.sessionSpeed(speed);

  @override
  Future<dynamic> customAction(
    String name, [
    Map<String, dynamic>? extras,
  ]) async => _source?.sessionCustom(name);

  // ---- browsing ---------------------------------------------------------------

  /// [state] with what a browser may ask for, whatever is attached.
  PlaybackState _browsable(PlaybackState state) => library == null
      ? state
      : state.copyWith(
          systemActions: {
            ...state.systemActions,
            MediaAction.playFromMediaId,
            MediaAction.playFromSearch,
          },
        );

  final _children = <String, BehaviorSubject<Map<String, dynamic>>>{};
  void Function()? _stopLibrary;

  /// Tells every browser to read its lists again when the library's shape
  /// changes.
  void _followLibrary() {
    final shape = library?.shape;
    if (shape == null || _stopLibrary != null) return;
    var first = true;
    _stopLibrary = effect(() {
      shape.value;
      if (first) {
        first = false;
        return;
      }
      untracked(() {
        for (final subject in _children.values) {
          subject.add(const {});
        }
      });
    });
  }

  /// Nothing plays, and the library can't answer: the car says why.
  void _unavailable(String message) {
    final now = playbackState.value;
    if (now.processingState != AudioProcessingState.idle &&
        now.processingState != AudioProcessingState.error) {
      return;
    }
    playbackState.add(
      _browsable(
        PlaybackState(
          processingState: AudioProcessingState.error,
          errorMessage: message,
        ),
      ),
    );
  }

  void _available() {
    if (playbackState.value.processingState == AudioProcessingState.error) {
      playbackState.add(_browsable(PlaybackState()));
    }
  }

  Future<T> _ask<T>(Future<T> Function(MediaLibrary) ask, T otherwise) async {
    final library = AppMediaSession.library;
    if (library == null) return otherwise;
    try {
      final answer = await ask(library);
      _available();
      return answer;
    } on MediaLibraryUnavailable catch (problem) {
      _unavailable(problem.message);
      return otherwise;
    } on Object catch (error) {
      debugPrint('media library: $error');
      return otherwise;
    }
  }

  @override
  Future<List<MediaItem>> getChildren(
    String parentMediaId, [
    Map<String, dynamic>? options,
  ]) => _ask((library) => library.children(parentMediaId), const []);

  @override
  ValueStream<Map<String, dynamic>> subscribeToChildren(String parentMediaId) =>
      _children.putIfAbsent(parentMediaId, BehaviorSubject.new);

  @override
  Future<MediaItem?> getMediaItem(String mediaId) =>
      _ask((library) => library.item(mediaId), null);

  @override
  Future<List<MediaItem>> search(
    String query, [
    Map<String, dynamic>? extras,
  ]) => _ask((library) => library.search(query), const []);

  @override
  Future<void> playFromMediaId(
    String mediaId, [
    Map<String, dynamic>? extras,
  ]) => _ask((library) => library.play(mediaId), null);

  @override
  Future<void> playFromSearch(String query, [Map<String, dynamic>? extras]) =>
      _ask((library) => library.playFromSearch(query, extras), null);
}
