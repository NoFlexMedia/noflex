// SPDX-License-Identifier: AGPL-3.0-only
//
// Dialogue boost's sound shaping, as the server runs it for devices that can't
// (`dialogue_boost_filter` in backend/crates/noflex-transcoder/src/ffmpeg_argv.rs):
// a downmix with the centre at full weight, ffmpeg's `highpass` and `equalizer`
// (RBJ biquads), its `acompressor`, and a ceiling as `alimiter` sets one. Plain
// Java on interleaved float frames, so the JVM tests run it as the sink does.

package dev.noflex.tv;

final class DialogueBoost {
    private static final double HIGH_PASS_HZ = 120;
    // ffmpeg's `highpass` default width, as a Q.
    private static final double HIGH_PASS_Q = 0.707;
    private static final double PRESENCE_HZ = 2500;
    private static final double PRESENCE_Q = 0.9;
    private static final double PRESENCE_DB = 4;
    private static final double THRESHOLD_DB = -24;
    private static final double RATIO = 3;
    private static final double ATTACK_MS = 10;
    private static final double RELEASE_MS = 250;
    // `acompressor` takes its knee as a linear ratio: 2.82843 is 9 dB.
    private static final double KNEE = 2.82843;
    private static final double MAKEUP_DB = 6;
    private static final double CEILING_DB = -1;
    private static final double LIMITER_RELEASE_MS = 50;

    // Left and right weights for Android's channel orders, by count: FL FR FC LFE
    // BL BR, then a back centre at seven or SL SR at eight. As the server's `pan`
    // has it, the LFE is left out, and eight channels mix only the side pair.
    private static final double[][][] DOWNMIX = {
        null,
        {{1}, {1}},
        {{1, 0}, {0, 1}},
        {{0.6, 0, 1}, {0, 0.6, 1}},
        {{0.6, 0, 0.4, 0}, {0, 0.6, 0, 0.4}},
        {{0.6, 0, 1, 0.4, 0}, {0, 0.6, 1, 0, 0.4}},
        {{0.6, 0, 1, 0, 0.4, 0}, {0, 0.6, 1, 0, 0, 0.4}},
        {{0.6, 0, 1, 0, 0.4, 0, 0}, {0, 0.6, 1, 0, 0, 0.4, 0}},
        {{0.6, 0, 1, 0, 0, 0, 0.4, 0}, {0, 0.6, 1, 0, 0, 0, 0, 0.4}},
    };

    private final Biquad[] highPass = new Biquad[2];
    private final Biquad[] presence = new Biquad[2];
    private final Compressor compressor;
    private final double ceiling = fromDb(CEILING_DB);
    private final double limiterRelease;
    private double limiterGain = 1;

    DialogueBoost(int sampleRate) {
        for (int side = 0; side < 2; side++) {
            highPass[side] = Biquad.highPass(sampleRate, HIGH_PASS_HZ, HIGH_PASS_Q);
            presence[side] = Biquad.peaking(sampleRate, PRESENCE_HZ, PRESENCE_Q, PRESENCE_DB);
        }
        compressor = new Compressor(sampleRate);
        limiterRelease = 1 - Math.exp(-1000 / (LIMITER_RELEASE_MS * sampleRate));
    }

    /** The left and right weights of each of `channels` input channels. */
    static double[][] downmix(int channels) {
        return DOWNMIX[Math.max(1, Math.min(channels, DOWNMIX.length - 1))];
    }

    /** Forget the sound so far, as after a seek. */
    void reset() {
        for (int side = 0; side < 2; side++) {
            highPass[side].reset();
            presence[side].reset();
        }
        compressor.reset();
        limiterGain = 1;
    }

    /**
     * Shapes `frames` frames of `in`, `inChannels` wide, into `out`, `outChannels`
     * (one or two) wide. Mono out is the shaped stereo's left, which equals its right.
     */
    void process(float[] in, int inChannels, float[] out, int outChannels, int frames) {
        double[][] weights = downmix(inChannels);
        int mixed = Math.min(inChannels, weights[0].length);
        for (int frame = 0; frame < frames; frame++) {
            int at = frame * inChannels;
            double left = 0;
            double right = 0;
            for (int channel = 0; channel < mixed; channel++) {
                left += weights[0][channel] * in[at + channel];
                right += weights[1][channel] * in[at + channel];
            }
            left = presence[0].next(highPass[0].next(left));
            right = presence[1].next(highPass[1].next(right));
            double squeeze = compressor.gain(left, right);
            left *= squeeze;
            right *= squeeze;

            // The ceiling catches a peak on the sample it arrives, where `alimiter`
            // looks 5 ms ahead: that delay would put the sound behind the picture.
            double peak = Math.max(Math.abs(left), Math.abs(right));
            double target = peak > ceiling ? ceiling / peak : 1;
            limiterGain = target < limiterGain ? target : limiterGain + (target - limiterGain) * limiterRelease;
            out[frame * outChannels] = (float) (left * limiterGain);
            if (outChannels > 1) out[frame * outChannels + 1] = (float) (right * limiterGain);
        }
    }

