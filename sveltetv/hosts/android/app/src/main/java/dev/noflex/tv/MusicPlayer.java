// SPDX-License-Identifier: AGPL-3.0-only
//
// Music's two decks, each a Media3 ExoPlayer, driven by the page's engine
// (src/lib/music/exoDecks.ts) through NoFlexHost and heard through
// `window.noflexMusic`. The page decides what plays and how each track hands
// over; this carries it out:
//
// - A gapless run is one deck's playlist. ExoPlayer decodes it as one stream,
//   each track trimmed to its real samples (MusicAudioRenderer), so tracks
//   meet without a gap.
// - A sweet fade (`handover`) starts the next track on the other deck where
//   the server's plan says, and crosses the two on equal-power curves, set
//   through each deck's volume every 20 ms.
// - Leveling, the equalizer and the limiter are each deck's MusicProcessor;
//   the volume is the listener's alone.
//
// Nothing here is the video player's: it has no surface, and the video
// NativePlayer is left alone.

package dev.noflex.tv;

import android.content.Context;
import android.media.AudioAttributes;
import android.media.AudioFocusRequest;
import android.media.AudioManager;
import android.net.Uri;
import android.os.Build;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import androidx.annotation.OptIn;
import androidx.media3.common.C;
import androidx.media3.common.MediaItem;
import androidx.media3.common.PlaybackException;
import androidx.media3.common.Player;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.datasource.DefaultHttpDataSource;
import androidx.media3.exoplayer.DefaultRenderersFactory;
import androidx.media3.exoplayer.ExoPlayer;
import androidx.media3.exoplayer.Renderer;
import androidx.media3.exoplayer.audio.AudioRendererEventListener;
import androidx.media3.exoplayer.audio.AudioSink;
import androidx.media3.exoplayer.audio.DefaultAudioSink;
import androidx.media3.exoplayer.mediacodec.MediaCodecSelector;
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory;
import java.util.ArrayList;
import java.util.Map;
import java.util.concurrent.ConcurrentHashMap;
import org.json.JSONException;
import org.json.JSONObject;

@OptIn(markerClass = UnstableApi.class)
final class MusicPlayer {
    interface Page {
        /** A message for `window.noflexMusic`, on the main thread. */
        void send(String json);
    }

    private static final String TAG = "NoFlexMusic";
    private static final int TICK_MS = 250;
    private static final int FADE_STEP_MS = 20;

    /** One deck: a player, its processor and renderer, and the items it holds. */
    private final class Deck {
        final ExoPlayer player;
        final MusicProcessor processor;
        MusicAudioRenderer renderer;

        Deck(String name) {
            processor = new MusicProcessor(dsp);
            DefaultRenderersFactory renderers = new DefaultRenderersFactory(context) {
                @Override
                protected AudioSink buildAudioSink(Context context, boolean floatOutput, boolean playbackParams) {
                    return new DefaultAudioSink.Builder(context)
                            .setAudioProcessors(new androidx.media3.common.audio.AudioProcessor[] {processor})
                            .build();
                }

                @Override
                protected void buildAudioRenderers(Context context, int mode, MediaCodecSelector selector, boolean fallback,
                        AudioSink sink, Handler handler, AudioRendererEventListener listener, ArrayList<Renderer> out) {
                    renderer = new MusicAudioRenderer(context, selector, handler, listener, sink, tracks, processor);
                    out.add(renderer);
                }
            }.setEnableDecoderFallback(true);
            DefaultHttpDataSource.Factory http = new DefaultHttpDataSource.Factory()
                    .setConnectTimeoutMs(15_000)
                    // An encode still being written is held open by the server while it grows.
                    .setReadTimeoutMs(60_000)
                    .setAllowCrossProtocolRedirects(true)
                    .setUserAgent("NoFlex TV");
            player = new ExoPlayer.Builder(context, renderers)
                    .setMediaSourceFactory(new DefaultMediaSourceFactory(http))
                    .setAudioAttributes(new androidx.media3.common.AudioAttributes.Builder()
                            .setUsage(C.USAGE_MEDIA)
                            .setContentType(C.AUDIO_CONTENT_TYPE_MUSIC)
                            .build(), false)
                    .build();
            player.addListener(new Player.Listener() {
                @Override
                public void onMediaItemTransition(MediaItem item, int reason) {
                    if (Deck.this != live() || item == null) return;
                    if (reason == Player.MEDIA_ITEM_TRANSITION_REASON_AUTO) send("advanced", key(item));
                }

                @Override
                public void onPlaybackStateChanged(int state) {
                    if (Deck.this != live()) return;
                    if (state == Player.STATE_BUFFERING && player.getPlayWhenReady()) send("waiting", null);
                    if (state == Player.STATE_ENDED) ended();
                }

                @Override
                public void onIsPlayingChanged(boolean playing) {
                    if (Deck.this == live() && playing) send("playing", null);
                }

                @Override
                public void onPlayerError(PlaybackException error) {
                    Log.w(TAG, name + " failed: " + error.getErrorCodeName(), error);
                    if (Deck.this != live()) {
                        cancelHandover();
                        return;
                    }
                    try {
                        page.send(new JSONObject().put("type", "error").put("message", "This track couldn’t be played.").toString());
                    } catch (JSONException impossible) {
                        Log.e(TAG, "error", impossible);
                    }
                }
            });
        }

