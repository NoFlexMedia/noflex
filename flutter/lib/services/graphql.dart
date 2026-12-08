// SPDX-License-Identifier: AGPL-3.0-only
//
// Ferry clients: one for the home server, whose session refreshes, and one per
// linked server, whose API key doesn't. Failures surface as the types in
// tokens.dart so callers can tell "unreachable" from "refused".

import 'dart:async';
import 'dart:convert';

import 'package:ferry/ferry.dart';
import 'package:gql_exec/gql_exec.dart';
import 'package:gql_http_link/gql_http_link.dart';
import 'package:gql_websocket_link/gql_websocket_link.dart';
import 'package:http/http.dart' as http;
import 'package:signals_flutter/signals_flutter.dart';
import 'package:web_socket_channel/web_socket_channel.dart';

import '../models/work.dart';
import 'tokens.dart';

final _authError = RegExp(
  'authentication required|invalid token|token expired|unauthenticated',
  caseSensitive: false,
);

class ServerInfoProbe {
  const ServerInfoProbe({
    required this.name,
    required this.version,
    required this.isConfigured,
    required this.resetting,
  });
  final String name;
  final String version;
  final bool isConfigured;

  /// Erasing itself back to first-run setup, after its last administrator
  /// deleted their account. It refuses everything else meanwhile.
  final bool resetting;
}

class GraphqlService {
  GraphqlService(this.tokens, {http.Client? httpClient})
    : _httpClient = httpClient ?? http.Client();

  final TokenStore tokens;
  final http.Client _httpClient;
  _Transport? _home;
  final _linked = <(String, String, String), _Transport>{};

  /// Whether the home server's subscription socket is up. Nothing is pushed
  /// while it isn't, so whatever follows a subscription polls meanwhile.
  final socketOpen = signal(false);

  /// The home server's client.
  Client get client {
    final origin = tokens.origin.value!;
    if (_home?.origin != origin) {
      unawaited(_home?.dispose());
      socketOpen.value = false;
      _home = _Transport.home(
        tokens,
        origin,
        _httpClient,
        onSocket: (open) => socketOpen.value = open,
      );
    }
    return _home!.client;
  }

  Client clientFor(ServerRef? server) {
    if (server == null) return client;
    return (_linked[(server.id, server.origin, server.apiKey)] ??=
            _Transport.linked(tokens, server, _httpClient))
        .client;
  }

  /// One operation to its final answer. Throws [ApiError], [ServerUnreachable]
  /// or [SessionExpired]. Requests should carry `FetchPolicy.NetworkOnly`
  /// where a cached answer would be wrong; mutations do by default.
  Future<TData> run<TData, TVars>(
    OperationRequest<TData, TVars> request, {
    ServerRef? server,
    Duration timeout = const Duration(seconds: 30),
  }) async {
    final response = await clientFor(server)
        .request(request)
        .firstWhere((r) => !r.loading || r.hasErrors)
        .timeout(timeout, onTimeout: () => throw const ServerUnreachable());
    throwIfFailed(response);
    final data = response.data;
    if (data == null) {
      throw const ServerUnreachable('The server returned an empty response.');
    }
    return data;
  }

  /// Forget everything cached for the signed-in user.
  void reset() {
    unawaited(_home?.dispose());
    _home = null;
    socketOpen.value = false;
    for (final transport in _linked.values) {
      unawaited(transport.dispose());
    }
    _linked.clear();
  }

  /// Ask a server about itself before committing to it.
  Future<ServerInfoProbe> probe(String origin) async {
    final http.Response response;
    try {
      response = await _httpClient
          .post(
            Uri.parse('$origin/graphql'),
            headers: const {'Content-Type': 'application/json'},
            body: jsonEncode({
              'query': '{ serverInfo { name version isConfigured resetting } }',
            }),
          )
          .timeout(const Duration(seconds: 10));
    } catch (_) {
      throw const ServerUnreachable('Nothing answered at that address.');
    }
    if (response.statusCode != 200) {
      throw ApiError(
        'That address answered with ${response.statusCode}, not NoFlex.',
      );
    }
    try {
      final info =
          ((jsonDecode(response.body) as Map)['data'] as Map)['serverInfo']
              as Map;
      return ServerInfoProbe(
        name: info['name'] as String,
        version: info['version'] as String,
        isConfigured: info['isConfigured'] as bool,
        resetting: info['resetting'] as bool,
      );
    } catch (_) {
      throw const ApiError(
        'That address answered, but it isn’t a NoFlex server.',
      );
    }
  }
}

