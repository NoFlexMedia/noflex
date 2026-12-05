// SPDX-License-Identifier: AGPL-3.0-only
//
// Setting up a TV from here. The TV app announces itself as `_noflex-tv._tcp`
// while it waits on "Find your server" or "Sign in". Choosing it makes a code
// out to the TV, approves it as the viewer, and hands the TV this server and the
// code over plain HTTP on the network, so nothing is typed on the TV.

import 'dart:async';
import 'dart:convert';

import 'package:bonsoir/bonsoir.dart';
import 'package:flutter/foundation.dart';
import 'package:http/http.dart' as http;
import 'package:signals_flutter/signals_flutter.dart';

import '../../di.dart';
import '../../graphql/queries/__generated__/authorize_device_code.req.gql.dart';
import '../../graphql/queries/__generated__/create_device_code.req.gql.dart';
import '../../services/device_identity.dart';
import '../../services/graphql.dart';
import '../../services/local_route.dart';
import '../../services/toast_service.dart';
import '../../services/tokens.dart';

const _type = '_noflex-tv._tcp';

/// The TV connects to the server and redeems the code before it answers, which
/// can take it about 20 s.
const _replyTimeout = Duration(seconds: 30);

/// A TV waiting to be set up, from its announcement.
class NearbyTv {
  const NearbyTv({
    required this.service,
    required this.name,
    required this.client,
    required this.host,
    required this.port,
  });

  /// The mDNS instance name, which a loss names it by.
  final String service;

  /// The TV's own name (`device`), which its session goes by.
  final String name;

  /// `client`: "NoFlex TV".
  final String client;
  final String host;
  final int port;
}

/// A TV from its announcement, or null for one this app can't speak to.
@visibleForTesting
NearbyTv? nearbyTv({
  required String service,
  required Map<String, String> txt,
  required String? host,
  required int port,
}) {
  if (txt['v'] != '1' || host == null || host.isEmpty || port <= 0) {
    return null;
  }
  final device = txt['device']?.trim() ?? '';
  final client = txt['client']?.trim() ?? '';
  return NearbyTv(
    service: service,
    name: device.isEmpty ? service : device,
    client: client.isEmpty ? 'NoFlex TV' : client,
    host: host,
    port: port,
  );
}

/// IPv4 where there is one: Avahi lists IPv6 link-local addresses that a
/// socket can't reach without a zone.
String? _address(List<String> addresses) =>
    addresses.where((a) => !a.contains(':')).firstOrNull ??
    addresses.firstOrNull;

bool _loopback(String origin) {
  final host = Uri.tryParse(origin)?.host ?? '';
  return host == 'localhost' || host.startsWith('127.') || host == '::1';
}

/// Where a TV should reach this server: the address signed in with, as other
/// devices use it, unless that's this computer's own loopback. Then the
/// server's address on this network ([local], `LocalRoute.base`), if one
/// answered.
@visibleForTesting
String? serverForTv(String? origin, String? local) =>
    origin == null || _loopback(origin) ? local : origin;

class TvSetupFailed implements Exception {
  const TvSetupFailed(this.message);
  final String message;
  @override
  String toString() => message;
}

/// Hand [tv] the server and an approved [code], and wait for it to sign in.
/// Throws [TvSetupFailed] with the TV's own reason when it gives one.
@visibleForTesting
Future<void> sendSetup(
  http.Client client,
  NearbyTv tv, {
  required String server,
  required String code,
  required String from,
  Duration timeout = _replyTimeout,
}) async {
  final http.Response response;
  try {
    response = await client
        .post(
          Uri(scheme: 'http', host: tv.host, port: tv.port, path: '/setup'),
          headers: const {'Content-Type': 'application/json'},
          body: jsonEncode({'server': server, 'code': code, 'from': from}),
        )
        .timeout(timeout);
  } on TimeoutException {
    throw TvSetupFailed(
      '${tv.name} didn’t answer. Check NoFlex is still open on it, then try again.',
    );
  } on Exception {
    throw TvSetupFailed(
      'Couldn’t reach ${tv.name}. Check it’s on the same network as this device.',
    );
  }
  Object? reply;
  try {
    // Without a charset the body would be read as Latin-1.
    reply = jsonDecode(utf8.decode(response.bodyBytes, allowMalformed: true));
  } on FormatException {
    reply = null;
  }
  final ok = response.statusCode >= 200 && response.statusCode < 300;
  if (ok && reply is Map && reply['ok'] == true) return;
  final error = reply is Map ? reply['error'] : null;
  throw TvSetupFailed(
    error is String && error.trim().isNotEmpty
        ? error.trim()
        : '${tv.name} couldn’t sign in. Try again.',
  );
}

enum TvSetupPhase { working, done, failed }

typedef TvSetupState = ({TvSetupPhase phase, String? message});

/// TVs nearby and setting them up. Browses only between [start] and [stop],
/// which the panel showing them ties to its being on screen.
class TvSetup {
  TvSetup({http.Client? client, this.onSignedIn})
    : _client = client ?? http.Client();

  final http.Client _client;

  /// A TV took the session, which the sessions list should show.
  final void Function()? onSignedIn;

