// SPDX-License-Identifier: AGPL-3.0-only
//
// ExoPlayer's audio renderer, told which queue item each stream of a gapless
// run is. Two things hang on that, both on the playback thread:
//
// - Trimming. Media3 cuts a track's encoder delay and padding as its Format
//   says; a track's input format is given the delivery's numbers instead
//   (`Track.trimDelay`, `trimPadding`, from `exoTrim` in the page), so the
//   server's word decides where one track's real audio meets the next's.
// - Leveling. As a track's first samples leave the decoder, the processor
//   takes its gain, so a join changes level where the tracks meet.
//
// A stream is matched to its item through the playlist: the period it plays
// belongs to a window whose MediaItem's id is the item's key.

package dev.noflex.tv;

import android.content.Context;
import android.os.Handler;
import androidx.annotation.OptIn;
import androidx.media3.common.Format;
import androidx.media3.common.MediaItem;
import androidx.media3.common.Timeline;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.exoplayer.DecoderReuseEvaluation;
import androidx.media3.exoplayer.ExoPlaybackException;
import androidx.media3.exoplayer.FormatHolder;
import androidx.media3.exoplayer.audio.AudioRendererEventListener;
import androidx.media3.exoplayer.audio.AudioSink;
import androidx.media3.exoplayer.audio.MediaCodecAudioRenderer;
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector;
import androidx.media3.exoplayer.source.MediaSource;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;

@OptIn(markerClass = UnstableApi.class)
final class MusicAudioRenderer extends MediaCodecAudioRenderer {
    /** What the page said of a track: how to trim it and how loud to make it. */
    static final class Track {
        final int trimDelay;
        final int trimPadding;
        /** With `trimPadding` -1: added to the padding the file says. */
        final int trimPaddingMore;
        volatile double gainDb;
        volatile boolean limiter;

        Track(int trimDelay, int trimPadding, int trimPaddingMore, double gainDb, boolean limiter) {
            this.trimDelay = trimDelay;
            this.trimPadding = trimPadding;
            this.trimPaddingMore = trimPaddingMore;
            this.gainDb = gainDb;
            this.limiter = limiter;
        }
    }

    private final Map<String, Track> tracks;
    private final MusicProcessor processor;
    private final Timeline.Period period = new Timeline.Period();
    private final Timeline.Window window = new Timeline.Window();
    /** The item each stream offset belongs to, from when the stream was handed over. */
    private final Map<Long, String> byOffset = new HashMap<>();
    private String inputKey;
    private String outputKey;

    MusicAudioRenderer(Context context, MediaCodecSelector selector, Handler handler, AudioRendererEventListener listener,
            AudioSink sink, Map<String, Track> tracks, MusicProcessor processor) {
        super(context, selector, true, handler, listener, sink);
        this.tracks = tracks;
        this.processor = processor;
    }

    /** The item `key` of the playing deck: what the output is playing now. */
    String outputKey() {
        return outputKey;
    }

    private String keyOf(MediaSource.MediaPeriodId id) {
        Timeline timeline = getTimeline();
        if (id == null || timeline == null || timeline.isEmpty()) return null;
        int index = timeline.getIndexOfPeriod(id.periodUid);
        if (index < 0) return null;
        timeline.getPeriod(index, period);
        MediaItem item = timeline.getWindow(period.windowIndex, window).mediaItem;
        return item.mediaId;
    }

    @Override
    protected void onStreamChanged(Format[] formats, long startPositionUs, long offsetUs, MediaSource.MediaPeriodId id) throws ExoPlaybackException {
        inputKey = keyOf(id);
        if (inputKey != null) byOffset.put(offsetUs, inputKey);
        if (byOffset.size() > 32) byOffset.clear();
        super.onStreamChanged(formats, startPositionUs, offsetUs, id);
    }

    @Override
    protected DecoderReuseEvaluation onInputFormatChanged(FormatHolder holder) throws ExoPlaybackException {
        Track track = inputKey == null ? null : tracks.get(inputKey);
        if (track != null && holder.format != null && (track.trimDelay >= 0 || track.trimPadding >= 0 || track.trimPaddingMore > 0)) {
            Format.Builder format = holder.format.buildUpon();
            if (track.trimDelay >= 0) format.setEncoderDelay(track.trimDelay);
            if (track.trimPadding >= 0) format.setEncoderPadding(track.trimPadding);
            else if (track.trimPaddingMore > 0) format.setEncoderPadding(holder.format.encoderPadding + track.trimPaddingMore);
            holder.format = format.build();
        }
        return super.onInputFormatChanged(holder);
    }

    @Override
    protected void onOutputStreamOffsetUsChanged(long offsetUs) {
        super.onOutputStreamOffsetUsChanged(offsetUs);
        String key = byOffset.get(offsetUs);
        if (key == null) return;
        outputKey = key;
        Track track = tracks.get(key);
        if (track != null) processor.setGainDb(track.gainDb, track.limiter);
    }
}
