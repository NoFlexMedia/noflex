// SPDX-License-Identifier: AGPL-3.0-only

package dev.noflex.tv;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertTrue;

import androidx.media3.common.C;
import androidx.media3.common.audio.AudioProcessor.AudioFormat;
import androidx.media3.common.audio.AudioProcessor.StreamMetadata;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import org.junit.Test;

public class DialogueBoostProcessorTest {
    private static final int RATE = 48_000;
    private static final int FRAMES = 256;

    private static AudioFormat pcm(int channels) {
        return new AudioFormat(RATE, channels, C.ENCODING_PCM_16BIT);
    }

    private static ByteBuffer silence(int channels) {
        ByteBuffer buffer = ByteBuffer.allocateDirect(FRAMES * channels * 2).order(ByteOrder.nativeOrder());
        while (buffer.hasRemaining()) buffer.putShort((short) 0);
        buffer.flip();
        return buffer;
    }

    @Test
    public void stereoNextDoesNotLetBoostedSurroundPassAsItIs() throws Exception {
        DialogueBoostProcessor processor = new DialogueBoostProcessor(true);
        processor.configure(pcm(6));
        processor.flush(StreamMetadata.DEFAULT);
        // Stereo is pending while the 5.1 still drains into a stereo buffer.
        processor.configure(pcm(2));
        assertFalse(processor.setEnabled(false));
        processor.queueInput(silence(6));
        assertEquals(FRAMES * 2 * 2, processor.getOutput().remaining());
    }

    @Test
    public void surroundPendingRefusesTurningOff() throws Exception {
        DialogueBoostProcessor processor = new DialogueBoostProcessor(true);
        processor.configure(pcm(2));
        processor.flush(StreamMetadata.DEFAULT);
        processor.configure(pcm(6));
        // Off, the 5.1 would need a new sink once it is flushed in.
        assertFalse(processor.setEnabled(false));
        processor.flush(StreamMetadata.DEFAULT);
        processor.queueInput(silence(6));
        assertEquals(FRAMES * 2 * 2, processor.getOutput().remaining());
    }

    @Test
    public void stereoSwitchesInPlace() throws Exception {
        DialogueBoostProcessor processor = new DialogueBoostProcessor(true);
        processor.configure(pcm(2));
        processor.flush(StreamMetadata.DEFAULT);
        assertTrue(processor.setEnabled(false));
        processor.queueInput(silence(2));
        assertEquals(FRAMES * 2 * 2, processor.getOutput().remaining());
    }
}
