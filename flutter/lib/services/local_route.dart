// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:convert';

import 'package:http/http.dart' as http;
import 'package:signals_flutter/signals_flutter.dart';

import 'network_service.dart';
import 'tokens.dart';

/// The home server the short way, when this device is on its network: one of
/// the local URLs it gives (`serverInfo.localUrls`) that answers with its id.
///
/// Only media bytes go there. Their URLs carry a token for that stream alone,
/// and players are handed no other credentials, so plain HTTP on the network
/// exposes nothing that outlives the stream. Signing in, GraphQL and
/// downloads (whose URLs outlive leaving home) stay on the origin.
class LocalRoute {
  /// [networkChanges] ticks whenever this device changes network
  /// ([NetworkService.changes]).
  LocalRoute(
    this._tokens, {
    required ReadonlySignal<int> networkChanges,
    http.Client? client,
  }) : _client = client ?? http.Client() {
    // Another network has other neighbours, and another server other URLs.
    _stop = effect(() {
      networkChanges.value;
      final origin = _tokens.origin.value;
      untracked(() {
        if (origin != _origin) {
          _origin = origin;
          _offered = null;
        }
        unawaited(find());
      });
    });
  }

  static const _timeout = Duration(seconds: 2);

  final TokenStore _tokens;
  final http.Client _client;
  late final void Function() _stop;
  String? _origin;
  ({String id, List<String> urls})? _offered;
  int _search = 0;

  /// Where media is fetched instead of the origin, while one answers.
  final base = signal<String?>(null);

  /// What the server said about itself at sign-in.
  Future<void> offer(String id, List<String> urls) {
    _offered = (id: id, urls: urls);
    return find();
  }

  /// Look again: the first of the offered URLs, in the server's order, that
  /// answers as it. Until then media goes to the origin.
  Future<void> find() async {
    final search = ++_search;
    base.value = null;
    final offered = _offered;
    if (offered == null || offered.id.isEmpty || offered.urls.isEmpty) return;
    final answers = await Future.wait([
      for (final url in offered.urls) _answersAs(url, offered.id),
    ]);
    if (search != _search) return;
    final index = answers.indexOf(true);
    base.value = index < 0 ? null : offered.urls[index];
  }

  /// A media URL from a response, as this device should fetch it.
  String media(String url) =>
      url.startsWith('/') ? '${base.value ?? _tokens.origin.value}$url' : url;

  Future<bool> _answersAs(String url, String id) async {
    try {
      final response = await _client
          .post(
            Uri.parse('$url/graphql'),
            headers: const {'Content-Type': 'application/json'},
            body: jsonEncode({'query': '{ serverInfo { id } }'}),
          )
          .timeout(_timeout);
      if (response.statusCode != 200) return false;
      final data = (jsonDecode(response.body) as Map)['data'] as Map;
      return (data['serverInfo'] as Map)['id'] == id;
    } catch (_) {
      // Not on this network, or not this server.
      return false;
    }
  }

  void dispose() => _stop();
}
