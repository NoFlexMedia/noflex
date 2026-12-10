// SPDX-License-Identifier: AGPL-3.0-only
//
// Holds the app up while music plays: leaving NoFlex for the home screen
// stops the activity, and a stopped app's process is the first the system
// ends. Media3 puts this service in the foreground, with the session's
// notification, while the session's player plays, and lets go of it when
// paused. The decks, and the page steering them, stay the activity's; the
// service only hosts `MusicSession`'s session, from its first track until the
// music stops (`hold`, `letGo`). Video never starts it.

package dev.noflex.tv;

import android.content.Context;
import android.content.Intent;
import android.util.Log;
import androidx.annotation.Nullable;
import androidx.annotation.OptIn;
import androidx.media3.common.util.UnstableApi;
import androidx.media3.session.MediaSession;
import androidx.media3.session.MediaSessionService;

@OptIn(markerClass = UnstableApi.class)
public final class MusicService extends MediaSessionService {
    private static final String TAG = "NoFlexMusic";

    /** The session music plays under; touched on the main thread only. */
    private static MediaSession held;

    /** Starts the service for `session`, which it keeps until `letGo`. */
    static void hold(Context context, MediaSession session) {
        held = session;
        try {
            context.startService(new Intent(context, MusicService.class));
        } catch (IllegalStateException backgrounded) {
            // Music started from another device while the app was in the background: the
            // system refuses a service then, and the music plays on as it did without one.
            Log.w(TAG, "music plays without its service", backgrounded);
        }
    }

    /** The music stopped: the session is gone, and so is the service. */
    static void letGo(Context context) {
        held = null;
        context.stopService(new Intent(context, MusicService.class));
    }

    @Override
    public int onStartCommand(@Nullable Intent intent, int flags, int startId) {
        MediaSession session = held;
        if (session != null && !isSessionAdded(session)) addSession(session);
        return super.onStartCommand(intent, flags, startId);
    }

    @Nullable
    @Override
    public MediaSession onGetSession(MediaSession.ControllerInfo controller) {
        return held;
    }

    @Override
    public void onTaskRemoved(@Nullable Intent rootIntent) {
        // Without the activity no page steers the queue: nothing would play past this track.
        stopSelf();
    }
}