  final _found = signal<List<NearbyTv>>(const []);
  final _states = signal<Map<String, TvSetupState>>(const {});

  /// Each TV chosen, as it was then: one being set up, or just set up, stops
  /// announcing itself and would otherwise drop out of [tvs].
  final _chosen = <String, NearbyTv>{};

  /// False when this device can't look (Avahi isn't running, say).
  final available = signal(true);

  BonsoirDiscovery? _discovery;
  StreamSubscription<BonsoirDiscoveryEvent>? _events;

  /// Those announcing themselves, then any being or just set up that have
  /// stopped, which they do once they've been handed a server.
  late final tvs = computed<List<NearbyTv>>(() {
    final found = _found.value;
    final states = _states.value;
    final names = {for (final tv in found) tv.service};
    return [
      ...found,
      for (final MapEntry(key: service, value: state) in states.entries)
        if (!names.contains(service) && state.phase != TvSetupPhase.failed)
          ?_chosen[service],
    ];
  });

  TvSetupState? stateOf(NearbyTv tv) => _states.value[tv.service];

  Future<void> start() async {
    if (_discovery != null) return;
    final discovery = BonsoirDiscovery(type: _type, printLogs: false);
    _discovery = discovery;
    try {
      await discovery.initialize();
      // Stopped while the platform's browser was starting.
      if (_discovery != discovery) {
        await discovery.stop();
        return;
      }
      _events = discovery.eventStream?.listen((event) {
        switch (event) {
          case BonsoirDiscoveryServiceFoundEvent(:final service):
            discovery.serviceResolver.resolveService(service);
          case BonsoirDiscoveryServiceResolvedEvent(:final service) ||
              BonsoirDiscoveryServiceUpdatedEvent(:final service):
            _resolved(service);
          case BonsoirDiscoveryServiceLostEvent(:final service):
            _found.value = [
              for (final tv in _found.value)
                if (tv.service != service.name) tv,
            ];
          default:
        }
      });
      await discovery.start();
      available.value = true;
    } on Object catch (error) {
      debugPrint('TV discovery unavailable: $error');
      await stop();
      available.value = false;
    }
  }

  void _resolved(BonsoirService service) {
    final tv = nearbyTv(
      service: service.name,
      txt: service.attributes,
      host: _address(service.hostAddresses) ?? service.hostname,
      port: service.port,
    );
    if (tv == null) return;
    // Back after being set up: it's waiting again, so no longer signed in.
    if (!_found.value.any((known) => known.service == tv.service) &&
        stateOf(tv)?.phase == TvSetupPhase.done) {
      _states.value = {..._states.value}..remove(tv.service);
    }
    _found.value = [
      for (final known in _found.value)
        if (known.service != tv.service) known,
      tv,
    ]..sort((a, b) => a.name.compareTo(b.name));
  }

  Future<void> stop() async {
    final discovery = _discovery;
    _discovery = null;
    await _events?.cancel();
    _events = null;
    _found.value = const [];
    if (discovery != null && !discovery.isStopped) {
      try {
        await discovery.stop();
      } on Object {
        // Already gone with the platform's browser.
      }
    }
  }

  void _set(NearbyTv tv, TvSetupPhase phase, [String? message]) =>
      _states.value = {
        ..._states.value,
        tv.service: (phase: phase, message: message),
      };

  /// Sign [tv] in to this server as the viewer.
  Future<void> setUp(NearbyTv tv) async {
    if (stateOf(tv)?.phase == TvSetupPhase.working) return;
    _chosen[tv.service] = tv;
    _set(tv, TvSetupPhase.working);
    final toasts = getIt<ToastService>();
    try {
      final server = serverForTv(
        getIt<TokenStore>().origin.peek(),
        getIt<LocalRoute>().base.peek(),
      );
      if (server == null) {
        throw const TvSetupFailed(
          'Connect to this server at its network address, not localhost: a TV couldn’t reach it.',
        );
      }
      final graphql = getIt<GraphqlService>();
      // Made out to the TV, so its session goes by its name rather than this
      // device's.
      final code = (await graphql.run(
        GCreateDeviceCodeReq(
          (b) => b.vars
            ..client = tv.client
            ..device = tv.name,
        ),
      )).createDeviceCode.code;
      final approved = await graphql.run(
        GAuthorizeDeviceCodeReq((b) => b.vars.code = code),
      );
      if (!approved.authorizeDeviceCode) {
        throw const TvSetupFailed(
          'The server didn’t approve the TV. Try again.',
        );
      }
      await sendSetup(
        _client,
        tv,
        server: server,
        code: code,
        from: getIt<DeviceIdentity>().name,
      );
      _set(tv, TvSetupPhase.done);
      toasts.show('${tv.name} is signed in', kind: ToastKind.success);
      onSignedIn?.call();
    } on SessionExpired {
      // The app is already on its way to signing in again.
      _states.value = {..._states.value}..remove(tv.service);
    } on Exception catch (error) {
      _set(tv, TvSetupPhase.failed, error.toString());
      toasts.show(error.toString(), kind: ToastKind.error);
    }
  }

  /// A setup underway carries on, and says how it went in a toast.
  void dispose() => unawaited(stop());
}
