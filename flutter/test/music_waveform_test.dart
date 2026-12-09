// SPDX-License-Identifier: AGPL-3.0-only
//
// The waveform seek bar: how the server's bins fold into the columns drawn,
// that it's asked once more after the first ask sets the read going (and
// no more), that it's kept with a download, and that the bar seeks where a
// drag lets go.

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:noflex/features/music/music_models.dart';
import 'package:noflex/features/music/offline/music_manifest.dart';
import 'package:noflex/features/music/track_sources.dart';
import 'package:noflex/features/music/engine/audio_chain.dart';
import 'package:noflex/features/music/ui/waveform_bar.dart';
import 'package:noflex/features/music/waveform.dart';
import 'package:noflex/models/work.dart';
import 'package:signals_flutter/signals_flutter.dart';

Waveform _ramp({int durationMs = 200000}) => Waveform(
  peaks: [for (var i = 0; i < 200; i++) i],
  rms: [for (var i = 0; i < 200; i++) i ~/ 2],
  durationMs: durationMs,
);

MusicTrack _track(String id) => MusicTrack(
  work: WorkSummary(id: id, kind: 'TRACK', libraryId: 'l', title: id),
);

PreparedTrack _prepared(String id) => PreparedTrack(
  track: _track(id),
  mediaFileId: 'm-$id',
  url: 'http://server/$id',
  loudness: const TrackLoudness(),
  durationMs: 200000,
);

