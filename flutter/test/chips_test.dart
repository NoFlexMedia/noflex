// SPDX-License-Identifier: AGPL-3.0-only
//
// Chips and badges (DESIGN.md): drawn only by widgets/nf_chip.dart, with the
// same padding on both sides whatever they say, and their height from the
// type and padding alone.

import 'dart:io';

import 'package:material_ui/material_ui.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/widgets/nf_chip.dart';
import 'package:phosphor_icons/phosphor_icons.dart';

/// Files that may draw a capsule, and why: none of them is a chip.
const pillsAllowed = {
  'lib/widgets/nf_chip.dart': 'the chip and badge themselves',
  'lib/widgets/nf_button.dart': 'NfButton, a button',
  'lib/features/books/audiobook_player.dart': 'the seek bubble',
  'lib/features/player/player_screen.dart': 'the seek bubble',
  'lib/features/photos/scrubber.dart': 'the month bubble that follows a drag',
  'lib/features/browse/jump_rail.dart':
      'the section bubble that follows a drag',
  'lib/features/music/ui/waveform_bar.dart': 'the time bubble over a scrub',
  'lib/features/books/reader/reader_screen.dart':
      'the search field and the find bar',
  'lib/features/detail/manage_sheet.dart': 'a field’s lock toggle',
  'lib/features/photos/photo_viewer.dart': 'the viewer’s toggle buttons',
  'lib/features/photos/social/photo_thread.dart': 'the like toggle',
  'lib/features/photos/editor/editor_page.dart': 'the tool tabs',
  'lib/features/shell/app_shell.dart': 'the navigation bar’s indicator',
  'lib/features/detail/work_detail_screen.dart': 'a rating meter',
  'lib/features/rooms/watch_rooms_screen.dart':
      'the wait that stands in for the Start button',
};

void main() {
  group('padding is symmetric', () {
    Future<void> check(
      WidgetTester tester,
      Widget chip, {
      required NfChipSize size,
      double? width,
    }) async {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Stack(
              children: [
                // A tight width, as a Positioned across a card gives one.
                Positioned(left: 0, top: 0, width: width ?? 600, child: chip),
              ],
            ),
          ),
        ),
      );
      final metrics = NfChipMetrics.of(size);
      final outer = find.descendant(
        of: find.byWidget(chip),
        matching: find.byType(DecoratedBox),
      );
      final row = find.descendant(
        of: find.byWidget(chip),
        matching: find.byType(Row),
      );
      final box = tester.getRect(outer.first);
      final content = tester.getRect(row.first);
      final left = content.left - box.left;
      final right = box.right - content.right;
      expect(
        (left - right).abs(),
        lessThanOrEqualTo(1),
        reason: 'left $left, right $right',
      );
      expect(left, closeTo(metrics.padX + NfChipMetrics.border, 1));
      expect(box.height, closeTo(metrics.height, 0.5));
      final label = tester.getRect(
        find.descendant(of: row.first, matching: find.byType(Text)).first,
      );
      expect(label.center.dy, closeTo(box.center.dy, 1));
    }

    for (final size in NfChipSize.values) {
      for (final label in ['Queued', 'Pending approval', 'W']) {
        testWidgets('$label, ${size.name}', (tester) async {
          await check(tester, NfChip(label, size: size), size: size);
        });
        testWidgets('$label with an icon, ${size.name}', (tester) async {
          await check(
            tester,
            NfChip(label, size: size, icon: PhosphorIconsRegular.queue),
            size: size,
          );
        });
      }
      testWidgets('a status with progress, ${size.name}', (tester) async {
        await check(
          tester,
          NfStatusChip.request('DOWNLOADING', progress: 0.4, size: size),
          size: size,
        );
      });
      testWidgets('a removable filter, ${size.name}', (tester) async {
        await check(
          tester,
          NfChip('Drama', size: size, onRemove: () {}),
          size: size,
        );
      });
      testWidgets('a label cut short, ${size.name}', (tester) async {
        await check(
          tester,
          NfChip(
            'A label far too long for the space it has been given here',
            size: size,
            icon: PhosphorIconsRegular.tag,
          ),
          size: size,
          width: 140,
        );
        expect(tester.takeException(), isNull);
      });
    }
  });

  testWidgets('a compact status chip names its whole status', (tester) async {
    final handle = tester.ensureSemantics();
    await tester.pumpWidget(
      MaterialApp(home: Scaffold(body: NfStatusChip.request('PENDING'))),
    );
    expect(find.text('Pending'), findsOneWidget);
    expect(find.bySemanticsLabel('Pending approval'), findsOneWidget);
    handle.dispose();
  });

  testWidgets('a count badge is at least as wide as it is tall', (
    tester,
  ) async {
    for (final count in [3, 42, 1000]) {
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(body: Center(child: NfBadge(count))),
        ),
      );
      final box = tester.getRect(find.byType(Container).last);
      expect(box.width, greaterThanOrEqualTo(box.height));
      if (count > 99) expect(find.text('99+'), findsOneWidget);
    }
  });

  test('chips and badges come only from nf_chip.dart', () {
    final material = RegExp(
      r'(^|[^A-Za-z0-9_])(Chip|FilterChip|InputChip|ChoiceChip|ActionChip|RawChip|Badge)\(',
    );
    final declared = RegExp(r'class\s+_?\w*(Chip|Badge|Pill)\b');
    final pill = RegExp(
      r'NfRadii\.pill|StadiumBorder\(|circular\(\s*(99|999|100)\b',
    );
    final problems = <String>[];
    final sources = Directory('lib')
        .listSync(recursive: true)
        .whereType<File>()
        .where(
          (file) =>
              file.path.endsWith('.dart') &&
              !file.path.contains('__generated__'),
        );
    for (final file in sources) {
      final path = file.path.replaceAll(r'\', '/');
      if (path == 'lib/widgets/nf_chip.dart') continue;
      final lines = file.readAsLinesSync();
      for (var i = 0; i < lines.length; i++) {
        final line = lines[i];
        if (line.trimLeft().startsWith('//')) continue;
        final where = '$path:${i + 1}';
        if (material.hasMatch(line)) {
          problems.add('$where: a Material chip or badge; use NfChip/NfBadge');
        }
        if (declared.hasMatch(line)) {
          problems.add('$where: a chip of its own; use NfChip/NfBadge');
        }
        // A skeleton stands in for a button or avatar while it loads.
        if (pill.hasMatch(line) &&
            !line.contains('NfSkeleton(') &&
            !pillsAllowed.containsKey(path)) {
          problems.add(
            '$where: a hand-rolled capsule; use NfChip/NfBadge, or add the '
            'file to pillsAllowed with why it is not a chip',
          );
        }
      }
    }
    expect(problems, isEmpty, reason: problems.join('\n'));
  });
}