    static double fromDb(double db) {
        return Math.pow(10, db / 20);
    }

    /** One channel of a second-order filter from the RBJ cookbook, in direct form I. */
    static final class Biquad {
        private final double b0, b1, b2, a1, a2;
        private double x1, x2, y1, y2;

        private Biquad(double b0, double b1, double b2, double a0, double a1, double a2) {
            this.b0 = b0 / a0;
            this.b1 = b1 / a0;
            this.b2 = b2 / a0;
            this.a1 = a1 / a0;
            this.a2 = a2 / a0;
        }

        static Biquad highPass(int sampleRate, double hz, double q) {
            double w0 = 2 * Math.PI * hz / sampleRate;
            double cos = Math.cos(w0);
            double alpha = Math.sin(w0) / (2 * q);
            return new Biquad((1 + cos) / 2, -(1 + cos), (1 + cos) / 2, 1 + alpha, -2 * cos, 1 - alpha);
        }

        static Biquad peaking(int sampleRate, double hz, double q, double db) {
            double w0 = 2 * Math.PI * hz / sampleRate;
            double cos = Math.cos(w0);
            double alpha = Math.sin(w0) / (2 * q);
            double a = Math.pow(10, db / 40);
            return new Biquad(1 + alpha * a, -2 * cos, 1 - alpha * a, 1 + alpha / a, -2 * cos, 1 - alpha / a);
        }

        double next(double x) {
            double y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            x2 = x1;
            x1 = x;
            y2 = y1;
            y1 = y;
            return y;
        }

        void reset() {
            x1 = x2 = y1 = y2 = 0;
        }
    }

    /**
     * `acompressor` as ffmpeg's af_sidechaincompress.c runs it with its defaults:
     * RMS detection of the channels' mean level, downward, a Hermite-curved knee,
     * and its makeup applied to every sample.
     */
    static final class Compressor {
        private final double threshold = Math.log(fromDb(THRESHOLD_DB));
        private final double kneeStart = Math.log(fromDb(THRESHOLD_DB) / Math.sqrt(KNEE));
        private final double kneeStop = Math.log(fromDb(THRESHOLD_DB) * Math.sqrt(KNEE));
        // RMS detection compares the squared level.
        private final double detectFrom = Math.pow(fromDb(THRESHOLD_DB) / Math.sqrt(KNEE), 2);
        private final double compressedKneeStop = (kneeStop - threshold) / RATIO + threshold;
        private final double makeup = fromDb(MAKEUP_DB);
        private final double attack;
        private final double release;
        private double level;

        Compressor(int sampleRate) {
            attack = Math.min(1, 1 / (ATTACK_MS * sampleRate / 4000));
            release = Math.min(1, 1 / (RELEASE_MS * sampleRate / 4000));
        }

        void reset() {
            level = 0;
        }

        /** The gain for this frame, makeup included. */
        double gain(double left, double right) {
            double mean = (Math.abs(left) + Math.abs(right)) / 2;
            double squared = mean * mean;
            level += (squared - level) * (squared > level ? attack : release);
            if (level <= detectFrom) return makeup;
            double slope = 0.5 * Math.log(level);
            double out = (slope - threshold) / RATIO + threshold;
            if (KNEE > 1 && slope < kneeStop) out = hermite(slope, kneeStart, kneeStop, kneeStart, compressedKneeStop, 1, 1 / RATIO);
            return Math.exp(out - slope) * makeup;
        }

        private static double hermite(double x, double x0, double x1, double p0, double p1, double m0, double m1) {
            double width = x1 - x0;
            double t = (x - x0) / width;
            m0 *= width;
            m1 *= width;
            double c2 = -3 * p0 - 2 * m0 + 3 * p1 - m1;
            double c3 = 2 * p0 + m0 - 2 * p1 + m1;
            return ((c3 * t + c2) * t + m0) * t + p0;
        }
    }
}
