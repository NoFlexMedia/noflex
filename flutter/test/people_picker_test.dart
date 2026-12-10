// SPDX-License-Identifier: AGPL-3.0-only
//
// Whom to share something with is picked in one place, PeoplePicker
// (DESIGN.md Sharing with people): the directory of everyone on the server
// for a viewer allowed to see it, else an exact username. This fails on
// another file reading the directory.

import 'dart:io';

import 'package:flutter_test/flutter_test.dart';

void main() {
  test('only PeoplePicker reads the people directory', () {
    final readers = [
      for (final file in Directory('lib').listSync(recursive: true))
        if (file is File &&
            file.path.endsWith('.dart') &&
            !file.path.contains('__generated__') &&
            file.readAsStringSync().contains('share_directory'))
          file.path.replaceAll(r'\', '/'),
    ];
    expect(readers, ['lib/widgets/people_picker.dart']);
  });
}