void main() {
  group('columns', () {
    test('each column is the loudest of the bins it spans', () {
      final cols = _ramp().columns(100, 200000);
      // Column 10 spans bins 20 and 21.
      expect(cols.peaks[10], closeTo(21 / 255, 1e-9));
      expect(cols.rms[10], closeTo(10 / 255, 1e-9));
    });

    test('more columns than bins repeat a bin rather than leave gaps', () {
      final cols = _ramp().columns(400, 200000);
      expect(cols.peaks[40], cols.peaks[41]);
      expect(cols.peaks.where((p) => p == 0).length, lessThan(3));
    });

    test('past the end of what was read is silent', () {
      final cols = _ramp(durationMs: 100000).columns(100, 200000);
      expect(cols.peaks[49], greaterThan(0));
      expect(cols.peaks[50], 0);
    });

    test('the body never stands above its outline', () {
      const odd = Waveform(peaks: [10, 200], rms: [40, 100], durationMs: 2);
      final cols = odd.columns(2, 2);
      expect(cols.rms[0], cols.peaks[0]);
    });
  });

  test('a waveform survives the manifest', () {
    final stored = StoredTrack(
      track: _track('t'),
      mediaFileId: 'm-t',
      quality: 'ORIGINAL',
      delivery: const {},
    ).withWaveform(_ramp());
    final back = StoredTrack.fromJson(stored.toJson());
    expect(back.waveform?.peaks, _ramp().peaks);
    expect(back.waveform?.rms, _ramp().rms);
    expect(back.waveform?.durationMs, 200000);
    expect(
      StoredTrack.fromJson({...stored.toJson()}..remove('waveform')).waveform,
      isNull,
    );
  });

  group('the playing track', () {
    test('asks once more after the read time, then shows it', () async {
      final asked = <String>[];
      final answers = [null, _ramp()];
      final waveforms = TrackWaveforms(
        ask: (track, media) async {
          asked.add(media);
          return answers.removeAt(0);
        },
        retryAfter: const Duration(milliseconds: 10),
      );
      final prepared = signal<PreparedTrack?>(_prepared('a'));
      waveforms.follow(prepared);
      await Future<void>.delayed(const Duration(milliseconds: 50));
      expect(asked, ['m-a', 'm-a']);
      expect(waveforms.current.value?.durationMs, 200000);
      waveforms.dispose();
    });

    test('gives up after the second ask', () async {
      var asks = 0;
      final waveforms = TrackWaveforms(
        ask: (track, media) async {
          asks++;
          return null;
        },
        retryAfter: const Duration(milliseconds: 5),
      );
      waveforms.follow(signal<PreparedTrack?>(_prepared('a')));
      await Future<void>.delayed(const Duration(milliseconds: 40));
      expect(asks, 2);
      expect(waveforms.current.value, isNull);
      waveforms.dispose();
    });

    test('a kept waveform is shown without asking, and a read one kept', () {
      var asks = 0;
      final kept = <String>[];
      final waveforms =
          TrackWaveforms(
              ask: (track, media) async {
                asks++;
                return _ramp();
              },
            )
            ..stored = ((id) => id == 'a' ? _ramp() : null)
            ..onRead = (id, _) => kept.add(id);
      final prepared = signal<PreparedTrack?>(_prepared('a'));
      waveforms.follow(prepared);
      expect(waveforms.current.value, isNotNull);
      expect(asks, 0);
      prepared.value = _prepared('b');
      return Future<void>.delayed(Duration.zero).then((_) {
        expect(asks, 1);
        expect(kept, ['b']);
        waveforms.dispose();
      });
    });

    test('a track left before its answer comes never shows it', () async {
      final waveforms = TrackWaveforms(
        ask: (track, media) async {
          await Future<void>.delayed(const Duration(milliseconds: 20));
          return media == 'm-a' ? _ramp() : null;
        },
        retryAfter: const Duration(milliseconds: 500),
      );
      final prepared = signal<PreparedTrack?>(_prepared('a'));
      waveforms.follow(prepared);
      prepared.value = _prepared('b');
      await Future<void>.delayed(const Duration(milliseconds: 40));
      expect(waveforms.current.value, isNull);
      waveforms.dispose();
    });
  });

  group('the bar', () {
    Future<List<int>> drag(WidgetTester tester, {Waveform? waveform}) async {
      final seeks = <int>[];
      await tester.pumpWidget(
        MaterialApp(
          home: Scaffold(
            body: Center(
              child: SizedBox(
                width: 400,
                child: WaveformBar(
                  waveform: waveform,
                  positionMs: 0,
                  durationMs: 200000,
                  bufferedMs: 50000,
                  onSeek: seeks.add,
                ),
              ),
            ),
          ),
        ),
      );
      final bar = tester.getRect(find.byType(WaveformBar));
      final gesture = await tester.startGesture(
        bar.centerLeft + const Offset(40, 0),
      );
      await gesture.moveBy(const Offset(30, 0));
      await gesture.moveTo(bar.center);
      await tester.pump(const Duration(milliseconds: 300));
      // The time under the finger shows while dragging.
      expect(find.text('1:40'), findsOneWidget);
      await gesture.up();
      await tester.pumpAndSettle();
      expect(find.text('1:40'), findsNothing);
      return seeks;
    }

    testWidgets('a drag seeks where it lets go, plain', (tester) async {
      expect(await drag(tester), [100000]);
    });

    testWidgets('and over a waveform', (tester) async {
      expect(await drag(tester, waveform: _ramp()), [100000]);
    });

    testWidgets('the waveform grows in as it arrives', (tester) async {
      Widget bar(Waveform? waveform) => MaterialApp(
        home: WaveformBar(
          waveform: waveform,
          positionMs: 0,
          durationMs: 200000,
          bufferedMs: 0,
        ),
      );
      double reveal() =>
          (tester
                      .widget<CustomPaint>(
                        find.descendant(
                          of: find.byType(WaveformBar),
                          matching: find.byType(CustomPaint),
                        ),
                      )
                      .painter!
                  as WaveformPainter)
              .reveal;
      await tester.pumpWidget(bar(null));
      expect(reveal(), 0);
      await tester.pumpWidget(bar(_ramp()));
      await tester.pump(const Duration(milliseconds: 100));
      expect(reveal(), inExclusiveRange(0, 1));
      await tester.pumpAndSettle();
      expect(reveal(), 1);
    });

    testWidgets('with reduced motion it simply appears', (tester) async {
      Widget bar(Waveform? waveform) => MaterialApp(
        home: MediaQuery(
          data: const MediaQueryData(disableAnimations: true),
          child: WaveformBar(
            waveform: waveform,
            positionMs: 0,
            durationMs: 200000,
            bufferedMs: 0,
          ),
        ),
      );
      await tester.pumpWidget(bar(null));
      await tester.pumpWidget(bar(_ramp()));
      final painter =
          tester
                  .widget<CustomPaint>(
                    find.descendant(
                      of: find.byType(WaveformBar),
                      matching: find.byType(CustomPaint),
                    ),
                  )
                  .painter!
              as WaveformPainter;
      expect(painter.reveal, 1);
    });
  });
}