        void clear() {
            player.stop();
            player.clearMediaItems();
            player.setVolume(volume);
        }
    }

    /** A handover planned on the spare deck, as the page's plan says (`TransitionPlan`, ms in each track). */
    private static final class Handover {
        String outgoingKey;
        String incomingKey;
        long outgoingEndMs;
        long fadeOutStartMs;
        long incomingStartMs;
        long fadeInMs;
        long overlapMs;
        boolean sweet;
        boolean begun;
        long begunAt;
    }

    private final Context context;
    private final Page page;
    private final MusicSession session;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final MusicProcessor.Dsp dsp = new MusicProcessor.Dsp();
    private final Map<String, MusicAudioRenderer.Track> tracks = new ConcurrentHashMap<>();
    private final Deck[] decks = new Deck[2];
    private int live;
    private float volume = 1;
    private boolean wanted;
    private Handover handover;
    private Deck fadingOut;
    private AudioFocusRequest focusRequest;
    private final Runnable tick = this::tick;
    private final Runnable fadeStep = this::fadeStep;

    MusicPlayer(Context context, Page page) {
        this.context = context;
        this.page = page;
        this.session = new MusicSession(context, this::command);
    }

    private Deck deck(int index) {
        if (decks[index] == null) decks[index] = new Deck(index == 0 ? "deck A" : "deck B");
        return decks[index];
    }

    private Deck live() {
        return decks[live];
    }

    private Deck spare() {
        return deck(1 - live);
    }

    private static String key(MediaItem item) {
        return item == null ? null : item.mediaId;
    }

    /** A track as the page sends it: kept for the renderer, and made an item. */
    private MediaItem item(JSONObject track) {
        String key = String.valueOf(track.optLong("key"));
        tracks.put(key, new MusicAudioRenderer.Track(track.optInt("trimDelay", -1), track.optInt("trimPadding", -1), track.optInt("trimPaddingMore", 0),
                track.optDouble("gainDb", 0), track.optBoolean("limiter")));
        return new MediaItem.Builder().setMediaId(key).setUri(Uri.parse(track.optString("url"))).build();
    }

    // ---- what the page asks ----------------------------------------------------------------

    /** Plays `track` alone from `offsetMs`, emptying both decks. */
    void start(JSONObject track) {
        cancelHandover();
        for (Deck each : decks) if (each != null) each.clear();
        if (tracks.size() > 64) tracks.clear();
        Deck target = deck(live);
        MediaItem item = item(track);
        MusicAudioRenderer.Track known = tracks.get(item.mediaId);
        if (known != null) target.processor.setGainDb(known.gainDb, known.limiter);
        target.player.setVolume(volume);
        target.player.setMediaItem(item, track.optLong("offsetMs"));
        target.player.prepare();
        wanted = track.optBoolean("play");
        if (wanted) takeFocus();
        target.player.setPlayWhenReady(wanted);
        Log.i(TAG, "start " + track.optString("container") + " " + track.optString("codec") + " trim " + track.optInt("trimDelay") + "/" + track.optInt("trimPadding") + (track.optInt("trimPaddingMore") > 0 ? "+" + track.optInt("trimPaddingMore") : ""));
        main.removeCallbacks(tick);
        main.post(tick);
    }

