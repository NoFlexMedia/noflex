// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:ui' as ui;

import 'package:flutter/rendering.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/models/work.dart';
import 'package:noflex/utils/images.dart';
import 'package:noflex/widgets/artwork.dart';

void main() {
  const work = WorkSummary(id: 'w', kind: 'SERIES', libraryId: 'l', title: 'W');

  /// The colour of the picture's corner, drawn over black.
  Future<int> corner(WidgetTester tester, ArtKind kind) async {
    final key = GlobalKey();
    await tester.pumpWidget(
      MaterialApp(
        home: Center(
          child: RepaintBoundary(
            key: key,
            child: ColoredBox(
              color: Colors.black,
              child: SizedBox(
                width: 300,
                height: 76,
                child: Artwork(work: work, kind: kind, radius: 0),
              ),
            ),
          ),
        ),
      ),
    );
    final boundary =
        key.currentContext!.findRenderObject()! as RenderRepaintBoundary;
    final bytes = await tester.runAsync(() async {
      final image = await boundary.toImage();
      return image.toByteData(format: ui.ImageByteFormat.rawRgba);
    });
    return bytes!.getUint32(0);
  }

  testWidgets('a logo sits on the page with no box behind it', (tester) async {
    expect(await corner(tester, ArtKind.logo), 0x000000FF);
    // A poster keeps its placeholder.
    expect(await corner(tester, ArtKind.poster), isNot(0x000000FF));
  });
}
