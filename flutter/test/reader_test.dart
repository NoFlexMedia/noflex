// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:convert';
import 'dart:io';
import 'dart:ui';

import 'package:archive/archive.dart';
import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/books/reader/reader_screen.dart';
import 'package:noflex/features/downloads/download_models.dart';
import 'package:noflex/features/downloads/downloads_service.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:noflex/services/toast_service.dart';
import 'package:noflex/services/tokens.dart';
import 'package:noflex/services/watch_state.dart';
import 'package:noflex/theme.dart';
import 'package:shared_preferences/shared_preferences.dart';

/// No server: every request fails as it does offline.
class _Offline extends Fake implements GraphqlService {
  @override
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async => throw const ServerUnreachable();
}

/// One downloaded book.
class _Downloads extends Fake implements DownloadsService {
  _Downloads(this.item, this.path);
  final OfflineItem item;
  final String path;

  @override
  OfflineItem? completedFor(String workId) =>
      workId == item.work.id ? item : null;

  @override
  Future<String?> localPathOf(OfflineItem item) async => path;
}

List<int> _zip(Map<String, List<int>> files) {
  final archive = Archive();
  files.forEach((name, bytes) {
    archive.addFile(ArchiveFile(name, bytes.length, bytes));
  });
  return ZipEncoder().encode(archive);
}

List<int> _epub(Map<String, String> chapters) {
  final ids = chapters.keys.toList();
  return _zip({
    'mimetype': utf8.encode('application/epub+zip'),
    'META-INF/container.xml': utf8.encode(
      '<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0">'
      '<rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>',
    ),
    'OEBPS/content.opf': utf8.encode(
      '<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0">'
      '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Test Book</dc:title></metadata>'
      '<manifest>${[for (final id in ids) '<item id="$id" href="text/$id.xhtml" media-type="application/xhtml+xml"/>'].join()}'
      '<item id="nav" href="nav.xhtml" media-type="application/xhtml+xml" properties="nav"/></manifest>'
      '<spine>${[for (final id in ids) '<itemref idref="$id"/>'].join()}</spine></package>',
    ),
    'OEBPS/nav.xhtml': utf8.encode(
      '<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body>'
      '<nav epub:type="toc"><ol>${[for (final id in ids) '<li><a href="text/$id.xhtml">Chapter $id</a></li>'].join()}</ol></nav></body></html>',
    ),
    for (final MapEntry(key: id, value: body) in chapters.entries)
      'OEBPS/text/$id.xhtml': utf8.encode(
        '<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>$id</title></head>'
        '<body>$body</body></html>',
      ),
  });
}

/// A comic of one 1×1 page.
List<int> _cbz() => _zip({
  'page1.png': base64Decode(
    'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
  ),
});

const _phone = Size(412, 915);
const _turned = Size(960, 432);

/// A Nothing Phone 2's camera: a hole at the top centre held upright, at
/// the left once turned.
const _topHole = Rect.fromLTRB(190, 8, 222, 36);
const _leftHole = Rect.fromLTRB(8, 200, 36, 232);

void _window(
  WidgetTester tester,
  Size size, {
  EdgeInsets bars = EdgeInsets.zero,
  Rect? hole,
  double keyboard = 0,
}) {
  // As Android reports them: the bars while they show, merged with the hole.
  final padding = FakeViewPadding(
    left: bars.left,
    top: bars.top,
    right: bars.right,
    bottom: bars.bottom,
  );
  tester.view
    ..devicePixelRatio = 1
    ..physicalSize = size
    ..viewPadding = padding
    ..padding = padding
    ..viewInsets = FakeViewPadding(bottom: keyboard)
    ..displayFeatures = [
      if (hole != null)
        DisplayFeature(
          bounds: hole,
          type: DisplayFeatureType.cutout,
          state: DisplayFeatureState.unknown,
        ),
    ];
  addTearDown(tester.view.reset);
}

Future<void> _settle(WidgetTester tester, {int frames = 12}) async {
  for (var i = 0; i < frames; i++) {
    await tester.pump(const Duration(milliseconds: 100));
  }
}

Rect _rectOf(WidgetTester tester, Element element) =>
    tester.getRect(find.byElementPredicate((e) => identical(e, element)));

