// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's own sound processing, last in ExoPlayer's audio chain: the leveling
// gain, the ten-band equalizer with its preamp, and a limiter that keeps a
// raised peak under the ceiling. It works in floating point whatever the
// decoder hands it, so leveling can raise a quiet track (setVolume can only
// lower one) and the limiter sees the peak before it clips.
//
// The gain follows the track: MusicAudioRenderer sets it as each track's
// samples start (see `setGainDb`), and it glides over a few milliseconds so
// a change never clicks. The equalizer and limiter settings are shared by
// both decks (`Dsp`), read once per buffer.

package dev.noflex.tv;

import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.audio.AudioProcessor;
import androidx.media3.common.audio.BaseAudioProcessor;
import androidx.media3.common.util.UnstableApi;
import java.io.IOException;
import java.io.RandomAccessFile;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

@OptIn(markerClass = UnstableApi.class)
final class MusicProcessor extends BaseAudioProcessor {
    /** What both decks share: the equalizer, whether the limiter is wanted, and its ceiling. */
    static final class Dsp {
        volatile boolean equalizer;
        volatile double preampDb;
        volatile double[] frequencies = new double[0];
        volatile double[] qs = new double[0];
        volatile double[] gainsDb = new double[0];
        volatile double ceilingDb = -1;
        /** Bumped on every change, so a processor rebuilds its filters once. */
        volatile int version;
    }

    /** A gain change glides over this long, so it never clicks. */
    private static final double GLIDE_S = 0.01;
    /** How fast the limiter lets go once a peak has passed. */
    private static final double RELEASE_S = 0.12;

    private final Dsp dsp;
    private volatile double targetGain = 1;
    private volatile boolean limiterWanted;
    private double gain = 1;
    private double limiterGain = 1;
    private int builtVersion = -1;
    private int rate;
    private int channels;
    private int encoding;
    // Peaking biquads per band, coefficients then per-channel state.
    private double[][] coefficients = new double[0][];
    private double[][] state = new double[0][];
    private double preamp = 1;
    private double ceiling = Math.pow(10, -1 / 20.0);
    private RandomAccessFile capture;
    private long captured;

    MusicProcessor(Dsp dsp) {
        this.dsp = dsp;
    }

    /** The leveling gain from the next samples, and whether a raised peak needs the limiter. */
    void setGainDb(double db, boolean limiter) {
        targetGain = Math.pow(10, db / 20);
        limiterWanted = limiter;
    }

    /**
     * Writes what this deck outputs to `path` as a WAV file, for measuring gapless
     * joins on a debug build; null stops. Called on the playback thread's terms:
     * the file is opened and closed under the processor's lock.
     */
    synchronized void capture(String path) {
        closeCapture();
        if (path == null) return;
        try {
            capture = new RandomAccessFile(path, "rw");
            capture.setLength(0);
            capture.write(new byte[44]);
            captured = 0;
        } catch (IOException failed) {
            capture = null;
        }
    }

    private void closeCapture() {
        if (capture == null) return;
        try {
            writeWavHeader();
            capture.close();
        } catch (IOException ignored) {
            // The measurement is lost, nothing else.
        }
        capture = null;
    }

    private void writeWavHeader() throws IOException {
        int bytesPerSample = encoding == C.ENCODING_PCM_FLOAT ? 4 : 2;
        ByteBuffer header = ByteBuffer.allocate(44).order(ByteOrder.LITTLE_ENDIAN);
        header.put("RIFF".getBytes()).putInt((int) (36 + captured)).put("WAVE".getBytes())
                .put("fmt ".getBytes()).putInt(16).putShort((short) (encoding == C.ENCODING_PCM_FLOAT ? 3 : 1))
                .putShort((short) channels).putInt(rate).putInt(rate * channels * bytesPerSample)
                .putShort((short) (channels * bytesPerSample)).putShort((short) (bytesPerSample * 8))
                .put("data".getBytes()).putInt((int) captured);
        capture.seek(0);
        capture.write(header.array());
        capture.seek(44 + captured);
    }

    @Override
    protected AudioFormat onConfigure(AudioFormat input) throws UnhandledAudioFormatException {
        if (input.encoding != C.ENCODING_PCM_16BIT && input.encoding != C.ENCODING_PCM_FLOAT) {
            throw new UnhandledAudioFormatException(input);
        }
        return input;
    }

