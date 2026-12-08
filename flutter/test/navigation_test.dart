// SPDX-License-Identifier: AGPL-3.0-only

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/shell/navigation.dart';

void main() {
  test('nothing arranged is the default order, Home first', () {
    expect(arrange(const []), defaultOrder);
    expect(defaultOrder.first, homeId);
    expect(
      defaultOrder.indexOf('category:SHOWS'),
      lessThan(defaultOrder.indexOf('photos')),
    );
  });

  test('unknown ids and repeats drop out, and Home leads', () {
    final arranged = arrange(const ['photos', 'nowhere', 'photos', 'home']);
    expect(arranged.first, homeId);
    expect(arranged[1], 'photos');
    expect(arranged.where((id) => id == 'photos'), hasLength(1));
    expect(arranged, isNot(contains('nowhere')));
    expect(arranged.toSet(), defaultOrder.toSet());
  });

  test(
    'a destination an order leaves out goes after its default neighbour',
    () {
      // Saved before Discover and the categories after Movies existed.
      final arranged = arrange(const [
        'home',
        'watch-together',
        'category:MOVIES',
        'search',
        'photos',
      ]);
      expect(arranged.sublist(0, 5), [
        'home',
        'watch-together',
        'category:MOVIES',
        'category:SHOWS',
        'category:ANIME',
      ]);
      expect(
        arranged.indexOf('discover'),
        arranged.indexOf('category:PHOTOS') + 1,
      );
      expect(arranged.indexOf('collections'), arranged.indexOf('photos') + 1);
    },
  );
}
