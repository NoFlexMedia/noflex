// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/books/books.dart';

({String id, int partIndex, Object? probe, String? url}) _file(
  String id,
  int part,
  int ms,
) => (id: id, partIndex: part, probe: {'duration_ms': ms}, url: '/$id');

void main() {
  group('an audiobook as one timeline', () {
    final parts = timeline([
      _file('b', 1, 2000),
      _file('a', 0, 1000),
      // Another version of the first part plays only once.
      _file('a2', 0, 1000),
      _file('c', 2, 3000),
    ]);

    test('orders parts and starts each where the last ended', () {
      expect([for (final part in parts) part.id], ['a', 'b', 'c']);
      expect([for (final part in parts) part.offsetMs], [0, 1000, 3000]);
      expect(totalMs(parts), 6000);
    });

    test('finds the part and the place in it for a whole-book position', () {
      expect(locate(parts, 0), (part: 0, offsetMs: 0));
      expect(locate(parts, 1500), (part: 1, offsetMs: 500));
      expect(locate(parts, 3000), (part: 2, offsetMs: 0));
      // Past the end holds at the last part's end.
      expect(locate(parts, 99999), (part: 2, offsetMs: 2999));
      expect(locate(parts, -5), (part: 0, offsetMs: 0));
    });

    test('a book split into files without chapters gets one per part', () {
      final chapters = chaptersOf(const [], parts);
      expect([for (final c in chapters) c.positionMs], [0, 1000, 3000]);
      expect(chapters.first.title, 'Part 1');
      expect(chaptersOf(const [BookChapter(10, 'x')], parts).single.title, 'x');
    });

    test('the chapter playing counts a seek landing just short of it', () {
      const chapters = [
        BookChapter(0),
        BookChapter(60000),
        BookChapter(120000),
      ];
      expect(chapterIndex(chapters, 59800), 1);
      expect(chapterIndex(chapters, 59000), 0);
      expect(chapterIndex(chapters, 500000), 2);
      expect(chapterSpan(chapters, 2, 150000), (start: 120000, end: 150000));
    });
  });

  test('names people the way a byline does', () {
    const ann = BookPerson('1', 'Ann Leckie');
    const john = BookPerson('2', 'John Scalzi');
    const ted = BookPerson('3', 'Ted Chiang');
    expect(names([ann]), 'Ann Leckie');
    expect(names([ann, john]), 'Ann Leckie and John Scalzi');
    expect(names([ann, john, ted]), 'Ann Leckie, John Scalzi and 1 more');
    expect(
      names([ann, john, ted], max: 3),
      'Ann Leckie, John Scalzi and Ted Chiang',
    );
  });

  test('credits one person once per role, in order', () {
    final people = credited([
      (personId: '1', name: 'A', role: 'Author'),
      (personId: '2', name: 'N', role: 'Narrator'),
      (personId: '1', name: 'A', role: 'Author'),
      (personId: '3', name: 'B', role: 'Author'),
    ], 'Author');
    expect([for (final p in people) p.name], ['A', 'B']);
  });

  test('series places order numerically, unnumbered last', () {
    final places = ['10', null, '2.5', '2', '1'];
    places.sort((a, b) => positionValue(a).compareTo(positionValue(b)));
    expect(places, ['1', '2', '2.5', '10', null]);
    expect(seriesLine('3', 'The Expanse'), 'Book 3 of The Expanse');
    expect(seriesLine(null, 'The Expanse'), 'The Expanse');
  });

  test('a file\'s format is its extension, else its container', () {
    expect(fileFormat('/b/Book.EPUB', null), 'epub');
    expect(fileFormat('/b/part', 'mp4'), 'mp4');
    expect(readable('pdf'), isTrue);
    expect(readable('mobi'), isFalse);
    expect(readingOrder(['mobi', 'pdf', 'epub'], (format) => format), [
      'epub',
      'pdf',
      'mobi',
    ]);
  });

  test('dates and identifiers read as people write them', () {
    expect(bookDate('1999'), '1999');
    expect(bookDate('2011-06'), 'June 2011');
    expect(bookDate('2011-06-15'), 'June 15, 2011');
    expect(isbnLabel('9780316129084'), '978-0316129084');
    expect(timeLeft(3 * 3600000 + 4 * 60000), '3 h 4 min left');
    expect(bookLength(48 * 60000), '48 min');
  });

  test('reading progress shows only while a book is part read', () {
    expect(readFraction(played: false, bookProgress: 0.4), 0.4);
    expect(readFraction(played: true, bookProgress: 0.4), isNull);
    expect(readFraction(played: false, bookProgress: 0), isNull);
  });
}
