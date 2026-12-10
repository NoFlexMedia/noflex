// SPDX-License-Identifier: AGPL-3.0-only
//
// The audio filters each track carries: leveling, the equalizer and a sweet
// fade's ramps, as the strings libmpv is handed.

import 'package:flutter_test/flutter_test.dart';
import 'package:noflex/features/music/engine/audio_chain.dart';

void main() {
  group('leveling', () {
    const measured = TrackLoudness(
      trackGainDb: -6.5,
      albumGainDb: -4,
      trackPeakDb: -0.2,
      albumPeakDb: -0.1,
      measured: true,
    );

    test('off applies nothing', () {
      expect(
        levelingGain(LevelingMode.off, measured, albumInOrder: true),
        isNull,
      );
    });

    test('by track and by album pick their own gain', () {
      expect(
        levelingGain(LevelingMode.track, measured, albumInOrder: true),
        -6.5,
      );
      expect(
        levelingGain(LevelingMode.album, measured, albumInOrder: false),
        -4,
      );
    });

    test('automatic takes album gain only while an album plays in order', () {
      expect(levelingGain(LevelingMode.auto, measured, albumInOrder: true), -4);
      expect(
        levelingGain(LevelingMode.auto, measured, albumInOrder: false),
        -6.5,
      );
    });

    test(
      'album gain falls back to track gain where the album is unmeasured',
      () {
        const single = TrackLoudness(trackGainDb: -3, trackPeakDb: -6);
        expect(
          levelingGain(LevelingMode.album, single, albumInOrder: true),
          -3,
        );
      },
    );

    test('a lift never takes the true peak past the ceiling', () {
      const quiet = TrackLoudness(trackGainDb: 8, trackPeakDb: -3);
      // -3 dBTP lifted 8 dB would clip; it stops at -1 dBTP.
      expect(levelingGain(LevelingMode.track, quiet, albumInOrder: false), 2);
    });

    test('a track with no known peak is never lifted', () {
      const unknown = TrackLoudness(trackGainDb: 5);
      expect(levelingGain(LevelingMode.track, unknown, albumInOrder: false), 0);
      const loud = TrackLoudness(trackGainDb: -5);
      expect(levelingGain(LevelingMode.track, loud, albumInOrder: false), -5);
    });

    test('the server’s measurement outranks the file’s tags', () {
      final both = TrackLoudness.of(
        measuredTrackGainDb: -7,
        measuredTruePeakDb: -0.5,
        tagTrackGainDb: -2,
        tagTrackPeak: 0.5,
      );
      expect(both.trackGainDb, -7);
      expect(both.trackPeakDb, -0.5);
      expect(both.measured, isTrue);
    });

    test('tags fill in an unmeasured track, peaks turned to decibels', () {
      final tagged = TrackLoudness.of(tagTrackGainDb: -2, tagTrackPeak: 0.5);
      expect(tagged.trackGainDb, -2);
      expect(tagged.trackPeakDb, closeTo(-6.02, 0.01));
      expect(tagged.measured, isFalse);
    });
  });

  group('filter chain', () {
    test('nothing to do is no chain at all', () {
      expect(filterChain(), '');
      expect(filterChain(gainDb: 0), '');
    });

    test('leveling is a labelled volume', () {
      expect(filterChain(gainDb: -4.2), '@level:lavfi=[volume=-4.20dB]');
    });

    test('the equalizer is ten octave bands and a preamp', () {
      final eq = const EqSettings(enabled: true).withBand(0, 6).withPreamp(-6);
      final chain = filterChain(eq: eq);
      expect(chain, startsWith('@eq:lavfi=[equalizer@b0=f=31:t=o:w=1:g=6.0,'));
      expect(chain, contains('equalizer@b9=f=16000:t=o:w=1:g=0.0'));
      expect(chain, endsWith(',volume@pre=-6.0dB]'));
      expect(RegExp('equalizer@').allMatches(chain), hasLength(10));
    });

    test('a disabled equalizer leaves the chain', () {
      final eq = const EqSettings().withBand(3, 5);
      expect(filterChain(eq: eq), '');
    });

    test('fades land in file time, past a bare AAC’s priming', () {
      final chain = filterChain(
        fade: const FadeShape(
          inStartSec: 1.5,
          inSec: 2,
          outStartSec: 180,
          outSec: 6,
        ),
        offsetSec: 0.0232,
      );
      expect(
        chain,
        '@fade:lavfi=[afade@in=t=in:st=1.5232:d=2.0000:c=qsin,'
        'afade@out=t=out:st=180.0232:d=6.0000:c=qsin]',
      );
    });

    test('a cut is left out rather than written as a fade of nothing', () {
      // afade reads a duration of 0 as a whole second.
      expect(filterChain(fade: const FadeShape(inStartSec: 3, inSec: 0)), '');
    });

    test('a fadeable chain parks its fade-out far past the end', () {
      expect(
        filterChain(fadeable: true),
        '@fade:lavfi=[afade@out=t=out:st=10000000.0000:d=1:c=qsin]',
      );
    });

    test('commands move the equalizer and the parked fade live', () {
      final eq = const EqSettings(enabled: true).withBand(2, -3.25);
      final commands = eqCommands(eq);
      expect(commands, hasLength(11));
      expect(commands[2], ['af-command', 'eq', 'g', '-3.3', 'equalizer@b2']);
      expect(commands.last, [
        'af-command',
        'eq',
        'volume',
        '0.0dB',
        'volume@pre',
      ]);
      expect(fadeOutCommands(200, 5.5), [
        ['af-command', 'fade', 'st', '200.0000', 'afade@out'],
        ['af-command', 'fade', 'd', '5.5000', 'afade@out'],
      ]);
    });
  });

  group('equalizer settings', () {
    test('bands and preamp stay within range, to a tenth', () {
      final eq = const EqSettings().withBand(4, 30).withPreamp(-11.34);
      expect(eq.gains[4], eqRangeDb);
      expect(eq.preampDb, -11.3);
      expect(eq.preset, 'custom');
    });

    test('a preset sets every band and its preamp', () {
      final bass = eqPresets.firstWhere((preset) => preset.id == 'bass');
      final eq = const EqSettings(enabled: true).withPreset(bass);
      expect(eq.gains, bass.gains);
      expect(eq.preampDb, bass.preampDb);
      expect(eq.preset, 'bass');
      expect(eq.shapes, isTrue);
    });

    test('every preset leaves its largest boost under full scale', () {
      for (final preset in eqPresets) {
        final top = preset.gains.reduce((a, b) => a > b ? a : b);
        expect(
          top + preset.preampDb,
          lessThanOrEqualTo(0),
          reason: preset.name,
        );
      }
    });

    test('survives storage, and junk reads as flat', () {
      final eq = const EqSettings(enabled: true).withBand(9, 4.5);
      final back = EqSettings.fromJson(eq.toJson());
      expect(back.enabled, isTrue);
      expect(back.gains[9], 4.5);
      expect(
        EqSettings.fromJson({
          'gains': [1, 2],
        }).gains,
        everyElement(0),
      );
    });
  });

  group('gapless trim', () {
    test('containers mpv trims itself are left alone', () {
      for (final container in ['FLAC', 'OGG', 'MP3', 'M4A', 'WAV']) {
        final trim = gaplessTrim(
          container: container,
          sampleRate: 48000,
          encoderDelaySamples: 312,
          durationSamples: 480000,
        );
        expect(trim.offsetSec, 0, reason: container);
        expect(trim.endSec, isNull, reason: container);
      }
    });

    test('bare AAC is cut to its real audio, never short of a sample', () {
      final trim = gaplessTrim(
        container: 'ADTS',
        sampleRate: 44100,
        encoderDelaySamples: 1024,
        durationSamples: 176400,
      );
      expect(trim.offsetSec, closeTo(1024 / 44100, 1e-9));
      expect(trim.endSec! * 44100, closeTo(1024 + 176400.5, 1e-6));
    });
  });

  group('a sweet fade’s fade-out', () {
    const out = [
      ['af-command', 'fade', 'st', '200.0000', 'afade@out'],
      ['af-command', 'fade', 'd', '6.0000', 'afade@out'],
    ];

    test('moved as the file loads, it is sent again once mpv has built '
        'the filters, and only then', () {
      final fade = LiveFadeOut();
      // Sent at once, though mpv may refuse it: the filters aren't there.
      expect(fade.move(200, 6), out);
      expect(fade.positioned(), out);
      expect(fade.positioned(), isEmpty);
    });

    test('moved once the file has played, it is sent once', () {
      final fade = LiveFadeOut()..positioned();
      expect(fade.move(200, 6), out);
      expect(fade.positioned(), isEmpty);
    });

    test('a seek puts the filters back as written, so it follows each', () {
      final fade = LiveFadeOut()..positioned();
      fade.move(200, 6);
      expect(fade.seeked(), out);
      expect(fade.seeked(), out);
    });

    test('parked again, nothing is sent after', () {
      final fade = LiveFadeOut()..move(200, 6);
      expect(fade.park().first, contains(secs(fadeParkedSec)));
      expect(fade.positioned(), isEmpty);
      expect(fade.seeked(), isEmpty);
    });
  });

  group('where a file opened', () {
    test('at its start, or about it, is where it was asked to be', () {
      expect(startShortfallSec(askedSec: 4, atSec: 3.999977), isNull);
      expect(startShortfallSec(askedSec: 0, atSec: 0), isNull);
    });

    test('a stream mpv can’t seek in opens at its top, short by the start', () {
      expect(startShortfallSec(askedSec: 4, atSec: 0), 4);
    });
  });
}
