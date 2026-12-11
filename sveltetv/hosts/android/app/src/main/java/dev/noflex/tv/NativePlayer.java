// SPDX-License-Identifier: AGPL-3.0-only
//
// The page's video, played by Media3's ExoPlayer onto a SurfaceView under the
// WebView. Chromium builds Dolby Vision only for Cast and Windows and never passes
// Dolby audio through, so the WebView's own <video> can't do either. A SurfaceView
// rather than a TextureView: its buffers go to the display as they are, which keeps
// HDR, Dolby Vision and the hardware video plane, where a texture would lose them.
//
// The page drives it through NoFlexHost (src/lib/player/exoplayer.ts) and hears back
// through `window.noflexPlayer`: every message carries the player's state, so the
// page's reads are of its last copy and never cross threads.

package dev.noflex.tv;

import android.content.Context;
import android.media.MediaFormat;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.view.Gravity;
import android.view.Surface;
import android.view.SurfaceView;
import android.view.View;
import android.widget.FrameLayout;
import androidx.annotation.OptIn;
import androidx.media3.common.AudioAttributes;
import androidx.media3.common.C;
import androidx.media3.common.Format;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MimeTypes;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.PlaybackParameters;
import androidx.media3.common.Player;
import androidx.media3.common.Timeline;
import androidx.media3.common.TrackGroup;
import androidx.media3.common.TrackSelectionOverride;
import androidx.media3.common.Tracks;
import androidx.media3.common.VideoSize;
import androidx.media3.common.audio.AudioProcessor;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.DefaultHttpDataSource;
import androidx.media3.exoplayer.DecoderCounters;
import androidx.media3.exoplayer.DecoderReuseEvaluation;
import androidx.media3.exoplayer.DefaultLoadControl;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.analytics.AnalyticsListener;
import androidx.media3.exoplayer.audio.AudioSink;
import androidx.media3.exoplayer.audio.DefaultAudioSink;
import androidx.media3.exoplayer.audio.ForwardingAudioSink;
import androidx.media3.exoplayer.hls.HlsMediaSource;
import androidx.media3.exoplayer.source.MediaLoadData;
import androidx.media3.exoplayer.source.MediaSource;
import androidx.media3.exoplayer.source.ProgressiveMediaSource;
import androidx.media3.exoplayer.trackselection.DefaultTrackSelector;
import androidx.media3.exoplayer.upstream.DefaultBandwidthMeter;
import androidx.media3.exoplayer.upstream.DefaultLoadErrorHandlingPolicy;
import androidx.media3.exoplayer.video.VideoFrameMetadataListener;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

@OptIn(markerClass = UnstableApi.class)
final class NativePlayer {
    interface Page {
        /** A message for `window.noflexPlayer`, on the main thread. */
        void send(String json);

        /** Whether the page should let video show through it. */
        void showVideo(boolean shown);
    }

    private static final String TAG = "NoFlexPlayer";
    // The server holds a request for up to 45 s while it encodes. Anything else answers
    // at once, so a read that long without a byte is a connection the network dropped,
    // and a new one is asked for while the buffer still covers it.
    private static final int ENCODE_READ_TIMEOUT_MS = 60_000;
    private static final int READ_TIMEOUT_MS = 20_000;
    private static final int CONNECT_TIMEOUT_MS = 15_000;
    // Up to two minutes ahead, to ride out a network that drops for a while. Media3's
    // byte budget (about 140 MB) still bounds it, so a 4K stream holds less than this
    // and memory peaks no higher than at its default.
    private static final int BUFFER_MS = 120_000;
    // How often the page hears where playback is, as a <video>'s timeupdate.
    private static final int TICK_MS = 250;
    // Times a stream that failed on the network is opened again before the page hears.
    private static final int REOPENS = 3;
    private static final int FRAMES_FOR_RATE = 48;

    private final Context context;
    private final SurfaceView surface;
    private final Page page;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final Timeline.Window window = new Timeline.Window();
    private final Runnable tick = this::tick;

    private ExoPlayer player;
    private DefaultBandwidthMeter meter;
    /** The page's player this is; messages for an older one are ignored there. */
    private int id;
    private boolean readied;
    /** The audio stream the page asked for, until the tracks are known. */
    private int chosenAudio = -1;
    private int reopens;
    private int videoTracks;
    private long lastPosition = -1;
    private String decoder;
    private Format videoFormat;
    private final List<TrackGroup> audioGroups = new ArrayList<>();
    private final List<Integer> audioIndices = new ArrayList<>();
    // Read from the page's bridge thread, by setDialogueBoost.
    private volatile DialogueBoostProcessor shaper;
    /** This player's sink may pass encoded sound through, which nothing here can shape. */
    private volatile boolean bitstreams;

