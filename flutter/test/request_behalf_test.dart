// SPDX-License-Identifier: AGPL-3.0-only
//
// Requests made for someone else, or by the watchlist: whom `requestMedia`
// names, and how cards and history say who asked.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/discover/my_requests.dart';
import 'package:noflex/features/discover/request_sheet.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';

void main() {
  group('forUserInput', () {
    test('an administrator asking for someone names them', () {
      expect(forUserInput('sam', admin: true), 'sam');
    });

    test('“Me” sends nothing', () {
      expect(forUserInput(null, admin: true), isNull);
      expect(forUserInput('', admin: true), isNull);
    });

    test('anyone else never sends it', () {
      expect(forUserInput('sam', admin: false), isNull);
    });
  });

  group('askedLabel', () {
    String label({
      bool mine = true,
      bool onBehalf = false,
      GRequestOrigin origin = GRequestOrigin.NOFLEX,
    }) => askedLabel(mine: mine, onBehalf: onBehalf, origin: origin);

    test('their own request', () {
      expect(label(), 'You asked');
    });

    test('one they joined', () {
      expect(label(mine: false, onBehalf: true), 'You asked too');
    });

    test('one an administrator made for them', () {
      expect(label(onBehalf: true), 'Requested for you by an administrator');
    });

    test('one their watchlist made', () {
      expect(label(origin: GRequestOrigin.WATCHLIST), 'From your Watchlist');
    });
  });

  group('createdForLabel', () {
    const names = {'admin': 'Alex', 'sam': 'Sam'};

    test('made by the requester says nothing more', () {
      expect(
        createdForLabel(
          actor: 'sam',
          requester: 'sam',
          requesterName: 'Sam',
          names: names,
        ),
        isNull,
      );
    });

    test('made by an administrator names both', () {
      expect(
        createdForLabel(
          actor: 'admin',
          requester: 'sam',
          requesterName: 'Sam',
          names: names,
        ),
        'Requested by Alex for Sam',
      );
    });

    test('an administrator no longer listed', () {
      expect(
        createdForLabel(actor: 'gone', requester: 'sam', requesterName: 'Sam'),
        'Requested by an administrator for Sam',
      );
    });

    test('without an actor or requester there is nothing to say', () {
      expect(
        createdForLabel(actor: null, requester: 'sam', requesterName: 'Sam'),
        isNull,
      );
      expect(
        createdForLabel(actor: 'admin', requester: null, requesterName: null),
        isNull,
      );
    });
  });
}