/// A response's failure as an exception, if it failed.
void throwIfFailed(OperationResponse<dynamic, dynamic> response) {
  final failure = failureOf(response);
  if (failure != null) throw failure;
}

Exception? failureOf(OperationResponse<dynamic, dynamic> response) {
  final link = response.linkException;
  if (link != null) {
    final cause = link.originalException;
    if (cause is SessionExpired) return cause;
    if (cause is ApiError) return cause;
    if (link is HttpLinkServerException) {
      final status = link.response.statusCode;
      if (status >= 400 && status < 500) {
        return ApiError('The server returned $status.');
      }
    }
    return const ServerUnreachable();
  }
  final errors = response.graphqlErrors;
  if (errors != null && errors.isNotEmpty) {
    return ApiError(errors.map((e) => e.message).join('; '), [
      for (final error in errors)
        if (error.extensions?['code'] case final String code) code,
    ]);
  }
  return null;
}

class _Transport {
  _Transport._(
    this.origin,
    Link auth,
    http.Client httpClient,
    String Function() bearer, {
    void Function(bool open)? onSocket,
  }) {
    final socket = Uri.parse(
      '${origin.replaceFirst(RegExp('^http'), 'ws')}/graphql/ws',
    );
    _ws = WebSocketLink(
      null,
      // The server refuses an upgrade that doesn't name a subprotocol, and this
      // link speaks the older of the two it offers. A refused socket is handed
      // over anyway: its stream ends at once, which the link reconnects from,
      // where a throw here would leave the link connecting forever.
      channelGenerator: () async {
        final channel = WebSocketChannel.connect(
          socket,
          protocols: const ['graphql-ws'],
        );
        try {
          await channel.ready;
        } on Object {
          // Reported by the stream's end.
        }
        return channel;
      },
      autoReconnect: true,
      reconnectInterval: const Duration(seconds: 3),
      // The server sends `ka` every 15 s, and status is pushed only when it
      // changes: this long without one means the socket died silently.
      inactivityTimeout: const Duration(seconds: 35),
      initialPayload: () async => {'Authorization': 'Bearer ${bearer()}'},
    );
    if (onSocket != null) {
      _socketState = _ws.connectionStateStream.listen(
        (state) => onSocket(state == ConnectionState.open),
      );
    }
    final link = Link.split(
      (request) =>
          request.operation.getOperationType() == OperationType.subscription,
      _ws,
      _RefusalLink().concat(
        auth.concat(HttpLink('$origin/graphql', httpClient: httpClient)),
      ),
    );
    client = Client(
      link: link,
      cache: Cache(),
      defaultFetchPolicies: const {
        OperationType.query: FetchPolicy.CacheAndNetwork,
      },
    );
  }

  factory _Transport.home(
    TokenStore tokens,
    String origin,
    http.Client httpClient, {
    void Function(bool open)? onSocket,
  }) => _Transport._(
    origin,
    _HomeAuthLink(tokens, origin),
    httpClient,
    () => tokens.accessToken ?? '',
    onSocket: onSocket,
  );

  factory _Transport.linked(
    TokenStore tokens,
    ServerRef server,
    http.Client httpClient,
  ) => _Transport._(
    server.origin,
    _BearerLink(tokens, server.apiKey),
    httpClient,
    () => server.apiKey,
  );

  final String origin;
  late final Client client;
  late final WebSocketLink _ws;
  StreamSubscription<ConnectionState>? _socketState;