    NativePlayer(Context context, SurfaceView surface, Page page) {
        this.context = context;
        this.surface = surface;
        this.page = page;
    }

    /** Plays `source` (`VideoSource` in src/lib/player/types.ts, with the page's `id`). */
    void load(JSONObject source) {
        release();
        id = source.optInt("id");
        readied = false;
        reopens = 0;
        videoTracks = 0;
        lastPosition = -1;
        decoder = null;
        videoFormat = null;
        boolean live = source.optBoolean("live");
        chosenAudio = source.isNull("audioStream") ? -1 : source.optInt("audioStream", -1);
        // A ladder starts as high as the last stream held, or at the top: Auto tries the best first.
        long estimate = source.isNull("bandwidthBps") ? 50_000_000L : source.optLong("bandwidthBps", 50_000_000L);
        meter = new DefaultBandwidthMeter.Builder(context).setInitialBitrateEstimate(estimate).build();

        DefaultTrackSelector selector = new DefaultTrackSelector(context);
        // Subtitles are the page's, drawn on its canvas.
        selector.setParameters(selector.buildUponParameters().setTrackTypeDisabled(C.TRACK_TYPE_TEXT, true));
        boolean boost = source.optBoolean("dialogueBoost");
        shaper = new DialogueBoostProcessor(boost);
        bitstreams = !boost && Capabilities.passesThrough(context);
        player = new ExoPlayer.Builder(context, new Renderers(context, shaper, boost).setEnableDecoderFallback(true))
                .setBandwidthMeter(meter)
                .setTrackSelector(selector)
                .setLoadControl(new DefaultLoadControl.Builder()
                        .setBufferDurationsMs(BUFFER_MS, BUFFER_MS,
                                DefaultLoadControl.DEFAULT_BUFFER_FOR_PLAYBACK_MS,
                                DefaultLoadControl.DEFAULT_BUFFER_FOR_PLAYBACK_AFTER_REBUFFER_MS)
                        .build())
                .setAudioAttributes(new AudioAttributes.Builder()
                        .setUsage(C.USAGE_MEDIA)
                        .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
                        .build(), true)
                .build();
        // matchFrameRate asks for more than Media3 does, so Media3 mustn't undo it.
        if (Build.VERSION.SDK_INT >= 31) player.setVideoChangeFrameRateStrategy(C.VIDEO_CHANGE_FRAME_RATE_STRATEGY_OFF);
        player.addListener(listener);
        player.addAnalyticsListener(analytics);
        player.setVideoFrameMetadataListener(new FrameRate());
        surface.setVisibility(View.VISIBLE);
        page.showVideo(true);
        player.setVideoSurfaceView(surface);

        DefaultHttpDataSource.Factory http = new DefaultHttpDataSource.Factory()
                .setConnectTimeoutMs(CONNECT_TIMEOUT_MS)
                .setReadTimeoutMs(source.optBoolean("encodes") ? ENCODE_READ_TIMEOUT_MS : READ_TIMEOUT_MS)
                .setAllowCrossProtocolRedirects(true)
                .setUserAgent("NoFlex TV");
        MediaItem item = MediaItem.fromUri(Uri.parse(source.optString("url")));
        MediaSource media = source.optBoolean("hls")
                ? new HlsMediaSource.Factory(http).setLoadErrorHandlingPolicy(new Patient()).createMediaSource(item)
                : new ProgressiveMediaSource.Factory(http).setLoadErrorHandlingPolicy(new Patient()).createMediaSource(item);
        long startMs = live ? 0 : Math.round(source.optDouble("startSeconds", 0) * 1000);
        Log.i(TAG, "load " + (source.optBoolean("hls") ? "hls" : "file") + (live ? " live" : "") + " from " + startMs + " ms");
        // An encode's playlist is the whole title, and a linear one's grows like a live
        // stream's, which would otherwise be joined at its edge.
        if (live) player.setMediaSource(media);
        else player.setMediaSource(media, startMs);
        player.setPlayWhenReady(true);
        player.prepare();
        main.post(tick);
    }

    /** Ends playback, if `forId` is what's playing: an older player's goodbye is late. */
    void destroy(int forId) {
        if (forId == id) release();
    }

    void play() {
        if (player == null) return;
        if (player.getPlaybackState() == Player.STATE_ENDED) player.seekToDefaultPosition();
        player.play();
    }

    void pause() {
        if (player != null) player.pause();
    }

