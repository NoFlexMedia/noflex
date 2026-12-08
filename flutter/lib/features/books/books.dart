// SPDX-License-Identifier: AGPL-3.0-only
//
// What a book's and an audiobook's pages, cards and players share: who wrote
// and read it, where it sits in a series, and how a recording's parts line up
// into one timeline. A port of the web's `$lib/books.ts`.

import 'package:intl/intl.dart';

import '../../models/work.dart';

bool isBookKind(String kind) => kind == 'BOOK' || kind == 'AUDIO_BOOK';
bool isEbookKind(String kind) => kind == 'BOOK';
bool isAudiobookKind(String kind) => kind == 'AUDIO_BOOK';

/// A work's kind as people say it: "Audiobook", not "Audio Book".
String bookKindLabel(String kind) => switch (kind) {
  'AUDIO_BOOK' => 'Audiobook',
  'BOOK' => 'Ebook',
  _ => kind,
};

/// Formats the reader opens in the app; the rest download.
const readableFormats = ['epub', 'pdf', 'cbz'];

class BookPerson {
  const BookPerson(this.id, this.name);
  final String id;
  final String name;
}

/// The people credited in [role], once each, in billing order.
List<BookPerson> credited(
  Iterable<({String personId, String name, String? role})> credits,
  String role,
) {
  final seen = <String>{};
  return [
    for (final credit in credits)
      if (credit.role == role && seen.add(credit.personId))
        BookPerson(credit.personId, credit.name),
  ];
}

/// "Ann Leckie", "Ann Leckie and John Scalzi", "Ann Leckie, John Scalzi and 2 more".
String names(List<BookPerson> people, {int max = 2}) {
  final all = [for (final person in people) person.name];
  if (all.length > max) {
    return '${all.take(max).join(', ')} and ${all.length - max} more';
  }
  if (all.length <= 1) return all.join();
  return '${all.take(all.length - 1).join(', ')} and ${all.last}';
}

/// "Book 3", "Book 2.5", or "" when the series doesn't say.
String bookNumber(String? position) =>
    position == null || position.isEmpty ? '' : 'Book $position';

/// "Book 3 of The Expanse", or the series alone.
String seriesLine(String? position, String series) =>
    position == null || position.isEmpty ? series : 'Book $position of $series';

/// Series positions as numbers for ordering; unnumbered books go last.
double positionValue(String? position) =>
    double.tryParse(position ?? '') ?? double.infinity;

/// The file format a reader or a download names: `epub`, `pdf`, `m4b`…
String fileFormat(String path, String? container) {
  final dot = path.lastIndexOf('.');
  final ext = dot < 0 ? '' : path.substring(dot + 1).toLowerCase();
  if (ext.isNotEmpty && ext.length <= 5 && !ext.contains('/')) return ext;
  return container?.toLowerCase() ?? '';
}

const _formatLabels = {
  'epub': 'EPUB',
  'pdf': 'PDF',
  'mobi': 'MOBI',
  'azw3': 'AZW3',
  'azw': 'AZW',
  'cbz': 'CBZ',
  'cbr': 'CBR',
  'm4b': 'M4B',
  'm4a': 'M4A',
  'mp3': 'MP3',
  'flac': 'FLAC',
  'ogg': 'Ogg',
  'opus': 'Opus',
};

String formatLabel(String? format) => format == null || format.isEmpty
    ? ''
    : _formatLabels[format.toLowerCase()] ?? format.toUpperCase();

/// Whether the in-app reader opens a file of this format.
bool readable(String format) => readableFormats.contains(format.toLowerCase());

/// The reader's formats first, in the order it prefers them.
List<T> readingOrder<T>(List<T> files, String Function(T) formatOf) {
  int rank(T file) {
    final index = readableFormats.indexOf(formatOf(file));
    return index < 0 ? readableFormats.length : index;
  }

  return [...files]..sort((a, b) => rank(a).compareTo(rank(b)));
}

// ---- an audiobook's parts as one timeline --------------------------------------

class BookPart {
  const BookPart({
    required this.id,
    required this.index,
    required this.durationMs,
    required this.offsetMs,
    this.url,
  });

  final String id;
  final int index;

  /// Relative to the server; null for a part that's on this device.
  final String? url;
  final int durationMs;

  /// Where it starts in the whole book.
  final int offsetMs;
}

class BookChapter {
  const BookChapter(this.positionMs, [this.title]);
  final int positionMs;
  final String? title;
}

/// How long a part runs, from its probe; 0 when nobody measured it.
int partDuration(Object? probe) {
  if (probe is! Map) return 0;
  final ms = probe['duration_ms'];
  return ms is num && ms.isFinite && ms > 0 ? ms.round() : 0;
}

/// A recording's files in part order, each with where it starts in the whole
/// book. A part's alternate versions (the same index twice) play only once.
List<BookPart> timeline(
  Iterable<({String id, int partIndex, Object? probe, String? url})> files,
) {
  final byIndex =
      <int, ({String id, int partIndex, Object? probe, String? url})>{};
  for (final file in files) {
    byIndex.putIfAbsent(file.partIndex, () => file);
  }
  final ordered = byIndex.values.toList()
    ..sort((a, b) => a.partIndex.compareTo(b.partIndex));
  var offset = 0;
  return [
    for (final file in ordered)
      () {
        final part = BookPart(
          id: file.id,
          index: file.partIndex,
          url: file.url,
          durationMs: partDuration(file.probe),
          offsetMs: offset,
        );
        offset += part.durationMs;
        return part;
      }(),
  ];
}

