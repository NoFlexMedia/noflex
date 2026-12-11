// SPDX-License-Identifier: AGPL-3.0-only
//
// Dialogue boost in ExoPlayer's audio sink, ahead of its own processors. Shaped,
// the sound comes out in stereo as the server's does; unshaped, it passes as it is.

package dev.noflex.tv;

import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.audio.BaseAudioProcessor;
import androidx.media3.common.util.UnstableApi;
import java.nio.ByteBuffer;

@OptIn(markerClass = UnstableApi.class)
final class DialogueBoostProcessor extends BaseAudioProcessor {
    private volatile boolean enabled;
    /**
     * Playing PCM that comes out in the shape it went in, so switching needs no new
     * sink. Taken from the active formats at a flush, not from {@link #onConfigure},
     * which describes the next ones while the old audio still drains.
     */
    private volatile boolean switchable;
    /** The same for the format configured but not yet flushed in. */
    private volatile boolean pendingSwitchable;
    private DialogueBoost shaper;
    private boolean shaping;
    private float[] in = new float[0];
    private float[] out = new float[0];

    DialogueBoostProcessor(boolean enabled) {
        this.enabled = enabled;
    }

    /**
     * Shape the sound or stop, from any thread. False where that would change the
     * sound's channels, or it isn't PCM: only a new sink can take that.
     */
    boolean setEnabled(boolean on) {
        if (on == enabled) return true;
        if (!switchable || !pendingSwitchable) return false;
        enabled = on;
        return true;
    }

    @Override
    protected AudioFormat onConfigure(AudioFormat input) {
        boolean pcm = input.encoding == C.ENCODING_PCM_16BIT || input.encoding == C.ENCODING_PCM_FLOAT;
        pendingSwitchable = pcm && input.channelCount <= 2;
        if (!pcm || (!enabled && !pendingSwitchable)) return AudioFormat.NOT_SET;
        return new AudioFormat(input.sampleRate, pendingSwitchable ? input.channelCount : 2, input.encoding);
    }

    @Override
    public void queueInput(ByteBuffer input) {
        int frames = input.remaining() / inputAudioFormat.bytesPerFrame;
        ByteBuffer output = replaceOutputBuffer(frames * outputAudioFormat.bytesPerFrame);
        // Turned off while the next format was pending, it keeps shaping what can't pass as it is.
        boolean on = enabled || !switchable;
        if (!on) {
            output.put(input);
        } else {
            // Turned back on, it forgets what it heard before it was turned off.
            if (!shaping) shaper.reset();
            int inChannels = inputAudioFormat.channelCount;
            int outChannels = outputAudioFormat.channelCount;
            boolean floats = inputAudioFormat.encoding == C.ENCODING_PCM_FLOAT;
            if (in.length < frames * inChannels) in = new float[frames * inChannels];
            if (out.length < frames * outChannels) out = new float[frames * outChannels];
            for (int index = 0; index < frames * inChannels; index++) in[index] = floats ? input.getFloat() : input.getShort() / 32768f;
            shaper.process(in, inChannels, out, outChannels, frames);
            for (int index = 0; index < frames * outChannels; index++) {
                if (floats) output.putFloat(out[index]);
                else output.putShort((short) Math.max(Short.MIN_VALUE, Math.min(Short.MAX_VALUE, Math.round(out[index] * 32768f))));
            }
        }
        shaping = on;
        output.flip();
    }

    @Override
    protected void onFlush() {
        switchable = isActive()
                && inputAudioFormat.channelCount == outputAudioFormat.channelCount
                && inputAudioFormat.encoding == outputAudioFormat.encoding;
        if (!isActive()) return;
        shaper = new DialogueBoost(outputAudioFormat.sampleRate);
        shaping = true;
    }

    @Override
    protected void onReset() {
        shaper = null;
        switchable = false;
        pendingSwitchable = false;
    }
}