    void seek(double seconds) {
        if (player != null) player.seekTo(Math.max(0, Math.round(seconds * 1000) - firstPeriodMs()));
    }

    void setRate(double rate) {
        if (player != null) player.setPlaybackParameters(new PlaybackParameters((float) rate));
    }

    void setAudioTrack(int track) {
        if (player == null || track < 0 || track >= audioGroups.size()) return;
        player.setTrackSelectionParameters(player.getTrackSelectionParameters().buildUpon()
                .setOverrideForType(new TrackSelectionOverride(audioGroups.get(track), audioIndices.get(track)))
                .build());
    }

    /**
     * Shape the sound for dialogue boost or stop, from any thread. False where this
     * player can't switch as it plays: the page then opens it again with the change.
     */
    boolean setDialogueBoost(boolean on) {
        DialogueBoostProcessor current = shaper;
        return current != null && !(on && bitstreams) && current.setEnabled(on);
    }

    /** The activity left the screen: a film shouldn't play on behind the launcher. */
    void stopped() {
        if (player != null) player.pause();
    }

    /** The activity is going. */
    void close() {
        release();
    }

    private void release() {
        main.removeCallbacks(tick);
        if (player == null) return;
        player.release();
        player = null;
        shaper = null;
        audioGroups.clear();
        audioIndices.clear();
        surface.setVisibility(View.GONE);
        surface.setLayoutParams(new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT, Gravity.CENTER));
        page.showVideo(false);
    }

    private void tick() {
        if (player == null) return;
        long position = player.getCurrentPosition();
        if (player.isPlaying() && position != lastPosition) {
            lastPosition = position;
            send("time", null);
        } else {
            // Buffer, bandwidth and dropped frames move while paused too.
            send("state", null);
        }
        main.postDelayed(tick, TICK_MS);
    }

    /**
     * Where the window starts in its period, so positions run on across a live
     * playlist's slide as a <video>'s currentTime does. Zero for a whole title.
     */
    private long firstPeriodMs() {
        Timeline timeline = player.getCurrentTimeline();
        if (timeline.isEmpty()) return 0;
        return timeline.getWindow(player.getCurrentMediaItemIndex(), window).getPositionInFirstPeriodMs();
    }

    private void send(String type, JSONObject message) {
        if (player == null) return;
        try {
            JSONObject out = message == null ? new JSONObject() : message;
            long first = firstPeriodMs();
            long duration = player.getDuration();
            out.put("id", id);
            out.put("type", type);
            out.put("position", (player.getCurrentPosition() + first) / 1000.0);
            out.put("duration", duration == C.TIME_UNSET ? 0 : (duration + first) / 1000.0);
            out.put("buffered", (player.getBufferedPosition() + first) / 1000.0);
            out.put("paused", !player.getPlayWhenReady());
            VideoSize size = player.getVideoSize();
            out.put("width", Math.round(size.width * size.pixelWidthHeightRatio));
            out.put("height", size.height);
            DecoderCounters counters = player.getVideoDecoderCounters();
            if (counters != null) {
                out.put("droppedFrames", counters.droppedBufferCount);
                out.put("totalFrames", counters.renderedOutputBufferCount + counters.droppedBufferCount + counters.skippedOutputBufferCount);
            }
            out.put("bandwidthBps", meter.getBitrateEstimate());
            if (videoFormat != null) {
                if (videoFormat.bitrate != Format.NO_VALUE) out.put("streamBitrateBps", videoFormat.bitrate);
                out.put("codec", videoFormat.codecs != null ? videoFormat.codecs : videoFormat.sampleMimeType);
            }
            if (decoder != null) out.put("decoder", decoder);
            page.send(out.toString());
        } catch (JSONException impossible) {
            Log.e(TAG, "message", impossible);
        }
    }

    /** Sizes the surface to the picture, centred: a decoder stretches to whatever it's given. */
    private void fit(VideoSize size) {
        View parent = (View) surface.getParent();
        if (size.width == 0 || size.height == 0 || parent == null) return;
        float aspect = size.width * size.pixelWidthHeightRatio / size.height;
        int width = parent.getWidth();
        int height = Math.round(width / aspect);
        if (height > parent.getHeight()) {
            height = parent.getHeight();
            width = Math.round(height * aspect);
        }
        surface.setLayoutParams(new FrameLayout.LayoutParams(width, height, Gravity.CENTER));
    }

    private void readTracks(Tracks tracks) {
        audioGroups.clear();
        audioIndices.clear();
        videoTracks = 0;
        JSONArray list = new JSONArray();
        int current = 0;
        for (Tracks.Group group : tracks.getGroups()) {
            if (group.getType() == C.TRACK_TYPE_VIDEO) videoTracks += group.length;
            if (group.getType() != C.TRACK_TYPE_AUDIO) continue;
            for (int index = 0; index < group.length; index++) {
                if (!group.isTrackSupported(index, true)) continue;
                Format format = group.getTrackFormat(index);
                if (group.isTrackSelected(index)) current = audioGroups.size();
                try {
                    list.put(new JSONObject()
                            .put("id", audioGroups.size())
                            .put("language", format.language == null ? "" : format.language)
                            .put("label", format.label == null ? "" : format.label));
                } catch (JSONException impossible) {
                    Log.e(TAG, "track", impossible);
                }
                audioGroups.add(group.getMediaTrackGroup());
                audioIndices.add(index);
            }
        }
        // A prepared version lists every stream, in the source's order.
        if (chosenAudio >= 0 && chosenAudio < audioGroups.size()) {
            current = chosenAudio;
            setAudioTrack(chosenAudio);
        }
        chosenAudio = -1;
        if (audioGroups.isEmpty()) return;
        try {
            send("tracks", new JSONObject().put("tracks", list).put("current", current));
        } catch (JSONException impossible) {
            Log.e(TAG, "tracks", impossible);
        }
    }

    private boolean reopen(PlaybackException error) {
        boolean network = error.errorCode >= PlaybackException.ERROR_CODE_IO_UNSPECIFIED
                && error.errorCode < PlaybackException.ERROR_CODE_PARSING_CONTAINER_MALFORMED;
        if (error.errorCode == PlaybackException.ERROR_CODE_BEHIND_LIVE_WINDOW) {
            player.seekToDefaultPosition();
        } else if (!network || reopens >= REOPENS) {
            return false;
        }
        reopens++;
        player.prepare();
        return true;
    }

    private final Player.Listener listener = new Player.Listener() {
        @Override
        public void onPlaybackStateChanged(int state) {
            if (state == Player.STATE_BUFFERING && player.getPlayWhenReady()) send("waiting", null);
            if (state == Player.STATE_READY && !readied) {
                readied = true;
                send("ready", null);
            }
            if (state == Player.STATE_READY) reopens = 0;
            if (state == Player.STATE_ENDED) send("ended", null);
        }

        @Override
        public void onIsPlayingChanged(boolean playing) {
            if (playing) send("playing", null);
        }

        @Override
        public void onPlayWhenReadyChanged(boolean playWhenReady, int reason) {
            if (!playWhenReady) send("paused", null);
        }

        @Override
        public void onTracksChanged(Tracks tracks) {
            readTracks(tracks);
        }

        @Override
        public void onVideoSizeChanged(VideoSize size) {
            fit(size);
        }

        @Override
        public void onPlayerError(PlaybackException error) {
            Log.w(TAG, "playback failed: " + error.getErrorCodeName(), error);
            if (reopen(error)) return;
            try {
                send("error", new JSONObject().put("message", "This stream couldn’t be played."));
            } catch (JSONException impossible) {
                Log.e(TAG, "error", impossible);
            }
        }
    };

    private final AnalyticsListener analytics = new AnalyticsListener() {
        @Override
        public void onDownstreamFormatChanged(EventTime time, MediaLoadData data) {
            Format format = data.trackFormat;
            // HLS reports a variant's chunks as DEFAULT, with the variant's format.
            boolean video = data.trackType == C.TRACK_TYPE_VIDEO || (data.trackType == C.TRACK_TYPE_DEFAULT && format != null && format.height > 0);
            if (!video || format == null || videoTracks < 2) return;
            try {
                send("level", new JSONObject().put("levelHeight", format.height).put("levelBitrate", Math.max(0, format.bitrate)));
            } catch (JSONException impossible) {
                Log.e(TAG, "level", impossible);
            }
        }

        @Override
        public void onVideoDecoderInitialized(EventTime time, String name, long initializedTimestampMs, long initializationDurationMs) {
            decoder = name;
            Log.i(TAG, "video decoder " + name);
        }

        @Override
        public void onVideoInputFormatChanged(EventTime time, Format format, DecoderReuseEvaluation reuse) {
            videoFormat = format;
            Log.i(TAG, "video " + format.sampleMimeType + " " + format.codecs + " " + format.width + "x" + format.height + " " + format.colorInfo);
        }

        @Override
        public void onAudioDecoderInitialized(EventTime time, String name, long initializedTimestampMs, long initializationDurationMs) {
            Log.i(TAG, "audio decoder " + name);
        }
    };

    /**
     * Puts dialogue boost ahead of the sink's own processors. With it on, the sink
     * takes only PCM, so a Dolby or DTS stream is decoded here rather than passed
     * through to the TV or receiver, where it couldn't be shaped; the page leaves
     * what only passes through to the server (`androidCapabilities`).
     */
    private static final class Renderers extends DefaultRenderersFactory {
        private final DialogueBoostProcessor shaper;
        private final boolean boost;

        Renderers(Context context, DialogueBoostProcessor shaper, boolean boost) {
            super(context);
            this.shaper = shaper;
            this.boost = boost;
        }

        @Override
        protected AudioSink buildAudioSink(Context context, boolean enableFloatOutput, boolean enableAudioOutputPlaybackParameters) {
            AudioSink sink = new DefaultAudioSink.Builder(context)
                    .setEnableFloatOutput(enableFloatOutput)
                    .setEnableAudioOutputPlaybackParameters(enableAudioOutputPlaybackParameters)
                    .setAudioProcessors(new AudioProcessor[] {shaper})
                    .build();
            if (!boost) return sink;
            return new ForwardingAudioSink(sink) {
                @Override
                public boolean supportsFormat(Format format) {
                    return MimeTypes.AUDIO_RAW.equals(format.sampleMimeType) && super.supportsFormat(format);
                }

                @Override
                public int getFormatSupport(Format format) {
                    return MimeTypes.AUDIO_RAW.equals(format.sampleMimeType) ? super.getFormatSupport(format) : SINK_FORMAT_UNSUPPORTED;
                }
            };
        }
    }

    /**
     * Retries what the server hasn't written yet. It answers 404 until an encode has
     * written a playlist and holds a segment request while it encodes; hls.js retries
     * through both, and ExoPlayer's own policy gives up after three tries, or drops a
     * ladder's step for good.
     */
    private static final class Patient extends DefaultLoadErrorHandlingPolicy {
        @Override
        public long getRetryDelayMsFor(LoadErrorInfo info) {
            if (super.getRetryDelayMsFor(info) == C.TIME_UNSET) return C.TIME_UNSET;
            return Math.min(500L * info.errorCount, 3_000L);
        }

        @Override
        public int getMinimumLoadableRetryCount(int dataType) {
            // About 80 s of retries at the delays above.
            return 30;
        }

        @Override
        public FallbackSelection getFallbackSelectionFor(FallbackOptions options, LoadErrorInfo info) {
            return null;
        }
    }

    /**
     * Asks the display for the film's frame rate, which a TV set to match content
     * switches its mode for. Media3 asks only for seamless switches, which a TV going
     * from 60 Hz to 24 rarely is; the system still follows the viewer's setting.
     * Called on the playback thread, for each frame until the rate is known.
     */
    private final class FrameRate implements VideoFrameMetadataListener {
        private final long[] times = new long[FRAMES_FOR_RATE];
        private int count;
        private boolean known;

        @Override
        public void onVideoFrameAboutToBeRendered(long presentationTimeUs, long releaseTimeNs, Format format, MediaFormat mediaFormat) {
            if (known || Build.VERSION.SDK_INT < 31) return;
            float rate = format.frameRate;
            if (rate <= 0) {
                times[count++] = presentationTimeUs;
                if (count < FRAMES_FOR_RATE) return;
                long[] gaps = new long[FRAMES_FOR_RATE - 1];
                for (int index = 1; index < FRAMES_FOR_RATE; index++) gaps[index - 1] = times[index] - times[index - 1];
                Arrays.sort(gaps);
                // The middle half's mean: a seek or a dropped frame makes the odd gap,
                // and Matroska's millisecond timestamps make 24 fps 41, 42, 42 ms.
                long sum = 0;
                for (int index = gaps.length / 4; index < gaps.length * 3 / 4; index++) sum += gaps[index];
                float gap = (float) sum / (gaps.length * 3 / 4 - gaps.length / 4);
                if (gap <= 0) {
                    count = 0;
                    return;
                }
                rate = 1_000_000f / gap;
            }
            known = true;
            float matched = rate;
            main.post(() -> matchFrameRate(matched));
        }
    }

    private void matchFrameRate(float rate) {
        if (Build.VERSION.SDK_INT < 31 || player == null) return;
        Surface target = surface.getHolder().getSurface();
        if (target == null || !target.isValid()) return;
        Log.i(TAG, "frame rate " + rate);
        target.setFrameRate(rate, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE, Surface.CHANGE_FRAME_RATE_ALWAYS);
    }
}
