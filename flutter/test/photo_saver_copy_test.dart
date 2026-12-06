// SPDX-License-Identifier: AGPL-3.0-only
//
// What the info panel and You → Photos say of the storage saver.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/photos/photos_settings.dart';
import 'package:noflex/features/photos/viewer_info.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

void main() {
  test('a photo the saver kept says why', () {
    expect(
      keptAs(
        fidelity: GPhotoFidelity.OPTIMIZED,
        hasOriginal: true,
        keptOriginal: GPhotoKeptReason.RAW,
      ),
      'Storage saver · original kept: it’s a RAW file',
    );
    expect(
      keptAs(
        fidelity: GPhotoFidelity.OPTIMIZED,
        hasOriginal: true,
        keptOriginal: GPhotoKeptReason.COMPACT,
      ),
      'Storage saver · original kept: already compact',
    );
    expect(
      keptAs(
        fidelity: GPhotoFidelity.ORIGINAL,
        hasOriginal: true,
        keptOriginal: GPhotoKeptReason.COMPACT,
      ),
      'Original',
    );
  });

  test('an AVIF copy is never past 88 MP', () {
    expect(
      sizeNote(GPhotoImageFormat.AVIF, GPhotoCopySize.MP_50),
      'Larger photos are scaled down to 50 megapixels.',
    );
    expect(
      sizeNote(GPhotoImageFormat.AVIF, GPhotoCopySize.FULL),
      contains('88 megapixels'),
    );
    expect(
      sizeNote(GPhotoImageFormat.JPEG, GPhotoCopySize.FULL),
      'Copies keep every pixel.',
    );
  });
}