    /** Joins `track` gaplessly after what the live deck holds. */
    boolean append(JSONObject track) {
        Deck target = live();
        if (target == null || target.player.getMediaItemCount() == 0) return false;
        target.player.addMediaItem(item(track));
        return true;
    }

    /** Lines `track` up on the spare deck, to start and cross as `plan` says. */
    void handover(JSONObject track) {
        cancelHandover();
        JSONObject plan = track.optJSONObject("plan");
        Deck from = live();
        if (plan == null || from == null) return;
        Handover next = new Handover();
        next.outgoingKey = key(from.player.getCurrentMediaItem());
        next.incomingKey = String.valueOf(track.optLong("key"));
        next.outgoingEndMs = plan.optLong("outgoingEndMs");
        next.fadeOutStartMs = Math.min(next.outgoingEndMs, plan.optLong("fadeOutStartMs", next.outgoingEndMs));
        next.incomingStartMs = plan.optLong("incomingStartMs");
        next.fadeInMs = plan.optLong("fadeInMs");
        next.overlapMs = Math.max(0, plan.optLong("overlapMs"));
        next.sweet = "SWEET".equals(plan.optString("mode"));
        Deck to = spare();
        to.clear();
        MediaItem item = item(track);
        MusicAudioRenderer.Track known = tracks.get(item.mediaId);
        if (known != null) to.processor.setGainDb(known.gainDb, known.limiter);
        to.player.setVolume(next.fadeInMs > 0 ? 0 : volume);
        to.player.setMediaItem(item, next.incomingStartMs);
        to.player.prepare();
        to.player.setPlayWhenReady(false);
        handover = next;
        Log.i(TAG, "handover " + (next.sweet ? "sweet" : "plain") + " at " + (next.outgoingEndMs - next.overlapMs) + " ms, overlap " + next.overlapMs);
        main.removeCallbacks(fadeStep);
        main.post(fadeStep);
    }

    /** Drops whatever is lined up after item `key`. */
    void cancelAfter(long key) {
        cancelHandover();
        Deck target = live();
        if (target == null) return;
        String id = String.valueOf(key);
        ExoPlayer player = target.player;
        for (int index = 0; index < player.getMediaItemCount(); index++) {
            if (id.equals(player.getMediaItemAt(index).mediaId)) {
                if (index + 1 < player.getMediaItemCount()) player.removeMediaItems(index + 1, player.getMediaItemCount());
                return;
            }
        }
    }

    void play() {
        Deck target = live();
        if (target == null) return;
        wanted = true;
        takeFocus();
        if (target.player.getPlaybackState() == Player.STATE_ENDED) target.player.seekToDefaultPosition();
        target.player.play();
        if (fadingOut != null) fadingOut.player.play();
        main.removeCallbacks(tick);
        main.post(tick);
    }

    void pause() {
        wanted = false;
        for (Deck each : decks) if (each != null) each.player.pause();
        send("paused", null);
    }

    void seek(long ms) {
        Deck target = live();
        if (target == null) return;
        cancelHandover();
        target.player.seekTo(target.player.getCurrentMediaItemIndex(), ms);
    }

    void setVolume(double value) {
        volume = (float) Math.max(0, Math.min(1, value));
        for (Deck each : decks) if (each != null && (handover == null || !handover.begun)) each.player.setVolume(volume);
    }

