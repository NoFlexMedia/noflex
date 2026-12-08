// SPDX-License-Identifier: AGPL-3.0-only
//
// The audiobook on the lock screen, in the notification and under the media
// keys, through audio_service (MPRIS on Linux, SMTC on Windows). The chapter
// is the title and its span the scrub bar, as on the web; the transport steps
// by chapter, back 15 seconds and forward 30.

import 'dart:async';

import 'package:audio_service/audio_service.dart';
import 'package:flutter/foundation.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/tokens.dart';
import '../../utils/images.dart';
import 'audiobook_service.dart';
import 'books.dart';

// As the player's own buttons and the TV's: back 15, forward 30.
const _back = Duration(seconds: 15);
const _forward = Duration(seconds: 30);

class AudiobookMediaSession extends BaseAudioHandler with SeekHandler {
  AudiobookMediaSession._(this._books);

  static Future<AudiobookMediaSession>? _started;

  /// Starts the system's session the first time a book plays, rather than
  /// for every viewer at launch. Null where the platform has none to offer,
  /// or it failed to start: the book plays on regardless.
  static Future<AudiobookMediaSession?> ensure(AudiobookService books) async {
    try {
      return await (_started ??= AudioService.init(
        builder: () => AudiobookMediaSession._(books).._follow(),
        config: const AudioServiceConfig(
          androidNotificationChannelId: 'dev.noflex.app.audiobook',
          androidNotificationChannelName: 'Audiobooks',
          androidNotificationOngoing: true,
          fastForwardInterval: _forward,
          rewindInterval: _back,
        ),
      ));
    } on Object catch (error) {
      debugPrint('No media session for audiobooks: $error');
      return null;
    }
  }

  final AudiobookService _books;

  void _follow() {
    // The chapter, the book and its cover: what the lock screen names.
    effect(() {
      final book = _books.book.value;
      final chapters = book?.chapters ?? const <BookChapter>[];
      final index = _books.chapterIndex.value;
      final span = _books.chapterSpanNow.value;
      if (book == null) {
        untracked(() => mediaItem.add(null));
        return;
      }
      final work = book.work;
      final art = pickImage(work.images, ArtKind.poster);
      final chapterName = chapters.isEmpty
          ? work.title
          : chapterTitle(
              index >= 0 ? chapters[index] : null,
              index < 0 ? 0 : index,
            );
      untracked(
        () => mediaItem.add(
          MediaItem(
            id: '${work.id}#$index',
            title: chapterName,
            album: work.title,
            artist: book.authors.isEmpty ? null : names(book.authors),
            duration: Duration(milliseconds: span.end - span.start),
            artUri: art == null
                ? null
                : Uri.tryParse(getIt<TokenStore>().absolute(art)),
          ),
        ),
      );
    });
    // Playing, paused and where in the chapter.
    effect(() {
      final book = _books.book.value;
      final playing = _books.playing.value;
      final buffering = _books.buffering.value;
      _books.seeks.value;
      final span = _books.chapterSpanNow.value;
      final rate = _books.speed.value;
      // Read, not followed: the system runs the clock between changes.
      final at = _books.position.peek();
      untracked(
        () => playbackState.add(
          PlaybackState(
            processingState: book == null
                ? AudioProcessingState.idle
                : buffering
                ? AudioProcessingState.buffering
                : AudioProcessingState.ready,
            playing: playing,
            controls: [
              MediaControl.skipToPrevious,
              MediaControl.rewind,
              if (playing) MediaControl.pause else MediaControl.play,
              MediaControl.fastForward,
              MediaControl.skipToNext,
            ],
            androidCompactActionIndices: const [1, 2, 3],
            systemActions: const {
              MediaAction.seek,
              MediaAction.playPause,
              MediaAction.stop,
            },
            updatePosition: Duration(
              milliseconds: (at - span.start).clamp(0, 1 << 31).toInt(),
            ),
            speed: rate,
          ),
        ),
      );
    });
  }

  @override
  Future<void> play() => _books.resume();

  @override
  Future<void> pause() => _books.pause();

  @override
  Future<void> stop() => _books.close();

  @override
  Future<void> seek(Duration position) => _books.seekTo(
    _books.chapterSpanNow.value.start + position.inMilliseconds,
  );

  @override
  Future<void> fastForward() => _books.skip(_forward.inMilliseconds);

  @override
  Future<void> rewind() => _books.skip(-_back.inMilliseconds);

  @override
  Future<void> skipToNext() => _books.nextChapter();

  @override
  Future<void> skipToPrevious() => _books.previousChapter();

  @override
  Future<void> setSpeed(double speed) => _books.setSpeed(speed);
}