    @Override
    protected void onFlush(StreamMetadata metadata) {
        rate = inputAudioFormat.sampleRate;
        channels = inputAudioFormat.channelCount;
        encoding = inputAudioFormat.encoding;
        builtVersion = -1;
        gain = targetGain;
        limiterGain = 1;
    }

    // Always on: the gain is at least a glide, and the capture reads every buffer.
    @Override
    public boolean isActive() {
        return true;
    }

    private void rebuild() {
        builtVersion = dsp.version;
        ceiling = Math.pow(10, dsp.ceilingDb / 20);
        double[] frequencies = dsp.frequencies;
        double[] gains = dsp.gainsDb;
        double[] qs = dsp.qs;
        boolean on = dsp.equalizer && rate > 0;
        preamp = on ? Math.pow(10, dsp.preampDb / 20) : 1;
        int bands = on ? frequencies.length : 0;
        coefficients = new double[bands][];
        state = new double[bands][];
        for (int band = 0; band < bands; band++) {
            // The RBJ cookbook's peaking filter, as Web Audio's BiquadFilterNode and $music/eq draw it.
            double a = Math.pow(10, gains[band] / 40);
            double w0 = 2 * Math.PI * Math.min(frequencies[band], rate / 2.0 - 1) / rate;
            double alpha = Math.sin(w0) / (2 * qs[band]);
            double a0 = 1 + alpha / a;
            coefficients[band] = new double[] {
                (1 + alpha * a) / a0, -2 * Math.cos(w0) / a0, (1 - alpha * a) / a0, -2 * Math.cos(w0) / a0, (1 - alpha / a) / a0,
            };
            state[band] = new double[4 * channels];
        }
    }

    @Override
    public void queueInput(ByteBuffer input) {
        int bytes = input.remaining();
        if (bytes == 0) return;
        input.order(ByteOrder.nativeOrder());
        if (builtVersion != dsp.version) rebuild();
        boolean floats = encoding == C.ENCODING_PCM_FLOAT;
        int frames = bytes / ((floats ? 4 : 2) * channels);
        ByteBuffer output = replaceOutputBuffer(bytes);
        double glide = 1 - Math.exp(-1 / (GLIDE_S * rate));
        double release = 1 - Math.exp(-1 / (RELEASE_S * rate));
        double target = targetGain;
        boolean limit = limiterWanted;
        double[] frame = new double[channels];
        for (int index = 0; index < frames; index++) {
            gain += (target - gain) * glide;
            double peak = 0;
            for (int channel = 0; channel < channels; channel++) {
                double sample = floats ? input.getFloat() : input.getShort() / 32768.0;
                sample *= gain * preamp;
                for (int band = 0; band < coefficients.length; band++) {
                    double[] c = coefficients[band];
                    double[] s = state[band];
                    int at = channel * 4;
                    double y = c[0] * sample + c[1] * s[at] + c[2] * s[at + 1] - c[3] * s[at + 2] - c[4] * s[at + 3];
                    s[at + 1] = s[at];
                    s[at] = sample;
                    s[at + 3] = s[at + 2];
                    s[at + 2] = y;
                    sample = y;
                }
                frame[channel] = sample;
                peak = Math.max(peak, Math.abs(sample));
            }
            // Peaks over the ceiling are caught at once and let go slowly.
            if (limit && peak * limiterGain > ceiling) limiterGain = ceiling / peak;
            else limiterGain += (1 - limiterGain) * release;
            double applied = limit ? limiterGain : 1;
            for (int channel = 0; channel < channels; channel++) {
                double sample = frame[channel] * applied;
                if (floats) {
                    output.putFloat((float) sample);
                } else {
                    output.putShort((short) Math.max(-32768, Math.min(32767, Math.round(sample * 32768))));
                }
            }
        }
        output.flip();
        synchronized (this) {
            if (capture != null) {
                try {
                    ByteBuffer copy = output.duplicate();
                    byte[] raw = new byte[copy.remaining()];
                    copy.get(raw);
                    capture.write(raw);
                    captured += raw.length;
                } catch (IOException failed) {
                    closeCapture();
                }
            }
        }
    }
}
