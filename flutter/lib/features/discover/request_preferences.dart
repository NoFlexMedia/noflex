// SPDX-License-Identifier: AGPL-3.0-only
//
// What the viewer chooses for their own requests, above their list in
// You → Requests. Only what their policy allows shows.

import 'dart:async';

import 'package:ferry/ferry.dart';
import 'package:material_ui/material_ui.dart';
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/request_preferences.req.gql.dart';
import '../../graphql/queries/__generated__/set_request_preferences.req.gql.dart';
import '../../services/graphql.dart';
import '../../services/toast_service.dart';
import '../../widgets/nf_state.dart';
import '../account/account_widgets.dart';

/// Whether adding to the watchlist requests the title. Nothing while it
/// loads or can't be read, as it's there only when the policy allows it.
class RequestPreferencesPanel extends StatefulWidget {
  const RequestPreferencesPanel({super.key});

  @override
  State<RequestPreferencesPanel> createState() =>
      _RequestPreferencesPanelState();
}

class _RequestPreferencesPanelState extends State<RequestPreferencesPanel> {
  final _watchlist = signal<bool?>(null);
  final _allowed = signal(false);

  @override
  void initState() {
    super.initState();
    unawaited(_load());
  }

  Future<void> _load() async {
    try {
      final data = await getIt<GraphqlService>().run(
        GRequestPreferencesReq((b) => b..fetchPolicy = FetchPolicy.NetworkOnly),
      );
      final preferences = data.requestPreferences;
      if (mounted) {
        _apply(preferences.watchlist, allowed: preferences.watchlistAllowed);
      }
    } on Exception {
      // The list below stands on its own without it.
    }
  }

  void _apply(bool watchlist, {required bool allowed}) => batch(() {
    _watchlist.value = watchlist;
    _allowed.value = allowed;
  });

  Future<void> _setWatchlist(bool on) async {
    final before = _watchlist.value;
    _watchlist.value = on;
    final data = await getIt<ToastService>().attempt(
      () => getIt<GraphqlService>().run(
        GSetRequestPreferencesReq((b) => b.vars.watchlist = on),
      ),
      success: on
          ? 'Titles you add to your Watchlist are requested for you'
          : 'Your Watchlist no longer requests for you',
    );
    if (!mounted) return;
    if (data == null) {
      _watchlist.value = before;
    } else {
      final preferences = data.setRequestPreferences;
      _apply(preferences.watchlist, allowed: preferences.watchlistAllowed);
    }
  }

  @override
  Widget build(BuildContext context) => SignalBuilder(
    builder: (context) {
      final watchlist = _watchlist.value;
      if (watchlist == null || !_allowed.value) return const SizedBox.shrink();
      return Padding(
        padding: const EdgeInsets.only(bottom: 18),
        child: NfPanel(
          padding: const EdgeInsets.symmetric(horizontal: 16, vertical: 10),
          child: AccountToggle(
            title: 'Request what I add to my Watchlist',
            detail: 'Titles you add are requested for you, as if you’d asked. Taking one off withdraws its request while it still waits for approval.',
            value: watchlist,
            onChanged: (value) => unawaited(_setWatchlist(value)),
          ),
        ),
      );
    },
  );
}