  Future<void> dispose() async {
    // Its closing is no news: a replacement may already be open.
    await _socketState?.cancel();
    await client.dispose();
    await _ws.dispose();
  }
}

Request _withBearer(Request request, String? token) => token == null
    ? request
    : request.updateContextEntry<HttpLinkHeaders>(
        (headers) => HttpLinkHeaders(
          headers: {...?headers?.headers, 'Authorization': 'Bearer $token'},
        ),
      );

/// A server refusing an operation whose result can't be null leaves that field out
/// of the data, with its errors beside it. Ferry fails to build the typed result
/// from that and loses the errors, which would read as the server being
/// unreachable, so they have to be picked up before it tries.
ApiError? refusalOf(Response response) {
  final errors = response.errors;
  if (errors == null || errors.isEmpty) return null;
  final data = response.data;
  final fieldMissing = errors.any((error) {
    final path = error.path;
    return path != null &&
        path.isNotEmpty &&
        !(data?.containsKey(path.first) ?? false);
  });
  if (data != null && !fieldMissing) return null;
  return ApiError(errors.map((e) => e.message).join('; '), [
    for (final error in errors)
      if (error.extensions?['code'] case final String code) code,
  ]);
}

/// Outside the auth link, so an operation that needs its token refreshed still
/// gets there.
class _RefusalLink extends Link {
  @override
  Stream<Response> request(Request request, [NextLink? forward]) =>
      forward!(request).map((response) {
        final refusal = refusalOf(response);
        if (refusal != null) throw refusal;
        return response;
      });
}

/// Bind a queued operation to its profile before Ferry takes it up. [isCurrent]
/// can also check the local state that produced the operation.
Context profileRequest(ActiveProfile profile, {bool Function()? isCurrent}) =>
    const Context().withEntry(_ProfileRequest(profile, isCurrent));

class _ProfileRequest extends ContextEntry {
  const _ProfileRequest(this.profile, this.isCurrent);
  final ActiveProfile profile;
  final bool Function()? isCurrent;

  void check(TokenStore tokens) {
    if (tokens.profile != profile || isCurrent?.call() == false) {
      throw const SessionExpired();
    }
  }

  @override
  List<Object?> get fieldsForEquality => [profile, isCurrent];
}

class _BearerLink extends Link {
  _BearerLink(this.tokens, this.token);
  final TokenStore tokens;
  final String token;
  @override
  Stream<Response> request(Request request, [NextLink? forward]) async* {
    request.context.entry<_ProfileRequest>()?.check(tokens);
    yield* forward!(_withBearer(request, token));
  }
}

/// Bearer header, plus one refresh and retry when the server rejects it.
class _HomeAuthLink extends Link {
  _HomeAuthLink(this.tokens, this.origin);
  final TokenStore tokens;
  final String origin;

  @override
  Stream<Response> request(Request request, [NextLink? forward]) => _send(
    request,
    forward!,
    request.context.entry<_ProfileRequest>() ??
        _ProfileRequest(tokens.profile, null),
    mayRefresh: true,
  );

  Stream<Response> _send(
    Request request,
    NextLink forward,
    _ProfileRequest binding, {
    required bool mayRefresh,
  }) async* {
    binding.check(tokens);
    if (binding.profile.origin != origin) throw const SessionExpired();
    final sent = tokens.accessToken;
    try {
      await for (final response in forward(_withBearer(request, sent))) {
        final refused =
            response.errors?.any((e) => _authError.hasMatch(e.message)) ??
            false;
        if (refused && mayRefresh && tokens.hasSession) {
          binding.check(tokens);
          await tokens.refresh(sent);
          yield* _send(request, forward, binding, mayRefresh: false);
          return;
        }
        yield response;
      }
    } on HttpLinkServerException catch (error) {
      final status = error.response.statusCode;
      if (mayRefresh && tokens.hasSession && (status == 401 || status == 403)) {
        binding.check(tokens);
        await tokens.refresh(sent);
        yield* _send(request, forward, binding, mayRefresh: false);
        return;
      }
      rethrow;
    }
  }
}
