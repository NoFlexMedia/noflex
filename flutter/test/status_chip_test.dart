// SPDX-License-Identifier: AGPL-3.0-only
//
// The app reads statuses as the web and the TV do: every case in the shared
// fixture, which sveltetv/src/lib/status.test.ts holds lib/ts/status.ts to.

import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/utils/status_chip.dart';

void main() {
  final cases =
      (jsonDecode(File('../lib/status-cases.json').readAsStringSync())
              as Map<String, dynamic>)['cases']
          as List<dynamic>;

  for (final raw in cases.cast<Map<String, dynamic>>()) {
    final status = raw['status'] as String;
    final progress = (raw['progress'] as num?)?.toDouble();
    test(
      '${raw['kind']} $status${progress == null ? '' : ' at $progress'}',
      () {
        final chip = raw['kind'] == 'report'
            ? reportChip(status)
            : requestChip(status, progress: progress);
        expect(chip.short, raw['short']);
        expect(chip.label, raw['label']);
        expect(chip.tone.name, raw['tone']);
        expect(chip.icon, raw['icon']);
        expect(chipIcons, contains(chip.icon));
        expect(chip.progress, (raw['meter'] as num?)?.toDouble());
      },
    );
  }
}
