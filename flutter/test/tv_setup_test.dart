// SPDX-License-Identifier: AGPL-3.0-only

import 'dart:async';
import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:http/http.dart' as http;
import 'package:http/testing.dart';
import 'package:noflex/features/account/tv_setup.dart';

const _tv = NearbyTv(
  service: 'Google TV (Smart TV Pro)',
  name: 'Google TV (Smart TV Pro)',
  client: 'NoFlex TV',
  host: '192.168.1.40',
  port: 41234,
);

Future<void> _send(http.Client client, {NearbyTv tv = _tv}) => sendSetup(
  client,
  tv,
  server: 'https://media.example',
  code: 'K7M2QX',
  from: 'Pixel 9',
);

/// The TV's answer, as UTF-8 JSON without a charset, as a small server sends.
MockClient _answers(int status, Object body) => MockClient(
  (request) async => http.Response.bytes(utf8.encode(jsonEncode(body)), status),
);

Matcher _failsWith(Object message) =>
    throwsA(isA<TvSetupFailed>().having((e) => e.message, 'message', message));

void main() {
  group('announcement', () {
    test('a TV speaking this version is named by its device', () {
      final tv = nearbyTv(
        service: 'Google TV (Smart TV Pro) (2)',
        txt: const {
          'v': '1',
          'client': 'NoFlex TV',
          'device': 'Google TV (Smart TV Pro)',
        },
        host: '192.168.1.40',
        port: 41234,
      )!;
      expect(tv.name, 'Google TV (Smart TV Pro)');
      expect(tv.client, 'NoFlex TV');
      expect(tv.service, 'Google TV (Smart TV Pro) (2)');
    });

    test('another version, or no address, is passed over', () {
      expect(
        nearbyTv(
          service: 'TV',
          txt: const {'v': '2'},
          host: '192.168.1.40',
          port: 1,
        ),
        isNull,
      );
      expect(
        nearbyTv(service: 'TV', txt: const {'v': '1'}, host: null, port: 1),
        isNull,
      );
    });

    test('blank fields fall back to the instance name and the TV app', () {
      final tv = nearbyTv(
        service: 'Living room',
        txt: const {'v': '1', 'device': ' ', 'client': ''},
        host: '10.0.0.9',
        port: 80,
      )!;
      expect(tv.name, 'Living room');
      expect(tv.client, 'NoFlex TV');
    });
  });

  group('server', () {
    test('the address signed in with, unless only this computer has it', () {
      expect(
        serverForTv('https://media.example', 'http://192.168.1.5:28793'),
        'https://media.example',
      );
      expect(
        serverForTv('http://localhost:28793', 'http://192.168.1.5:28793'),
        'http://192.168.1.5:28793',
      );
      expect(serverForTv('http://127.0.0.1:28793', null), isNull);
    });
  });

  group('setup request', () {
    test('posts the server, code and this device as JSON', () async {
      late http.Request sent;
      await _send(
        MockClient((request) async {
          sent = request;
          return http.Response('{"ok":true}', 200);
        }),
      );
      expect(sent.method, 'POST');
      expect(sent.url.toString(), 'http://192.168.1.40:41234/setup');
      expect(sent.headers['content-type'], startsWith('application/json'));
      expect(jsonDecode(sent.body), {
        'server': 'https://media.example',
        'code': 'K7M2QX',
        'from': 'Pixel 9',
      });
    });

    test('an IPv6 address is bracketed', () async {
      late Uri url;
      await _send(
        MockClient((request) async {
          url = request.url;
          return http.Response('{"ok":true}', 200);
        }),
        tv: const NearbyTv(
          service: 'TV',
          name: 'TV',
          client: 'NoFlex TV',
          host: 'fd00::40',
          port: 41234,
        ),
      );
      expect(url.toString(), 'http://[fd00::40]:41234/setup');
    });

    test('the TV’s refusal is shown as it says it', () async {
      await expectLater(
        _send(
          _answers(409, {
            'error':
                'This TV is signed in to another server. Sign it out first.',
          }),
        ),
        _failsWith(
          'This TV is signed in to another server. Sign it out first.',
        ),
      );
    });

    test('a success that isn’t one is a failure', () async {
      await expectLater(
        _send(_answers(200, {'ok': false})),
        _failsWith(contains('couldn’t sign in')),
      );
      await expectLater(
        _send(MockClient((_) async => http.Response('<html>', 502))),
        _failsWith(contains('couldn’t sign in')),
      );
    });

    test('a TV that can’t be reached or doesn’t answer says so', () async {
      await expectLater(
        _send(
          MockClient(
            (request) async =>
                throw http.ClientException('refused', request.url),
          ),
        ),
        _failsWith(startsWith('Couldn’t reach Google TV')),
      );
      await expectLater(
        sendSetup(
          MockClient((_) => Completer<http.Response>().future),
          _tv,
          server: 'https://media.example',
          code: 'K7M2QX',
          from: 'Pixel 9',
          timeout: Duration.zero,
        ),
        _failsWith(contains('didn’t answer')),
      );
    });
  });
}
