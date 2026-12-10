// SPDX-License-Identifier: AGPL-3.0-only

package dev.noflex.tv;

import static org.junit.Assert.assertArrayEquals;
import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

public class DialogueBoostTest {
    private static final int RATE = 48_000;

    /** A biquad's gain at `hz` in dB, measured on a sine once the filter has settled. */
    private static double gainDb(DialogueBoost.Biquad filter, double hz) {
        double peak = 0;
        for (int sample = 0; sample < RATE; sample++) {
            double out = filter.next(Math.sin(2 * Math.PI * hz * sample / RATE));
            if (sample > RATE / 2) peak = Math.max(peak, Math.abs(out));
        }
        return 20 * Math.log10(peak);
    }

    @Test
    public void highPassCutsRumbleAndKeepsSpeech() {
        assertTrue(gainDb(DialogueBoost.Biquad.highPass(RATE, 120, 0.707), 50) < -14);
        assertEquals(0, gainDb(DialogueBoost.Biquad.highPass(RATE, 120, 0.707), 1000), 0.2);
    }

    @Test
    public void presenceLiftsTwoAndAHalfKilohertzByFourDecibels() {
        assertEquals(4, gainDb(DialogueBoost.Biquad.peaking(RATE, 2500, 0.9, 4), 2500), 0.05);
        assertEquals(0, gainDb(DialogueBoost.Biquad.peaking(RATE, 2500, 0.9, 4), 100), 0.1);
    }

    @Test
    public void downmixPutsTheCentreInBothSidesAndDropsTheLfe() {
        // 5.1: FL FR FC LFE BL BR.
        assertArrayEquals(new double[] {0.6, 0, 1, 0, 0.4, 0}, DialogueBoost.downmix(6)[0], 0);
        assertArrayEquals(new double[] {0, 0.6, 1, 0, 0, 0.4}, DialogueBoost.downmix(6)[1], 0);
        // 7.1: FL FR FC LFE BL BR SL SR, the back pair left out as the server's pan does.
        assertArrayEquals(new double[] {0.6, 0, 1, 0, 0, 0, 0.4, 0}, DialogueBoost.downmix(8)[0], 0);
        // Mono goes to both sides.
        assertArrayEquals(new double[] {1}, DialogueBoost.downmix(1)[1], 0);
    }

    @Test
    public void compressorSqueezesThreeToOneAboveTheThresholdWithItsMakeup() {
        // -6 dBFS is 18 dB over -24, which comes out 6 dB over: -18, then +6 of makeup.
        assertEquals(-6, settledGainDb(DialogueBoost.fromDb(-6)), 0.05);
        // Below the knee, only the makeup.
        assertEquals(6, settledGainDb(DialogueBoost.fromDb(-40)), 0.01);
    }

    private static double settledGainDb(double level) {
        DialogueBoost.Compressor compressor = new DialogueBoost.Compressor(RATE);
        double gain = 1;
        for (int sample = 0; sample < RATE * 2; sample++) gain = compressor.gain(level, level);
        return 20 * Math.log10(gain);
    }

    @Test
    public void nothingPassesTheCeiling() {
        DialogueBoost boost = new DialogueBoost(RATE);
        int frames = RATE;
        float[] in = new float[frames * 6];
        for (int frame = 0; frame < frames; frame++) {
            float tone = (float) Math.sin(2 * Math.PI * 2500 * frame / RATE);
            for (int channel = 0; channel < 6; channel++) in[frame * 6 + channel] = tone;
        }
        float[] out = new float[frames * 2];
        boost.process(in, 6, out, 2, frames);
        float ceiling = (float) DialogueBoost.fromDb(-1);
        for (float sample : out) assertTrue(Math.abs(sample) <= ceiling + 1e-6f);
    }
}
