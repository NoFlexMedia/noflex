// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's settings on this device: what's kept, what a stored value that no
// longer makes sense reads as, and what a session asks the server for.

import 'dart:convert';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/di.dart';
import 'package:noflex/features/music/engine/audio_chain.dart';
import 'package:noflex/features/music/engine/music_engine.dart';
import 'package:noflex/features/music/music_service.dart';
import 'package:noflex/features/music/music_settings.dart';
import 'package:noflex/features/music/ui/music_settings_panel.dart';
import 'package:noflex/graphql/__generated__/schema.schema.gql.dart';
import 'package:noflex/services/nav_service.dart';
import 'package:shared_preferences/shared_preferences.dart';

class _Music extends Fake implements MusicService {
  @override
  final settings = MusicSettings();

  @override
  Future<List<AudioOutput>> outputDevices() async => const [];
}

void main() {
  test('every setting survives storage', () {
    final prefs = const MusicPrefs().copyWith(
      wifiQuality: GAudioQuality.HIGH,
      mobileQuality: GAudioQuality.MINIMUM,
      downloadQuality: GAudioQuality.OVERKILL,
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

  test('preset targets follow the codec the server can write', () {
    final aac = GAudioFormatSupport(
      (b) => b
        ..container = GAudioContainer.M4A
        ..codecs.add(GAudioCodec.AAC),
    );
    for (final (quality, opusRate, aacRate, mp3Rate) in const [
      (GAudioQuality.MINIMUM, 32, 48, 64),
      (GAudioQuality.LOW, 48, 64, 80),
      (GAudioQuality.MEDIUM, 64, 80, 96),
      (GAudioQuality.HIGH, 80, 96, 128),
      (GAudioQuality.OVERKILL, 96, 128, 160),
    ]) {
      final options = audioOptions(quality);
      expect(
        qualityDetail(options),
        'Target: Opus · $opusRate kb/s per channel',
      );
      // Without Ogg, Opus in Matroska and AAC in ADTS can only play direct.
      final mp3 = options.rebuild(
        (b) => b.formats.removeWhere((f) => f.container == GAudioContainer.OGG),
      );
      expect(qualityDetail(mp3), 'Target: MP3 · $mp3Rate kb/s per channel');
      final withAac = mp3.rebuild((b) => b.formats.add(aac));
      expect(qualityDetail(withAac), 'Target: AAC · $aacRate kb/s per channel');
    }
  });

  test('Opus needs 48 kHz even when the container takes it', () {
    final options = GAudioPlaybackOptions(
      (b) => b
        ..quality = GAudioQuality.HIGH
        ..formats.add(
          GAudioFormatSupport(
            (f) => f
              ..container = GAudioContainer.FMP4
              ..codecs.addAll([GAudioCodec.AAC, GAudioCodec.OPUS]),
          ),
        ),
    );
    expect(qualityDetail(options), 'Target: Opus · 80 kb/s per channel');
    final capped = options.rebuild((b) => b.maxSampleRate = 44100);
    expect(qualityDetail(capped), 'Target: AAC · 96 kb/s per channel');
    expect(
      qualityDetail(options.rebuild((b) => b.formats.clear())),
      'No compatible encoding format',
    );
  });

  testWidgets(
    'quality picks stay separate and only the selected preset has a target',
    (tester) async {
      SharedPreferences.setMockInitialValues({});
      final music = _Music();
      getIt
        ..registerSingleton<MusicService>(music)
        ..registerSingleton<NavService>(NavService());
      addTearDown(getIt.reset);
      tester.view.devicePixelRatio = 1;
      tester.view.physicalSize = const Size(360, 740);
      addTearDown(tester.view.resetDevicePixelRatio);
      addTearDown(tester.view.resetPhysicalSize);
      await tester.pumpWidget(
        MaterialApp(
          navigatorKey: rootNavigatorKey,
          home: const Scaffold(
            body: SingleChildScrollView(child: MusicSettingsPanel()),
          ),
        ),
      );
      Future<void> pick(String label) async {
        await tester.tap(find.text(label).last);
        await tester.pumpAndSettle();
      }

      expect(find.text('Original'), findsNWidgets(2));
      final target = find.text('Target: Opus · 64 kb/s per channel');
      expect(
        tester.getTopLeft(target).dy,
        greaterThan(tester.getBottomLeft(find.text('Normal')).dy),
      );
      await pick('Quality on mobile data');
      expect(find.textContaining('kb/s'), findsOneWidget);
      await pick('Overkill');
      expect(music.settings.prefs.value.mobileQuality, GAudioQuality.OVERKILL);
      expect(find.text('Target: Opus · 96 kb/s per channel'), findsOneWidget);

      tester.view.physicalSize = const Size(1000, 740);
      await tester.pumpAndSettle();
      await pick('Downloads');
      await pick('Transparent');
      expect(music.settings.prefs.value.downloadQuality, GAudioQuality.HIGH);
      expect(music.settings.prefs.value.wifiQuality, GAudioQuality.ORIGINAL);
      expect(find.text('Target: Opus · 80 kb/s per channel'), findsOneWidget);

      music.settings.update(
        (prefs) => prefs.copyWith(output: const OutputConfig(bitPerfect: true)),
      );
      await tester.pump(const Duration(milliseconds: 500));
      expect(find.text('Original'), findsNWidgets(2));
      expect(find.textContaining('kb/s'), findsOneWidget);
      expect(find.text('Target: Opus · 80 kb/s per channel'), findsOneWidget);
    },
  );

  test('a sweet fade needs two players on a shared device', () {
    expect(const OutputConfig().crossfades, isTrue);
    expect(const OutputConfig(exclusive: true).crossfades, isFalse);
    expect(const OutputConfig(bitPerfect: true).crossfades, isFalse);
  });
}
