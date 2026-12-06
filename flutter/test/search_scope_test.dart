// SPDX-License-Identifier: AGPL-3.0-only
//
// Search looks in Photos when it's entered from Photos, and through
// everything otherwise.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  TestWidgetsFlutterBinding.ensureInitialized();
  setUp(() => SharedPreferences.setMockInitialValues({}));

  test('entered from Photos, Search looks in Photos', () {
    final nav = NavService()..selectTab(ShellTab.photos);
    nav.selectTab(ShellTab.search);
    expect(nav.searchPhotos.value, isTrue);

    // Choosing it again keeps where it looks.
    nav.selectTab(ShellTab.search);
    expect(nav.searchPhotos.value, isTrue);
  });

  test('entered from anywhere else, it looks through everything', () {
    final nav = NavService()
      ..selectTab(ShellTab.photos)
      ..selectTab(ShellTab.search)
      ..selectTab(ShellTab.home)
      ..selectTab(ShellTab.search);
    expect(nav.searchPhotos.value, isFalse);
  });

  test('a search button asks for its box', () {
    final nav = NavService();
    final asked = nav.searchAsked.value;
    nav.openSearch(photos: true);
    expect(nav.tab.value, ShellTab.search);
    expect(nav.searchPhotos.value, isTrue);
    expect(nav.searchAsked.value, asked + 1);
  });
}
