// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/books/chapter_editor.dart';

void main() {
  group('the chapter editor', () {
    test('reads times as people type them', () {
      expect(parseTimecode('0'), 0);
      expect(parseTimecode('2:03'), 123000);
      expect(parseTimecode('1:02:03'), 3723000);
      expect(parseTimecode('1:02:03.5'), 3723500);
      expect(parseTimecode('1:75'), isNull);
      expect(parseTimecode('1.5:00'), isNull);
      expect(parseTimecode('soon'), isNull);
    });

    test('wants starts in order and within the recording', () {
      expect(chapterProblem([0, 1000, 2000], 3000), isNull);
      expect(chapterProblem([0, 2000, 1000], 3000), contains('Chapter 3'));
      expect(chapterProblem([0, 3000], 3000), contains('after the recording'));
      expect(chapterProblem([0, null], 3000), contains('isn’t a time'));
    });
  });
}
