// SPDX-License-Identifier: AGPL-3.0-only
//
// The audiobook as the system's media session shows it (AppMediaSession).
// The chapter is the title and its span the scrub bar, as on the web; the
// transport steps by chapter, back 15 seconds and forward 30.

import 'package:audio_service/audio_service.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../services/media_session.dart';
import '../../services/tokens.dart';
import '../../utils/images.dart';
import 'audiobook_service.dart';
import 'books.dart';

// As the player's own buttons and the TV's: back 15, forward 30.
const _back = Duration(seconds: 15);
const _forward = Duration(seconds: 30);

class AudiobookSessionSource implements MediaSessionSource {
  AudiobookSessionSource(this._books);

  final AudiobookService _books;

  // The chapter, the book and its cover: what the lock screen names.
  @override
  late final ReadonlySignal<MediaItem?> sessionItem = computed(() {
    final book = _books.book.value;
    if (book == null) return null;
    final chapters = book.chapters;
    final index = _books.chapterIndex.value;
    final span = _books.chapterSpanNow.value;
    final work = book.work;
    final art = pickImage(work.images, ArtKind.poster);
    final chapterName = chapters.isEmpty
        ? work.title
        : chapterTitle(
            index >= 0 ? chapters[index] : null,
            index < 0 ? 0 : index,
          );
    return MediaItem(
      id: '${work.id}#$index',
      title: chapterName,
      album: work.title,
      artist: book.authors.isEmpty ? null : names(book.authors),
      duration: Duration(milliseconds: span.end - span.start),
      artUri: art == null
          ? null
          : Uri.tryParse(getIt<TokenStore>().absolute(art)),
    );
  });

  // Playing, paused and where in the chapter.
  @override
  late final ReadonlySignal<PlaybackState> sessionState = computed(() {
    final book = _books.book.value;
    final playing = _books.playing.value;
    final buffering = _books.buffering.value;
    _books.seeks.value;
    final span = _books.chapterSpanNow.value;
    final rate = _books.speed.value;
    // Read, not followed: the system runs the clock between changes.
    final at = _books.position.peek();
    return PlaybackState(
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
    );
  });

  @override
  Future<void> sessionPlay() => _books.resume();

  @override
  Future<void> sessionPause() => _books.pause();

  @override
  Future<void> sessionStop() => _books.close();

  @override
  Future<void> sessionSeek(Duration position) => _books.seekTo(
    _books.chapterSpanNow.value.start + position.inMilliseconds,
  );

  @override
  Future<void> sessionFastForward() => _books.skip(_forward.inMilliseconds);

  @override
  Future<void> sessionRewind() => _books.skip(-_back.inMilliseconds);

  @override
  Future<void> sessionNext() => _books.nextChapter();

  @override
  Future<void> sessionPrevious() => _books.previousChapter();

  @override
  Future<void> sessionSpeed(double speed) => _books.setSpeed(speed);

  @override
  Future<void> sessionCustom(String name) async {}
}
