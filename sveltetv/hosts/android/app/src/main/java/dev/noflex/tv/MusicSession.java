// SPDX-License-Identifier: AGPL-3.0-only
//
// The system's view of the music: a Media3 MediaSession, so the remote's media
// keys reach the queue while another app is in front, and Google TV's now
// playing shows the track. The session's player is a stand-in: what plays,
// and where, is the page's (it hands over `show`), and every command the
// system sends goes back to the page, which steers the decks and the queue.
// `MusicService` hosts the session from the first track until the music
// stops, which keeps the app running in the background while it plays.

package dev.noflex.tv;

import android.content.Context;
import android.net.Uri;
import android.os.Looper;
import androidx.annotation.OptIn;
import androidx.media3.common.MediaItem;
import androidx.media3.common.MediaMetadata;
import androidx.media3.common.Player;
import androidx.media3.common.SimpleBasePlayer;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.session.MediaSession;
import com.google.common.collect.ImmutableList;
import com.google.common.util.concurrent.Futures;
import com.google.common.util.concurrent.ListenableFuture;
import org.json.JSONObject;

@OptIn(markerClass = UnstableApi.class)
final class MusicSession {
    interface Commands {
        /** `play`, `pause`, `next`, `previous`, `stop` or `seek` (to `positionMs`). */
        void send(String action, long positionMs);
    }

    private final Context context;
    private final Commands commands;
    private final Facade facade;
    private MediaSession session;

    MusicSession(Context context, Commands commands) {
        this.context = context;
        this.commands = commands;
        this.facade = new Facade();
    }

    /** What's playing, from the page; null when nothing is. */
    void show(JSONObject state) {
        facade.state = state;
        facade.invalidate();
        if (state != null && session == null) {
            session = new MediaSession.Builder(context, facade).setId("music").build();
            MusicService.hold(context, session);
        }
        if (state == null && session != null) {
            MusicService.letGo(context);
            session.release();
            session = null;
        }
    }

    void release() {
        show(null);
        facade.release();
    }

    private final class Facade extends SimpleBasePlayer {
        JSONObject state;

        Facade() {
            super(Looper.getMainLooper());
        }

        void invalidate() {
            invalidateState();
        }

        @Override
        protected State getState() {
            JSONObject now = state;
            if (now == null) return new State.Builder().setPlaybackState(Player.STATE_IDLE).build();
            Player.Commands.Builder available = new Player.Commands.Builder().addAll(
                    Player.COMMAND_PLAY_PAUSE, Player.COMMAND_STOP, Player.COMMAND_SEEK_IN_CURRENT_MEDIA_ITEM,
                    Player.COMMAND_GET_CURRENT_MEDIA_ITEM, Player.COMMAND_GET_METADATA, Player.COMMAND_GET_TIMELINE,
                    Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM);
            if (now.optBoolean("hasNext")) available.addAll(Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM);
            MediaMetadata.Builder metadata = new MediaMetadata.Builder()
                    .setTitle(now.optString("title"))
                    .setArtist(now.optString("artist"))
                    .setAlbumTitle(now.optString("album"))
                    .setMediaType(MediaMetadata.MEDIA_TYPE_MUSIC);
            String art = now.isNull("art") ? null : now.optString("art", null);
            if (art != null) metadata.setArtworkUri(Uri.parse(art));
            long durationMs = now.optLong("durationMs");
            MediaItemData item = new MediaItemData.Builder("current")
                    .setMediaItem(new MediaItem.Builder().setMediaId("current").build())
                    .setMediaMetadata(metadata.build())
                    .setDurationUs(durationMs > 0 ? durationMs * 1000 : androidx.media3.common.C.TIME_UNSET)
                    .setIsSeekable(true)
                    .build();
            boolean playing = now.optBoolean("playing");
            return new State.Builder()
                    .setAvailableCommands(available.build())
                    .setPlaylist(ImmutableList.of(item))
                    .setCurrentMediaItemIndex(0)
                    .setPlaybackState(Player.STATE_READY)
                    .setPlayWhenReady(playing, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
                    .setContentPositionMs(PositionSupplier.getExtrapolating(now.optLong("positionMs"), playing ? 1f : 0f))
                    .build();
        }

        @Override
        protected ListenableFuture<?> handleSetPlayWhenReady(boolean playWhenReady) {
            commands.send(playWhenReady ? "play" : "pause", 0);
            return Futures.immediateVoidFuture();
        }

        @Override
        protected ListenableFuture<?> handleStop() {
            commands.send("stop", 0);
            return Futures.immediateVoidFuture();
        }

        @Override
        protected ListenableFuture<?> handleSeek(int index, long positionMs, int command) {
            if (command == Player.COMMAND_SEEK_TO_NEXT || command == Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM) commands.send("next", 0);
            else if (command == Player.COMMAND_SEEK_TO_PREVIOUS || command == Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM) commands.send("previous", 0);
            else commands.send("seek", Math.max(0, positionMs));
            return Futures.immediateVoidFuture();
        }
    }
}
