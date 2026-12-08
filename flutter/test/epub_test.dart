// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:convert';

import 'package:archive/archive.dart';
import 'package:flutter/widgets.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/books/reader/epub.dart';
import 'package:noflex/features/books/reader/epub_view.dart';
import 'package:noflex/features/books/reader/reader_types.dart';

Archive _epub(Map<String, String> chapters, {bool nav = true}) {
  final archive = Archive();
  void add(String name, String text) {
    final bytes = utf8.encode(text);
    archive.addFile(ArchiveFile(name, bytes.length, bytes));
  }

  add('mimetype', 'application/epub+zip');
  add(
    'META-INF/container.xml',
    '<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">'
        '<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
  );
  final ids = chapters.keys.toList();
  add(
    'OEBPS/content.opf',
    '<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0">'
        '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Test Book</dc:title></metadata>'
        '<manifest>${[for (final id in ids) '<item id="$id" href="text/$id.xhtml" media-type="application/xhtml+xml"/>'].join()}'
        '${nav ? '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/>' : ''}</manifest>'
        '<spine>${[for (final id in ids) '<itemref idref="$id"/>'].join()}</spine></package>',
  );
  if (nav) {
    add(
      'OEBPS/nav.xhtml',
      '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>'
          '<nav epub:type="toc"><ol>${[for (final id in ids) '<li><a href="text/$id.xhtml#top">Chapter $id</a></li>'].join()}</ol></nav></body></html>',
    );
  }
  chapters.forEach((id, body) {
    add(
      'OEBPS/text/$id.xhtml',
      '<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>$id</title></head>'
          '<body>$body</body></html>',
    );
  });
  return archive;
}

void main() {
  test('reads the spine and the table of contents', () {
    final book = EpubPackage.open(
      _epub({'one': '<p>A</p>', 'two': '<p>B</p>'}),
    );
    expect(book.title, 'Test Book');
    expect([for (final s in book.sections) s.id], ['one', 'two']);
    expect(
      [for (final e in book.toc) (e.label, e.section, e.fragment)],
      [('Chapter one', 0, 'top'), ('Chapter two', 1, 'top')],
    );
  });

  test('parses the web reader\'s CFIs', () {
    final cfi = parseCfi('epubcfi(/6/14[ch3]!/4/2/10/1:345)')!;
    expect(cfi.spine, 6);
    expect(cfi.spineId, 'ch3');
    expect([for (final s in cfi.steps) s.index], [2, 10, 1]);
    expect(cfi.offset, 345);
    expect(parseCfi('page:3'), isNull);
  });

  test('a place in a chapter goes to a CFI and back', () async {
    final book = EpubPackage.open(
      _epub({
        'one':
            '<h1 id="top">Title</h1>\n<p>First   paragraph,\n  with <em>emphasis</em> and more.</p>'
            '<div><p>Second&nbsp;one.</p><img src="../missing.png"/></div>',
      }),
    );
    final chapter = await book.chapter(0);
    expect(
      [for (final b in chapter.blocks) b.text],
      ['Title', 'First paragraph, with emphasis and more.', 'Second one.', ''],
    );
    // "emphasis" in the second paragraph: inside the <em>, which is the
    // paragraph's first element.
    final at = chapter.blocks[1].text.indexOf('emphasis') + 2;
    final path = chapter.cfiPath(1, at);
    expect(path, '/4/2/1:2');
    final parsed = parseCfi('epubcfi(/6/2[one]!/4$path)')!;
    expect(chapter.resolve(parsed.steps, parsed.offset), (
      block: 1,
      offset: at,
    ));
    // Whitespace that collapsed still counts in the node, as a browser's does.
    final and = chapter.blocks[1].text.indexOf('and more');
    expect(chapter.cfiPath(1, and), '/4/3:1');
    expect(chapter.ids['top'], (block: 0, offset: 0));
  });

  testWidgets('pages hold every line once, in order', (tester) async {
    final words = List.generate(900, (i) => 'word$i').join(' ');
    final book = EpubPackage.open(
      _epub({'one': '<p>$words</p><p>Short.</p><h2>Next</h2><p>$words</p>'}),
    );
    final chapter = await book.chapter(0);
    final metrics = BookPageMetrics(
      const Size(400, 640),
      const ReaderSettings(),
    );
    final pages = paginate(chapter, metrics);
    expect(pages.length, greaterThan(3));
    final text = <int, StringBuffer>{};
    for (final page in pages) {
      for (final slice in page.slices) {
        final block = chapter.blocks[slice.block].text;
        (text[slice.block] ??= StringBuffer()).write(
          block.substring(slice.start, slice.end),
        );
      }
    }
    for (final (index, block) in chapter.blocks.indexed) {
      expect(
        text[index].toString().replaceAll(' ', ''),
        block.text.replaceAll(' ', ''),
      );
    }
    // A heading is never left alone at the foot of a page.
    for (final page in pages) {
      final last = page.slices.last;
      if (chapter.blocks[last.block].heading > 0) {
        expect(page.slices.length, 1);
      }
    }
  });
}
