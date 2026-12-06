// SPDX-License-Identifier: AGPL-3.0-only
//
// What the checksum pre-check asks, for each way photos are sent.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/backup/photo_api.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/tokens.dart';

void main() {
  GraphqlPhotoUploadApi api({bool locked = false, bool restore = false}) =>
      GraphqlPhotoUploadApi(
        GraphqlService(TokenStore()),
        TokenStore(),
        locked: locked,
        restore: restore,
      );

  final sums = ['a' * 64];

  test('backup asks of ordinary Photos, and leaves discards be', () {
    // Restoring would send again everything the storage saver let go.
    final vars = api().checksumsRequest(sums).vars;
    expect(vars.checksums.toList(), sums);
    expect(vars.locked, isFalse);
    expect(vars.restore, isFalse);
  });

  test('a deliberate upload asks to bring discarded originals back', () {
    final vars = api(restore: true).checksumsRequest(sums).vars;
    expect(vars.locked, isFalse);
    expect(vars.restore, isTrue);
  });

  test('the Locked Folder is asked about itself', () {
    // Only what's in the folder counts: a photo out in Photos is begun,
    // which moves it in.
    final vars = api(locked: true, restore: true).checksumsRequest(sums).vars;
    expect(vars.locked, isTrue);
    expect(vars.restore, isTrue);
  });
}
