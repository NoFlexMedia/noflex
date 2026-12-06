// SPDX-License-Identifier: AGPL-3.0-only
//
// Adding to the Locked Folder isn't skipped for what ordinary Photos has.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/backup/photo_api.dart';
import 'package:noflex/services/graphql.dart';
import 'package:noflex/services/tokens.dart';

void main() {
  test('the checksum check isn’t asked about a Locked Folder upload', () async {
    // It answers only for ordinary Photos: a photo there would be skipped
    // rather than reach the folder. Beginning it asks the right side.
    final api = GraphqlPhotoUploadApi(
      GraphqlService(TokenStore()),
      TokenStore(),
      locked: true,
    );
    expect(await api.checksumsPresent(['a' * 64]), isEmpty);
  });
}