void main() {
  late Directory dir;
  final words = List.generate(1200, (i) => 'word$i').join(' ');

  WorkSummary book({double? progress}) => WorkSummary(
    id: 'book-1',
    kind: 'BOOK',
    libraryId: 'l',
    title: 'Test Book',
    userData: progress == null ? null : WatchData(bookProgress: progress),
  );

  /// Keeps [work] on the device as [bytes] in [format], with no server.
  void download(WorkSummary work, List<int> bytes, String format) {
    final path = '${dir.path}/${work.id}.$format';
    File(path).writeAsBytesSync(bytes);
    getIt
      ..registerSingleton(NavService())
      ..registerSingleton(ToastService())
      ..registerSingleton(WatchStateService())
      ..registerSingleton<GraphqlService>(_Offline())
      ..registerSingleton<DownloadsService>(
        _Downloads(
          OfflineItem(
            accountId: 'u',
            work: work,
            partIndex: 0,
            origin: OfflineOrigin.manual,
            status: OfflineStatus.complete,
            sizeBytes: bytes.length,
            fileName: 'Test Book [${work.id}].$format',
            addedAt: DateTime(2026),
          ),
          path,
        ),
      );
  }

  /// Opens [work] as every entry point does, Downloads' included.
  Future<void> open(WidgetTester tester, WorkSummary work) async {
    await tester.pumpWidget(
      MaterialApp(navigatorKey: rootNavigatorKey, home: const SizedBox()),
    );
    unawaited(openReader(work));
    await _settle(tester);
  }

  /// Closes the book, which ends [openReader] for the next test.
  Future<void> close(WidgetTester tester) async {
    rootNavigatorKey.currentState!.popUntil((route) => route.isFirst);
    await _settle(tester, frames: 8);
    expect(readerOpening.value, isNull);
    await tester.pumpWidget(const SizedBox());
  }

  /// The page's words, not the chrome's.
  Finder bookText() => find.byWidgetPredicate(
    (w) => w is RichText && w.text.toPlainText().startsWith('word'),
  );

  Finder pageNumbers() => find.byWidgetPredicate(
    (w) => w is Text && RegExp(r'^\d+ / \d+$').hasMatch(w.data ?? ''),
  );

  setUp(() {
    // A test that failed with a book open leaves it opening.
    readerOpening.value = null;
    SharedPreferences.setMockInitialValues({});
    dir = Directory.systemTemp.createTempSync('reader-test');
  });
  tearDown(() async {
    await getIt.reset();
    dir.deleteSync(recursive: true);
  });

  group('cutouts', () {
    testWidgets(
      'held upright, the chrome and running heads sit below the hole',
      (tester) async {
        _window(
          tester,
          _phone,
          bars: const EdgeInsets.only(top: 36, bottom: 24),
          hole: _topHole,
        );
        final work = book();
        download(work, _epub({'one': '<p>$words</p>'}), 'epub');
        await open(tester, work);

        // The header's title, and the chapter in it and atop the page.
        expect(tester.getRect(find.text('Test Book')).top, greaterThan(36));
        final chapters = find.text('Chapter one').evaluate().toList();
        expect(chapters, hasLength(2));
        for (final chapter in chapters) {
          expect(_rectOf(tester, chapter).top, greaterThan(36));
        }
        // The words start below the running head.
        for (final text in bookText().evaluate()) {
          expect(_rectOf(tester, text).top, greaterThanOrEqualTo(36 + 44));
        }
        // The progress along the foot clears the gesture bar.
        expect(
          tester.getRect(find.textContaining('% · ')).bottom,
          lessThanOrEqualTo(_phone.height - 24),
        );
        final pages = tester.widget<Text>(pageNumbers()).data;

        // Reading: the chrome and the bars go, and the hole stays in the
        // view padding.
        await _settle(tester, frames: 35);
        _window(
          tester,
          _phone,
          bars: const EdgeInsets.only(top: 36),
          hole: _topHole,
        );
        await _settle(tester, frames: 3);
        for (final chapter in find.text('Chapter one').evaluate()) {
          expect(_rectOf(tester, chapter).top, greaterThan(36));
        }
        expect(
          tester.getRect(pageNumbers()).bottom,
          lessThanOrEqualTo(_phone.height - 14),
        );
        // Laid out once for reading: the bars going moves no words.
        expect(tester.widget<Text>(pageNumbers()).data, pages);
        await close(tester);
      },
      variant: TargetPlatformVariant.only(TargetPlatform.android),
    );

    testWidgets(
      'turned on its side, both pages of a spread and the chrome clear the hole',
      (tester) async {
        // A big phone: a spread needs 900 across clear of the hole, as the
        // web's reader has, whose viewport stops at a cutout too.
        _window(
          tester,
          _turned,
          bars: const EdgeInsets.only(left: 36, bottom: 16),
          hole: _leftHole,
        );
        final work = book();
        download(work, _epub({'one': '<p>$words</p><p>$words</p>'}), 'epub');
        await open(tester, work);

        // Two pages side by side, each with its running head and number.
        final numbers = pageNumbers().evaluate().toList();
        expect(numbers, hasLength(2));
        for (final element in [
          ...numbers,
          ...find.text('Chapter one').evaluate(),
          ...bookText().evaluate(),
        ]) {
          expect(_rectOf(tester, element).left, greaterThanOrEqualTo(36));
        }
        expect(
          tester.getRect(find.byTooltip('Close the book')).left,
          greaterThanOrEqualTo(36),
        );
        expect(
          tester.getRect(find.byType(Slider)).left,
          greaterThanOrEqualTo(36),
        );
        await close(tester);
      },
      variant: TargetPlatformVariant.only(TargetPlatform.android),
    );

    testWidgets('a comic’s page fills the screen, hole and all', (
      tester,
    ) async {
      _window(
        tester,
        _phone,
        bars: const EdgeInsets.only(top: 36, bottom: 24),
        hole: _topHole,
      );
      final work = book();
      download(work, _cbz(), 'cbz');
      await open(tester, work);

      expect(tester.getRect(find.byType(Image)), Offset.zero & _phone);
      expect(
        tester.getRect(find.byTooltip('Close the book')).top,
        greaterThan(36),
      );
      await close(tester);
    }, variant: TargetPlatformVariant.only(TargetPlatform.android));
  });

  group('offline', () {
    testWidgets('a download opens where the server last had it, with search', (
      tester,
    ) async {
      _window(tester, _phone);
      final work = book(progress: 0.6);
      download(
        work,
        _epub({'one': '<p>$words</p>', 'two': '<p>$words</p>'}),
        'epub',
      );
      await open(tester, work);

      final progress = tester.widget<Text>(find.textContaining('% · ')).data!;
      expect(int.parse(progress.split('%').first), inInclusiveRange(55, 65));
      expect(find.byTooltip('Search in book'), findsOneWidget);
      expect(find.byTooltip('Contents'), findsOneWidget);
      await close(tester);
    });

    testWidgets('a place kept on this device wins over the last synced one', (
      tester,
    ) async {
      _window(tester, _phone);
      SharedPreferences.setMockInitialValues({
        'noflex.readingPlace.book-1': jsonEncode({
          'locator': 'page:1',
          'fraction': 0.9,
          'at': '2026-12-01T00:00:00Z',
        }),
      });
      final work = book(progress: 0.2);
      download(
        work,
        _epub({'one': '<p>$words</p>', 'two': '<p>$words</p>'}),
        'epub',
      );
      await open(tester, work);

      final progress = tester.widget<Text>(find.textContaining('% · ')).data!;
      expect(int.parse(progress.split('%').first), greaterThanOrEqualTo(85));
      await close(tester);
    });
  });

  testWidgets('search results sit above the keyboard, the match in view', (
    tester,
  ) async {
    _window(tester, _phone, keyboard: 300);
    final work = book();
    download(work, _epub({'one': '<p>$words</p>'}), 'epub');
    await open(tester, work);
    final above = _phone.height - 300;

    await tester.tap(find.byTooltip('Search in book'));
    await _settle(tester, frames: 5);
    expect(tester.testTextInput.isVisible, isTrue);
    await tester.enterText(find.byType(TextField), 'word1');
    await _settle(tester, frames: 8);
    expect(find.text('311 matches'), findsOneWidget);
    expect(
      tester.getRect(find.byType(ListView)).bottom,
      lessThanOrEqualTo(above),
    );

    // The first match, then thirty on.
    await tester.testTextInput.receiveAction(TextInputAction.search);
    await _settle(tester, frames: 5);
    for (var i = 0; i < 30; i++) {
      await tester.tap(find.byTooltip('Next match'));
      await tester.pump(const Duration(milliseconds: 50));
    }
    await _settle(tester, frames: 3);
    expect(find.text('31 of 311'), findsOneWidget);

    // The list again: it calls no keyboard up over itself, and the match
    // showing is scrolled into the part above the one that's up.
    tester.testTextInput.hide();
    await tester.tap(find.byTooltip('All matches'));
    await _settle(tester, frames: 5);
    expect(tester.testTextInput.isVisible, isFalse);
    final list = tester.getRect(find.byType(ListView));
    expect(list.bottom, lessThanOrEqualTo(above));
    final shown = tester.getRect(
      find.byWidgetPredicate(
        (w) =>
            w is Ink &&
            w.decoration is BoxDecoration &&
            (w.decoration! as BoxDecoration).color == NfColors.surface2,
      ),
    );
    expect(shown.top, greaterThanOrEqualTo(list.top));
    expect(shown.bottom, lessThanOrEqualTo(list.bottom));
    await close(tester);
  });
}
