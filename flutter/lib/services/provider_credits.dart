// SPDX-License-Identifier: AGPL-3.0-only
//
// How to credit each provider, by plugin id: what a page shows from one
// outside the library, and the player's skip markers. Read once, by whatever
// first shows one.

import 'dart:async';

import 'package:signals_flutter/signals_flutter.dart';

import '../di.dart';
import '../graphql/queries/__generated__/provider_credits.req.gql.dart';
import '../graphql/queries/fragments/__generated__/provider_attribution_fields.data.gql.dart';
import 'graphql.dart';

class ProviderCredits {
  final byProvider = signal<Map<String, GProviderAttributionFields>>(const {});
  var _asked = false;

  void ensure() {
    if (_asked) return;
    _asked = true;
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(GProviderCreditsReq());
      byProvider.value = {
        for (final credit in data.providerAttributions) credit.provider: credit,
      };
    } on Exception {
      // Asked again by whatever shows one next.
      _asked = false;
    }
  }
}
