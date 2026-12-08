// SPDX-License-Identifier: AGPL-3.0-only
//
// The step before a save or a download: what it leaves out by default,
// what each device remembers, and how the choice reaches the server.

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/download_privacy.dart';
import 'package:noflex/features/photos/photo_saving.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  setUp(() => SharedPreferences.setMockInitialValues({}));

  test(
    'a download leaves location out by default, an export keeps it',
    () async {
      expect(
        await rememberedStrip(PhotoSaveKind.download),
        PhotoStripChoice.location,
      );
      expect(
        await rememberedStrip(PhotoSaveKind.export),
        PhotoStripChoice.none,
      );
    },
  );

  test('each kind remembers its own last choice', () async {
    await rememberStrip(PhotoSaveKind.download, PhotoStripChoice.none);
    await rememberStrip(PhotoSaveKind.export, PhotoStripChoice.all);
    expect(
      await rememberedStrip(PhotoSaveKind.download),
      PhotoStripChoice.none,
    );
    expect(await rememberedStrip(PhotoSaveKind.export), PhotoStripChoice.all);
  });

  test('the choice goes on a file’s URL and on a zip', () {
    expect(PhotoStripChoice.none.apply('/a?token=t'), '/a?token=t');
    expect(
      PhotoStripChoice.location.apply('/a?token=t'),
      '/a?token=t&strip=location',
    );
    expect(PhotoStripChoice.all.apply('/a'), '/a?strip=all');
    expect(PhotoStripChoice.none.strip, isNull);
    expect(PhotoStripChoice.all.strip, GPhotoStrip.ALL);
  });

  test('a file sent as something else keeps the extension it was sent as', () {
    expect(sentExtension('inline; filename="IMG_1.jpg"'), '.jpg');
    expect(sentExtension('attachment; filename="Photos.zip"; x'), '.zip');
    expect(sentExtension(null), isNull);
    expect(sentExtension('inline'), isNull);
  });

  Future<PhotoStripChoice?> pump(
    WidgetTester tester, {
    required PhotoSaveKind kind,
    required PhotoStripChoice initial,
    bool others = false,
  }) async {
    PhotoStripChoice? done;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: PhotoPrivacySheet(
            kind: kind,
            title: 'Download',
            action: 'Download',
            initial: initial,
            othersIncluded: others,
            onDone: (choice) => done = choice,
          ),
        ),
      ),
    );
    return done;
  }

  bool? checked(WidgetTester tester, String label) => tester
      .widget<CheckboxListTile>(find.widgetWithText(CheckboxListTile, label))
      .value;

  testWidgets('removing every detail removes location too, and holds it', (
    tester,
  ) async {
    PhotoStripChoice? done;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: PhotoPrivacySheet(
            kind: PhotoSaveKind.download,
            title: 'Download',
            action: 'Download',
            initial: PhotoStripChoice.location,
            onDone: (choice) => done = choice,
          ),
        ),
      ),
    );
    const location = 'Remove location';
    const details = 'Remove all other details (camera, dates…)';
    expect(checked(tester, location), isTrue);
    expect(checked(tester, details), isFalse);

    await tester.tap(find.text(details));
    await tester.pump();
    expect(checked(tester, location), isTrue);
    expect(
      tester
          .widget<CheckboxListTile>(
            find.widgetWithText(CheckboxListTile, location),
          )
          .onChanged,
      isNull,
      reason: 'location can’t come back while everything else goes',
    );

    await tester.tap(find.text(details));
    await tester.pump();
    await tester.tap(find.text(location));
    await tester.pump();
    expect(checked(tester, location), isFalse);
    await tester.tap(find.text('Download').last);
    expect(done, PhotoStripChoice.none);
  });

  testWidgets('an export says why it keeps location', (tester) async {
    await pump(
      tester,
      kind: PhotoSaveKind.export,
      initial: PhotoStripChoice.none,
    );
    expect(find.textContaining('your own backup'), findsOneWidget);
    expect(checked(tester, 'Remove location'), isFalse);
  });

  testWidgets('photos of others are said to come as they were shared', (
    tester,
  ) async {
    await pump(
      tester,
      kind: PhotoSaveKind.download,
      initial: PhotoStripChoice.location,
      others: true,
    );
    expect(find.textContaining('shared with you without'), findsOneWidget);
  });
}