    void setEqualizer(JSONObject eq) {
        int count = eq.optJSONArray("bands") == null ? 0 : eq.optJSONArray("bands").length();
        double[] frequencies = new double[count];
        double[] qs = new double[count];
        double[] gains = new double[count];
        boolean any = eq.optDouble("preampDb", 0) != 0;
        for (int index = 0; index < count; index++) {
            JSONObject band = eq.optJSONArray("bands").optJSONObject(index);
            frequencies[index] = band.optDouble("frequency");
            qs[index] = band.optDouble("q", Math.sqrt(2));
            gains[index] = band.optDouble("gainDb");
            any |= gains[index] != 0;
        }
        dsp.frequencies = frequencies;
        dsp.qs = qs;
        dsp.gainsDb = gains;
        dsp.preampDb = eq.optDouble("preampDb", 0);
        dsp.equalizer = any;
        dsp.version++;
    }

    void setCeiling(double db) {
        dsp.ceilingDb = db;
        dsp.version++;
    }

    /** The playing track's leveling, from now. */
    void setLevel(long key, double gainDb, boolean limiter) {
        MusicAudioRenderer.Track track = tracks.get(String.valueOf(key));
        if (track != null) {
            track.gainDb = gainDb;
            track.limiter = limiter;
        }
        Deck target = live();
        if (target != null) target.processor.setGainDb(gainDb, limiter);
    }

    void stop() {
        cancelHandover();
        wanted = false;
        main.removeCallbacks(tick);
        for (Deck each : decks) if (each != null) each.clear();
        tracks.clear();
        dropFocus();
        session.show(null);
    }

    void nowPlaying(JSONObject state) {
        session.show(state);
    }

    /** Writes what the live deck outputs to `path` as WAV; null stops. For measuring joins on a debug build. */
    void capture(String path) {
        deck(live).processor.capture(path);
        deck(1 - live).processor.capture(path == null ? null : path.replace(".wav", "-b.wav"));
    }

    /** The activity is going. */
    void close() {
        stop();
        for (int index = 0; index < decks.length; index++) {
            if (decks[index] != null) decks[index].player.release();
            decks[index] = null;
        }
        session.release();
    }

    // ---- handing over ----------------------------------------------------------------------

    private void cancelHandover() {
        main.removeCallbacks(fadeStep);
        Handover was = handover;
        handover = null;
        if (fadingOut != null) {
            fadingOut.clear();
            fadingOut = null;
            send("fading", null, false);
        } else if (was != null && !was.begun && decks[1 - live] != null) {
            decks[1 - live].clear();
        }
        if (live() != null) live().player.setVolume(volume);
    }

    /** The live deck played its last item: a handover still waiting begins now, or the run is over. */
    private void ended() {
        if (handover != null && !handover.begun) {
            begin(handover);
            return;
        }
        send("ended", null);
    }

    private void begin(Handover next) {
        Deck from = live();
        Deck to = spare();
        next.begun = true;
        next.begunAt = android.os.SystemClock.elapsedRealtime();
        live = 1 - live;
        fadingOut = from;
        if (wanted) to.player.play();
        Log.i(TAG, "handover began at " + from.player.getCurrentPosition() + " ms of " + next.outgoingEndMs);
        send("advanced", next.incomingKey);
        if (next.sweet) send("fading", null, true);
    }

    private static float equalPower(boolean in, double t) {
        double x = Math.max(0, Math.min(1, t));
        return (float) (in ? Math.sin(x * Math.PI / 2) : Math.cos(x * Math.PI / 2));
    }

