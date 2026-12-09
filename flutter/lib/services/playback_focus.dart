// SPDX-License-Identifier: AGPL-3.0-only
//
// One playback at a time. A book, music and a video each play through their
// own libmpv, so nothing below them stops two sounding at once: whichever starts
// claims the focus here, and the others are paused. The same claim takes the
// OS's audio focus (Android's AudioManager, iOS's AVAudioSession), so starting
// either pauses other apps' audio, and a call, another app or headphones
// coming out pause whichever is playing.

import 'dart:async';
import 'dart:io';

import 'package:audio_session/audio_session.dart';
import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

/// What can play.
enum PlaybackKind { book, music, video }

/// How a kind of playback is paused and resumed from outside it.
typedef PlaybackHandle = ({void Function() pause, void Function() resume});

/// The OS's side of audio focus, behind a seam so tests needn't reach it.
abstract interface class FocusSession {
  /// Asks for focus as [kind] plays; false when the OS refused it.
  Future<bool> activate(PlaybackKind kind);
  Future<void> deactivate();
  Stream<AudioInterruptionEvent> get interruptions;
  Stream<void> get becomingNoisy;
}

class PlaybackFocus {
  PlaybackFocus({FocusSession? session})
    : _session = session ?? _platformSession() {
    final session = _session;
    if (session == null) return;
    _subscriptions.addAll([
      session.interruptions.listen(_interruption),
      session.becomingNoisy.listen((_) => _pauseOwner()),
    ]);
  }

  final FocusSession? _session;
  final _handles = <PlaybackKind, PlaybackHandle>{};
  final _subscriptions = <StreamSubscription<Object?>>[];

  /// What has the focus: the last kind to start playing, until it lets go.
  final owner = signal<PlaybackKind?>(null);

  /// What an interruption paused, to resume once it's over.
  PlaybackKind? _pausedByInterruption;

  /// Lets [kind] be paused and resumed by the other kind and by the OS.
  void register(PlaybackKind kind, PlaybackHandle handle) =>
      _handles[kind] = handle;

  /// [kind] has started playing: the other kind pauses, and the app takes
  /// the OS's audio focus.
  void claim(PlaybackKind kind) {
    _pausedByInterruption = null;
    final before = owner.peek();
    if (before != null && before != kind) _handles[before]?.pause();
    owner.value = kind;
    final session = _session;
    if (session != null) unawaited(_activate(session, kind));
  }

  Future<void> _activate(FocusSession session, PlaybackKind kind) async {
    try {
      // Refused, as during a call: the claim stands, but nothing should sound.
      if (!await session.activate(kind) && owner.peek() == kind) {
        _handles[kind]?.pause();
      }
    } on Object catch (error) {
      debugPrint('audio focus: $error');
    }
  }

  /// [kind] is gone (closed, not merely paused): the focus goes back to the
  /// OS once nothing else holds it.
  void release(PlaybackKind kind) {
    if (owner.peek() != kind) return;
    owner.value = null;
    _pausedByInterruption = null;
    final session = _session;
    if (session != null) unawaited(session.deactivate().catchError((_) {}));
  }

  void _pauseOwner() {
    final kind = owner.peek();
    if (kind != null) _handles[kind]?.pause();
  }

  void _interruption(AudioInterruptionEvent event) {
    final kind = owner.peek();
    if (kind == null) return;
    if (event.begin) {
      // A duck lowers other speech under ours; a book's voice under another
      // would be lost, so it pauses, while a film or music carries on quieter.
      if (event.type == AudioInterruptionType.duck &&
          kind != PlaybackKind.book) {
        return;
      }
      _handles[kind]?.pause();
      // Only a passing interruption (a call) gives the sound back after.
      _pausedByInterruption = event.type == AudioInterruptionType.unknown
          ? null
          : kind;
      return;
    }
    if (_pausedByInterruption == kind) _handles[kind]?.resume();
    _pausedByInterruption = null;
  }

  void dispose() {
    for (final subscription in _subscriptions) {
      unawaited(subscription.cancel());
    }
  }

  static FocusSession? _platformSession() =>
      !kIsWeb && (Platform.isAndroid || Platform.isIOS)
      ? _AudioSessionFocus()
      : null;
}

/// audio_session's: a book as speech, music as music, a video as a film.
class _AudioSessionFocus implements FocusSession {
  final _session = AudioSession.instance;
  PlaybackKind? _configured;

  static const _book = AudioSessionConfiguration.speech();
  static const _music = AudioSessionConfiguration(
    avAudioSessionCategory: AVAudioSessionCategory.playback,
    androidAudioAttributes: AndroidAudioAttributes(
      contentType: AndroidAudioContentType.music,
      usage: AndroidAudioUsage.media,
    ),
    androidAudioFocusGainType: AndroidAudioFocusGainType.gain,
  );
  static const _video = AudioSessionConfiguration(
    avAudioSessionCategory: AVAudioSessionCategory.playback,
    avAudioSessionMode: AVAudioSessionMode.moviePlayback,
    androidAudioAttributes: AndroidAudioAttributes(
      contentType: AndroidAudioContentType.movie,
      usage: AndroidAudioUsage.media,
    ),
    androidAudioFocusGainType: AndroidAudioFocusGainType.gain,
  );

  @override
  Future<bool> activate(PlaybackKind kind) async {
    final session = await _session;
    if (_configured != kind) {
      await session.configure(switch (kind) {
        PlaybackKind.book => _book,
        PlaybackKind.music => _music,
        PlaybackKind.video => _video,
      });
      _configured = kind;
    }
    return session.setActive(true);
  }

  @override
  Future<void> deactivate() async => (await _session).setActive(false);

  @override
  Stream<AudioInterruptionEvent> get interruptions =>
      Stream.fromFuture(_session)
          .asyncExpand((session) => session.interruptionEventStream);

  @override
  Stream<void> get becomingNoisy =>
      Stream.fromFuture(_session)
          .asyncExpand((session) => session.becomingNoisyEventStream);
}
