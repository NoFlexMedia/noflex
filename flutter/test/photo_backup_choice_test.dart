// SPDX-License-Identifier: AGPL-3.0-only
//
// Turning on backup: it starts from the camera's own folder, never from
// everything on the phone, and only once the viewer has said what to send.

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/backup/backup_choice.dart';
import 'package:noflex/features/photos/backup/backup_settings.dart';
import 'package:noflex/features/photos/backup/device_library.dart';
import 'package:noflex/widgets/nf_button.dart';

void main() {
  test('the camera folder is DCIM/Camera, however the path is written', () {
    expect(isCameraFolder('DCIM/Camera/'), isTrue);
    expect(isCameraFolder('DCIM/Camera'), isTrue);
    expect(isCameraFolder('/dcim/camera/'), isTrue);
    expect(isCameraFolder('Pictures/Screenshots/'), isFalse);
    expect(isCameraFolder('Movies/Screen recordings/'), isFalse);
    expect(isCameraFolder('DCIM/Screenshots/'), isFalse);
    // Another app's folder that happens to be called Camera.
    expect(isCameraFolder('Pictures/Camera/'), isFalse);
    expect(isCameraFolder(null), isFalse);
  });

  test('albums not chosen yet stay unchosen through saving', () {
    const fresh = BackupSettings();
    expect(fresh.albumIds, isNull);
    expect(BackupSettings.fromJson(fresh.toJson()).albumIds, isNull);
    final chosen = fresh.copyWith(enabled: true, albumIds: {'camera'});
    expect(BackupSettings.fromJson(chosen.toJson()).albumIds, {'camera'});
  });

  const camera = DeviceAlbum(
    id: 'camera',
    name: 'Camera',
    count: 12,
    isCamera: true,
  );
  const screenshots = DeviceAlbum(id: 'shots', name: 'Screenshots', count: 3);
  const recordings = DeviceAlbum(
    id: 'recordings',
    name: 'Screen recordings',
    count: 2,
  );
  const saved = DeviceAlbum(id: 'saved', name: 'Download', count: 1);

  Future<List<Set<String>>> pump(
    WidgetTester tester,
    List<DeviceAlbum> albums,
  ) async {
    final done = <Set<String>>[];
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: BackupChoiceSheet(albums: albums, onDone: done.add),
        ),
      ),
    );
    return done;
  }

  bool ticked(WidgetTester tester, String name) => tester
      .widget<CheckboxListTile>(
        find.ancestor(
          of: find.text(name),
          matching: find.byType(CheckboxListTile),
        ),
      )
      .value!;

  NfButton start(WidgetTester tester) =>
      tester.widget<NfButton>(find.widgetWithText(NfButton, 'Start backup'));

  testWidgets('only the camera folder is chosen to begin with', (tester) async {
    final done = await pump(tester, [screenshots, camera, recordings, saved]);
    expect(ticked(tester, 'Camera'), isTrue);
    expect(ticked(tester, 'Screenshots'), isFalse);
    expect(ticked(tester, 'Screen recordings'), isFalse);
    expect(ticked(tester, 'Download'), isFalse);
    // Nothing starts until the viewer says so.
    expect(done, isEmpty);

    await tester.tap(find.text('Start backup'));
    expect(done, [
      {'camera'},
    ]);
  });

  testWidgets('chosen albums go with the camera folder or instead of it', (
    tester,
  ) async {
    final done = await pump(tester, [camera, screenshots, saved]);
    await tester.tap(find.text('Download'));
    await tester.pump();
    await tester.tap(find.text('Camera'));
    await tester.pump();
    expect(ticked(tester, 'Camera'), isFalse);
    expect(ticked(tester, 'Download'), isTrue);

    await tester.tap(find.text('Start backup'));
    expect(done, [
      {'saved'},
    ]);
  });

  testWidgets('with nothing chosen there’s nothing to start', (tester) async {
    final done = await pump(tester, [screenshots, saved]);
    expect(find.textContaining('no camera folder'), findsOneWidget);
    expect(ticked(tester, 'Screenshots'), isFalse);
    expect(start(tester).onPressed, isNull);

    await tester.tap(find.text('Download'));
    await tester.pump();
    expect(start(tester).onPressed, isNotNull);
    await tester.tap(find.text('Start backup'));
    expect(done, [
      {'saved'},
    ]);
  });

  testWidgets('backup that’s on keeps at least one album', (tester) async {
    Set<String>? changed;
    await tester.pumpWidget(
      MaterialApp(
        home: Scaffold(
          body: BackupAlbumList(
            albums: const [camera, screenshots],
            chosen: const {'camera'},
            keepOne: true,
            onChanged: (next) => changed = next,
          ),
        ),
      ),
    );
    await tester.tap(find.text('Camera'));
    expect(changed, isNull);
    await tester.tap(find.text('Screenshots'));
    expect(changed, {'camera', 'shots'});
  });
}