int totalMs(List<BookPart> parts) =>
    parts.fold(0, (sum, part) => sum + part.durationMs);

/// The part holding whole-book position [ms], and where in it.
({int part, int offsetMs})? locate(List<BookPart> parts, int ms) {
  if (parts.isEmpty) return null;
  final at = ms < 0 ? 0 : ms;
  var index = 0;
  for (var i = 0; i < parts.length; i++) {
    if (parts[i].offsetMs <= at) index = i;
  }
  final part = parts[index];
  final last = part.durationMs > 0 ? part.durationMs - 1 : 0;
  final into = at - part.offsetMs;
  return (part: index, offsetMs: into > last ? last : into);
}

/// A recording's chapters: the edition's own, else one per part, so a book
/// split into files still has somewhere to jump to.
List<BookChapter> chaptersOf(List<BookChapter> chapters, List<BookPart> parts) {
  if (chapters.isNotEmpty) {
    return [...chapters]..sort((a, b) => a.positionMs.compareTo(b.positionMs));
  }
  return parts.length > 1
      ? [
          for (final part in parts)
            BookChapter(part.offsetMs, 'Part ${part.index + 1}'),
        ]
      : const [];
}

/// The index of the chapter playing at [ms], or -1 before the first.
int chapterIndex(List<BookChapter> chapters, int ms) {
  var found = -1;
  for (var index = 0; index < chapters.length; index++) {
    // A seek to a chapter's start lands a hair short of it.
    if (chapters[index].positionMs <= ms + 250) {
      found = index;
    } else {
      break;
    }
  }
  return found;
}

/// A chapter's span: from its start to the next one's, or the book's end.
({int start, int end}) chapterSpan(
  List<BookChapter> chapters,
  int index,
  int total,
) {
  final start = index >= 0 && index < chapters.length
      ? chapters[index].positionMs
      : 0;
  final end = index + 1 < chapters.length
      ? chapters[index + 1].positionMs
      : total;
  return (start: start, end: end < start ? start : end);
}

String chapterTitle(BookChapter? chapter, int index) {
  final title = chapter?.title?.trim() ?? '';
  return title.isNotEmpty ? title : 'Chapter ${index + 1}';
}

/// "12 h 4 min left", "9 min left".
String timeLeft(int ms) {
  final minutes = (ms < 0 ? 0 : ms / 60000).round();
  final hours = minutes ~/ 60;
  return hours > 0 ? '$hours h ${minutes % 60} min left' : '$minutes min left';
}

/// "11 h 32 min", "48 min".
String bookLength(int ms) {
  final minutes = (ms / 60000).round();
  final hours = minutes ~/ 60;
  return hours > 0 ? '$hours h ${minutes % 60} min' : '$minutes min';
}

/// A book's year, month or day as written (`YYYY`, `YYYY-MM`, `YYYY-MM-DD`),
/// for people.
String bookDate(String? value) {
  if (value == null || value.isEmpty) return '';
  final parts = value.split('-').map(int.tryParse).toList();
  final year = parts.first;
  if (year == null) return value;
  final month = parts.length > 1 ? parts[1] : null;
  final day = parts.length > 2 ? parts[2] : null;
  if (month == null) return '$year';
  final date = DateTime.utc(year, month, day ?? 1);
  return day == null
      ? DateFormat.yMMMM().format(date)
      : DateFormat.yMMMMd().format(date);
}

/// ISBN-13 with its customary hyphen after the prefix: 978-0316129084.
String isbnLabel(String isbn) =>
    isbn.length == 13 ? '${isbn.substring(0, 3)}-${isbn.substring(3)}' : isbn;

/// What marking a title done, and undoing it, is called for its kind.
({String done, String undo, String doneToast, String undoToast}) markWords(
  String kind,
) => switch (kind) {
  'BOOK' => (
    done: 'Mark as read',
    undo: 'Mark as unread',
    doneToast: 'Marked as read',
    undoToast: 'Marked as unread',
  ),
  'AUDIO_BOOK' => (
    done: 'Mark as finished',
    undo: 'Mark as not started',
    doneToast: 'Marked as finished',
    undoToast: 'Marked as not started',
  ),
  _ => (
    done: 'Mark watched',
    undo: 'Mark unwatched',
    doneToast: 'Marked as watched',
    undoToast: 'Marked as unwatched',
  ),
};

/// How far through an ebook the viewer is, 0 to 1, or null before they've
/// opened it and once it's read.
double? readFraction({required bool played, double? bookProgress}) =>
    !played && bookProgress != null && bookProgress > 0
    ? (bookProgress > 1 ? 1 : bookProgress)
    : null;

/// What a book's main action says: Read or Continue reading, Listen or
/// Resume with what's left.
String bookActionLabel(WorkSummary work, WatchData watch) {
  if (isEbookKind(work.kind)) {
    final fraction = readFraction(
      played: watch.played,
      bookProgress: watch.bookProgress,
    );
    return fraction == null ? 'Read' : 'Continue reading';
  }
  final at = watch.played ? 0 : watch.positionMs ?? 0;
  if (at < 30000) return 'Listen';
  final length = work.runtimeMs ?? 0;
  return length > at ? 'Resume · ${timeLeft(length - at)}' : 'Resume';
}
