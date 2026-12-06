// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/services/background_work.dart';

void main() {
  test('a failed background backup still asks for the next', () async {
    // iOS runs a processing task once: one failure mustn't end backup until
    // the app is next opened.
    var asked = 0;
    await expectLater(
      runThenReschedule(() async => throw Exception('no network'), () async {
        asked++;
      }),
      throwsException,
    );
    expect(asked, 1);
  });
}