    /** Every 20 ms while a handover is pending or under way: begin it on time and move both curves. */
    private void fadeStep() {
        Handover next = handover;
        if (next == null) return;
        if (!next.begun) {
            Deck from = live();
            if (from == null) return;
            long position = from.player.getCurrentPosition();
            if (!next.outgoingKey.equals(key(from.player.getCurrentMediaItem()))) {
                // The outgoing track was skipped past: this plan is for nothing now.
                cancelHandover();
                return;
            }
            if (from.player.isPlaying() && next.fadeOutStartMs < next.outgoingEndMs && position >= next.fadeOutStartMs) {
                from.player.setVolume(volume * equalPower(false, (double) (position - next.fadeOutStartMs) / (next.outgoingEndMs - next.fadeOutStartMs)));
            }
            if (position >= next.outgoingEndMs - next.overlapMs) begin(next);
        } else {
            Deck to = live();
            Deck from = fadingOut;
            long into = to.player.getCurrentPosition() - next.incomingStartMs;
            if (next.fadeInMs > 0) to.player.setVolume(volume * equalPower(true, (double) into / next.fadeInMs));
            if (from != null) {
                long position = from.player.getCurrentPosition();
                if (next.fadeOutStartMs < next.outgoingEndMs) {
                    from.player.setVolume(volume * equalPower(false, (double) (position - next.fadeOutStartMs) / (next.outgoingEndMs - next.fadeOutStartMs)));
                }
                if (position >= next.outgoingEndMs || from.player.getPlaybackState() == Player.STATE_ENDED) {
                    Log.i(TAG, "outgoing stopped at " + position + " ms of " + next.outgoingEndMs + ", incoming " + into + " ms in");
                    from.clear();
                    fadingOut = null;
                    if (next.sweet) send("fading", null, false);
                }
            }
            if (fadingOut == null && (next.fadeInMs <= 0 || into >= next.fadeInMs)) {
                Log.i(TAG, "handover done, incoming " + into + " ms in");
                to.player.setVolume(volume);
                handover = null;
                return;
            }
        }
        main.postDelayed(fadeStep, FADE_STEP_MS);
    }

    // ---- telling the page ------------------------------------------------------------------

    private void tick() {
        Deck target = live();
        if (target == null) return;
        ExoPlayer player = target.player;
        if (player.getMediaItemCount() > 0) {
            long duration = player.getDuration();
            try {
                page.send(new JSONObject()
                        .put("type", "time")
                        .put("key", Long.parseLong(key(player.getCurrentMediaItem())))
                        .put("position", player.getCurrentPosition())
                        .put("duration", duration == C.TIME_UNSET ? 0 : duration)
                        .toString());
            } catch (JSONException | NumberFormatException skipped) {
                // Nothing to say until an item is current.
            }
        }
        if (player.isPlaying() || handover != null) main.postDelayed(tick, TICK_MS);
    }

    private void send(String type, String key) {
        try {
            JSONObject message = new JSONObject().put("type", type);
            if (key != null) message.put("key", Long.parseLong(key));
            page.send(message.toString());
        } catch (JSONException | NumberFormatException impossible) {
            Log.e(TAG, "message", impossible);
        }
        if ("playing".equals(type)) {
            main.removeCallbacks(tick);
            main.post(tick);
        }
    }

    private void send(String type, String key, boolean on) {
        try {
            page.send(new JSONObject().put("type", type).put("on", on).toString());
        } catch (JSONException impossible) {
            Log.e(TAG, "message", impossible);
        }
    }

    private void command(String action, long positionMs) {
        try {
            page.send(new JSONObject().put("type", "command").put("action", action).put("position", positionMs).toString());
        } catch (JSONException impossible) {
            Log.e(TAG, "command", impossible);
        }
    }

    // ---- audio focus: the two decks share one claim -----------------------------------------

    private final AudioManager.OnAudioFocusChangeListener focus = (change) -> {
        if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) pause();
    };

    private void takeFocus() {
        AudioManager audio = context.getSystemService(AudioManager.class);
        if (audio == null) return;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            if (focusRequest == null) {
                focusRequest = new AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
                        .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
                        .setOnAudioFocusChangeListener(focus, main)
                        .build();
            }
            audio.requestAudioFocus(focusRequest);
        } else {
            audio.requestAudioFocus(focus, AudioManager.STREAM_MUSIC, AudioManager.AUDIOFOCUS_GAIN);
        }
    }

    private void dropFocus() {
        AudioManager audio = context.getSystemService(AudioManager.class);
        if (audio == null) return;
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            if (focusRequest != null) audio.abandonAudioFocusRequest(focusRequest);
        } else {
            audio.abandonAudioFocus(focus);
        }
    }
}
