// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/books/book_shelf.dart';
import 'package:noflex/features/books/books.dart';

void main() {
  const leckie = BookPerson('p1', 'Ann Leckie');
  const series = (name: 'Imperial Radch', position: '2');

  test('a book reads its place in its series only when ordered by series', () {
    expect(
      shelfLine(ShelfSort.series, authors: [leckie], series: series),
      'Book 2 of Imperial Radch',
    );
    expect(
      shelfLine(ShelfSort.author, authors: [leckie], series: series),
      'Ann Leckie',
    );
    expect(shelfLine(ShelfSort.series, authors: [leckie]), 'Ann Leckie');
  });

  test('authors head under their surname as the server orders them', () {
    expect(initialOf('Le Guin, Ursula K.'), 'L');
    expect(initialOf('émile'), 'É');
    expect(initialOf('  '), '#');
  });
}
