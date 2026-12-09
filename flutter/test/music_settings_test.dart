// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's settings on this device: what's kept, what a stored value that no
// longer makes sense reads as, and what a session asks the server for.

import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/engine/audio_chain.dart';
import 'package:noflex/features/music/engine/music_engine.dart';
import 'package:noflex/features/music/music_settings.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:shared_preferences/shared_preferences.dart';

void main() {
  test('every setting survives storage', () {
    final prefs = const MusicPrefs().copyWith(
      wifiQuality: GAudioQuality.HIGH,
      mobileQuality: GAudioQuality.MINIMUM,
      downloadQuality: GAudioQuality.LOW,
      sweetFades: false,
      maxOverlapMs: 4000,
      leveling: LevelingMode.album,
      eq: const EqSettings(enabled: true).withBand(1, 3),
      output: const OutputConfig(
        device: 'alsa/hw:1,0',
        exclusive: true,
        bitPerfect: true,
      ),
      receive: true,
    );
    final back = MusicPrefs.fromJson(
      (jsonDecode(jsonEncode(prefs.toJson())) as Map).cast<String, Object?>(),
    );
    expect(back.toJson(), prefs.toJson());
  });

  test('what no longer makes sense reads as the default', () {
    final back = MusicPrefs.fromJson({
      'wifi': 'LOSSLESS_PLUS',
      'maxOverlapMs': 60000,
      'leveling': 'loud',
      'eq': 'flat',
    });
    expect(back.wifiQuality, GAudioQuality.ORIGINAL);
    expect(back.maxOverlapMs, overlapChoicesMs.last);
    expect(back.leveling, LevelingMode.auto);
    expect(back.eq.enabled, isFalse);
  });

  test('settings load from the device', () async {
    SharedPreferences.setMockInitialValues({
      'noflex.music': jsonEncode(
        const MusicPrefs(leveling: LevelingMode.track).toJson(),
      ),
    });
    final settings = MusicSettings();
    await Future<void>.delayed(Duration.zero);
    expect(settings.loaded.value, isTrue);
    expect(settings.prefs.value.leveling, LevelingMode.track);
  });

  test('changes are kept, once a run of them settles', () async {
    SharedPreferences.setMockInitialValues({});
    final settings = MusicSettings();
    await Future<void>.delayed(Duration.zero);
    settings
      ..update((prefs) => prefs.copyWith(maxOverlapMs: 2000))
      ..update((prefs) => prefs.copyWith(sweetFades: false));
    await Future<void>.delayed(const Duration(milliseconds: 500));
    final stored = (await SharedPreferences.getInstance()).getString(
      'noflex.music',
    );
    final back = MusicPrefs.fromJson(
      (jsonDecode(stored!) as Map).cast<String, Object?>(),
    );
    expect(back.maxOverlapMs, 2000);
    expect(back.sweetFades, isFalse);
  });

  test('quality follows the network, and bit-perfect wants the file', () {
    const prefs = MusicPrefs(
      wifiQuality: GAudioQuality.HIGH,
      mobileQuality: GAudioQuality.LOW,
    );
    expect(streamingQuality(prefs, unmetered: true), GAudioQuality.HIGH);
    expect(streamingQuality(prefs, unmetered: false), GAudioQuality.LOW);
    final perfect = prefs.copyWith(
      output: const OutputConfig(bitPerfect: true),
    );
    expect(streamingQuality(perfect, unmetered: false), GAudioQuality.ORIGINAL);
  });

  test('encodes go to Ogg Opus and AAC is never asked for in M4A', () {
    final formats = playableAudioFormats;
    final opus = formats.firstWhere(
      (format) => format.codecs.contains(GAudioCodec.OPUS),
    );
    expect(opus.container, GAudioContainer.OGG);
    final m4a = formats.firstWhere(
      (format) => format.container == GAudioContainer.M4A,
    );
    expect(m4a.codecs, isNot(contains(GAudioCodec.AAC)));
    final aac = formats.firstWhere(
      (format) => format.codecs.contains(GAudioCodec.AAC),
    );
    expect(aac.container, GAudioContainer.ADTS);
  });

  test('a sweet fade needs two players on a shared device', () {
    expect(const OutputConfig().crossfades, isTrue);
    expect(const OutputConfig(exclusive: true).crossfades, isFalse);
    expect(const OutputConfig(bitPerfect: true).crossfades, isFalse);
  });
}
