// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/admin/background_tasks.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

void main() {
  test('every sweep the server names has a label and a line about it', () {
    for (final kind in GBackgroundTaskKind.values) {
      expect(taskLabels, contains(kind.name), reason: kind.name);
      expect(taskAbout, contains(kind.name), reason: kind.name);
    }
  });

  test('every step the server names has a label', () {
    for (final step in GBackgroundStep.values) {
      expect(stepLabels, contains(step.name), reason: step.name);
    }
  });
}
