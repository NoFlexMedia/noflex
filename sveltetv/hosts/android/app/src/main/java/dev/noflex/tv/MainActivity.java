// SPDX-License-Identifier: AGPL-3.0-only
//
// One full-screen WebView over a SurfaceView: the app is in assets, drawn by its own
// renderer, and its video plays on the surface through NativePlayer, showing through
// the transparent canvas. This hands the page the keys a WebView keeps to itself, and
// what a page can't do for itself.

package dev.noflex.tv;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.drawable.ColorDrawable;
import android.graphics.drawable.Drawable;
import android.graphics.drawable.LayerDrawable;
import android.os.Build;
import android.os.Bundle;
import android.speech.RecognizerIntent;
import android.text.format.DateFormat;
import android.util.DisplayMetrics;
import android.util.Log;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowManager;
import android.webkit.JavascriptInterface;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.window.OnBackInvokedDispatcher;
import androidx.webkit.WebViewAssetLoader;
import java.util.ArrayList;
import org.json.JSONException;
import org.json.JSONObject;

public class MainActivity extends Activity {
    // The page's own background, which it draws until it has.
    private static final int PAGE = Color.parseColor("#07080b");
    private WebView webView;
    private NativePlayer player;
    private MusicPlayer music;
    private SetUpListener setUp;
    // The page asks to be found while it waits to be set up; the TV is only found while in front.
    private String setUpClient;
    private boolean resumed;
    private boolean videoShown;
    private FrameLayout root;
    private Dictation dictation;
    // The prompt of a dictation waiting on the microphone permission.
    private String dictationPrompt;
    // The page has a text field in front, so the remote's search and voice keys dictate into it.
    private volatile boolean voiceKeys;
    private static final int LISTEN = 1;
    private static final int MICROPHONE = 2;

    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        hideSystemBars();

        // A real origin rather than file://, so module scripts load and storage persists. Plain
        // http, because an https page's <video> is auto-upgraded to https whatever the mixed
        // content mode says, which a home server on plain HTTP answers with nothing.
        WebViewAssetLoader assets = new WebViewAssetLoader.Builder()
                .setHttpAllowed(true)
                .addPathHandler("/assets/", new WebViewAssetLoader.AssetsPathHandler(this))
                .build();

        // chrome://inspect, on the debug APK.
        WebView.setWebContentsDebuggingEnabled((getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0);
        webView = new WebView(this);
        // Clear until the page paints, so the launch window's mark shows through.
        webView.setBackgroundColor(Color.TRANSPARENT);
        webView.setFocusable(true);
        webView.setFocusableInTouchMode(true);
        WebSettings settings = webView.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setMediaPlaybackRequiresUserGesture(false);
        webView.addJavascriptInterface(new Host(), "NoFlexHost");
        setUp = new SetUpListener(this, (id, body) -> runOnUiThread(() ->
                webView.evaluateJavascript("window.noflexSetUp&&window.noflexSetUp(" + id + "," + JSONObject.quote(body) + ")", null)));
        webView.setWebViewClient(new WebViewClient() {
            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
                return assets.shouldInterceptRequest(request.getUrl());
            }

            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                return false;
            }

            // The page draws its own splash from here. A TV GPU pays for every full-screen
            // layer of every frame, and the launch splash stayed under the page.
            @Override
            public void onPageCommitVisible(WebView view, String url) {
                getWindow().setBackgroundDrawable(null);
                if (!videoShown) root.setBackground(null);
            }
        });
        // Otherwise a WebView draws its grey play button over any <video> without a poster.
        webView.setWebChromeClient(new WebChromeClient() {
            @Override
            public Bitmap getDefaultVideoPoster() {
                return Bitmap.createBitmap(1, 1, Bitmap.Config.ARGB_8888);
            }
        });
        // The splash until the page paints; black around a playing picture that doesn't fill the screen.
        root = new FrameLayout(this);
        root.setBackground(splash());
        SurfaceView surface = new SurfaceView(this);
        surface.setFocusable(false);
        surface.setVisibility(View.GONE);
        root.addView(surface, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        root.addView(webView, new FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT));
        player = new NativePlayer(this, surface, new NativePlayer.Page() {
            @Override
            public void send(String json) {
                webView.evaluateJavascript("window.noflexPlayer&&window.noflexPlayer(" + json + ")", null);
            }

            @Override
            public void showVideo(boolean shown) {
                videoShown = shown;
                // Black only around a picture: the page paints its own background otherwise.
                if (shown) root.setBackgroundColor(Color.BLACK);
                else root.setBackground(null);
            }
        });
        music = new MusicPlayer(this, json -> webView.evaluateJavascript("window.noflexMusic&&window.noflexMusic(" + json + ")", null));
        dictation = new Dictation(this, this::dictated);
        setContentView(root);
        webView.requestFocus();
        // Predictive back: from targetSdk 36 the key never reaches dispatchKeyEvent, and the
        // system would leave the app instead. Measured on an Android 16 emulator.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, () -> {
                sendKey("keydown", "GoBack");
                sendKey("keyup", "GoBack");
            });
        }
        webView.loadUrl("http://appassets.androidplatform.net/assets/index.html");
    }

    /**
     * The launch window's splash, with the mark at the exact size the page's splash
     * (styles.css) and then the scene draw it: 128 of the 2133 × 1200 design, fitted to
     * the panel. The theme's drawable can only assume a 960 dp wide screen.
     */
    private Drawable splash() {
        DisplayMetrics metrics = getResources().getDisplayMetrics();
        int size = Math.round(128 * Math.min(metrics.widthPixels / 2133f, metrics.heightPixels / 1200f));
        LayerDrawable splash = new LayerDrawable(new Drawable[] {new ColorDrawable(PAGE), getDrawable(R.drawable.splash_mark)});
        splash.setLayerGravity(1, Gravity.CENTER);
        splash.setLayerSize(1, size, size);
        return splash;
    }

    private void hideSystemBars() {
        getWindow().getDecorView().setSystemUiVisibility(
                View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                        | View.SYSTEM_UI_FLAG_FULLSCREEN
                        | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                        | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                        | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN);
    }

    // A WebView acts on Back and the media keys itself rather than passing them to the
    // page, so they're delivered as what the page's key map reads, as are the menu keys.
    private static String pageKey(int keyCode) {
        switch (keyCode) {
            case KeyEvent.KEYCODE_BACK: return "GoBack";
            case KeyEvent.KEYCODE_MEDIA_PLAY: return "MediaPlay";
            case KeyEvent.KEYCODE_MEDIA_PAUSE: return "MediaPause";
            case KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE: return "MediaPlayPause";
            case KeyEvent.KEYCODE_MEDIA_STOP: return "MediaStop";
            case KeyEvent.KEYCODE_MEDIA_FAST_FORWARD: return "MediaFastForward";
            case KeyEvent.KEYCODE_MEDIA_REWIND: return "MediaRewind";
            case KeyEvent.KEYCODE_MEDIA_NEXT: return "MediaTrackNext";
            case KeyEvent.KEYCODE_MEDIA_PREVIOUS: return "MediaTrackPrevious";
            // Fire TV's menu key and a remote's info key open a card's menu.
            case KeyEvent.KEYCODE_MENU: return "ContextMenu";
            case KeyEvent.KEYCODE_INFO: return "Info";
            // A remote's search or microphone key, while a text field is in front (see voiceKeys).
            case KeyEvent.KEYCODE_SEARCH:
            case KeyEvent.KEYCODE_VOICE_ASSIST: return "BrowserSearch";
            default: return null;
        }
    }

    private void sendKey(String type, String key) {
        webView.evaluateJavascript("document.dispatchEvent(new KeyboardEvent('" + type + "',{key:'" + key + "',bubbles:true}))", null);
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        String key = pageKey(event.getKeyCode());
        if (key == null) return super.dispatchKeyEvent(event);
        // Elsewhere the system keeps them: Google TV's search key opens its own search.
        if (key.equals("BrowserSearch") && !voiceKeys) return super.dispatchKeyEvent(event);
        // The callback in onCreate has this one.
        if (event.getKeyCode() == KeyEvent.KEYCODE_BACK && Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) return true;
        sendKey(event.getAction() == KeyEvent.ACTION_DOWN ? "keydown" : "keyup", key);
        return true;
    }

    // Google TV offers two recognizers, so an open intent asks which. Google's speech app
    // answers with what it heard; Google TV 14's Katniss (7.55) hears it and never returns.
    private static final String GOOGLE_SPEECH = "com.google.android.tts";
    private static final String TV_VOICE_SEARCH = "com.google.android.katniss";

    private Intent listenIntent(String prompt) {
        Intent intent = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_WEB_SEARCH)
                .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
                .putExtra(RecognizerIntent.EXTRA_PROMPT, prompt);
        boolean hasTvVoiceSearch = false;
        for (ResolveInfo found : getPackageManager().queryIntentActivities(intent, 0)) {
            String packageName = found.activityInfo.packageName;
            if (GOOGLE_SPEECH.equals(packageName)) return intent.setPackage(GOOGLE_SPEECH);
            if (TV_VOICE_SEARCH.equals(packageName)) hasTvVoiceSearch = true;
        }
        return hasTvVoiceSearch ? intent.setPackage(TV_VOICE_SEARCH) : intent;
    }

    /**
     * Dictate in the app, streaming words and level, when the box has a recognizer the
     * app may run and the viewer lets it hear the microphone. Otherwise the system's
     * voice screen, which needs no permission, answers with the whole phrase at once.
     */
    private void dictate(String prompt) {
        if (!dictation.available()) {
            dictateOverlay(prompt);
        } else if (checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED) {
            dictation.start(prompt);
        } else {
            dictationPrompt = prompt;
            requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, MICROPHONE);
        }
    }

    private void dictateOverlay(String prompt) {
        try {
            startActivityForResult(listenIntent(prompt), LISTEN);
        } catch (ActivityNotFoundException | SecurityException none) {
            dictated("{\"type\":\"end\",\"error\":\"This TV has no voice input.\"}");
        }
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        if (requestCode != MICROPHONE || dictationPrompt == null) return;
        String prompt = dictationPrompt;
        dictationPrompt = null;
        // Refused, the system's voice screen still listens, through its own microphone.
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) dictation.start(prompt);
        else dictateOverlay(prompt);
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if (requestCode != LISTEN) return;
        ArrayList<String> results = resultCode == RESULT_OK && data != null
                ? data.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS) : null;
        String text = results == null || results.isEmpty() ? null : results.get(0);
        if (text != null && !text.isEmpty()) dictated("{\"type\":\"text\",\"final\":true,\"text\":" + JSONObject.quote(text) + "}");
        dictated("{\"type\":\"end\",\"error\":null}");
    }

    private void dictated(String json) {
        webView.evaluateJavascript("window.noflexDictation&&window.noflexDictation(" + json + ")", null);
    }

    @Override
    protected void onPause() {
        super.onPause();
        webView.onPause();
        resumed = false;
        updateSetUp();
    }

    @Override
    protected void onResume() {
        super.onResume();
        webView.onResume();
        hideSystemBars();
        resumed = true;
        updateSetUp();
    }

    @Override
    protected void onStop() {
        super.onStop();
        dictation.cancel();
        player.stopped();
    }

    @Override
    protected void onDestroy() {
        setUp.stop();
        dictation.destroy();
        player.close();
        music.close();
        super.onDestroy();
    }

    private void updateSetUp() {
        if (setUpClient != null && resumed) setUp.start(setUpClient, deviceName());
        else setUp.stop();
    }

    /** One APK runs on all of these, and a WebView's user agent can't tell them apart. */
    private String deviceName() {
        PackageManager packages = getPackageManager();
        String family = "Android TV";
        if (packages.hasSystemFeature("amazon.hardware.fire_tv")) {
            family = "Fire TV";
        } else {
            try {
                packages.getPackageInfo("com.google.android.apps.tv.launcherx", 0);
                family = "Google TV";
            } catch (PackageManager.NameNotFoundException notGoogleTv) {
                // Android TV's own launcher, or a vendor's.
            }
        }
        return family + " (" + Build.MODEL + ")";
    }

    /** What the page reaches as `window.NoFlexHost`; see src/lib/host.ts. */
    private final class Host {
        @JavascriptInterface
        public String deviceName() {
            return MainActivity.this.deviceName();
        }

        @JavascriptInterface
        public void exit() {
            runOnUiThread(MainActivity.this::finish);
        }

        /** The system's 24-hour setting, which the WebView's locale doesn't carry. */
        @JavascriptInterface
        public boolean uses24HourClock() {
            return DateFormat.is24HourFormat(MainActivity.this);
        }

        /** Be found by the viewer's phone, as `client`, until called with null. */
        @JavascriptInterface
        public void awaitSetUp(String client) {
            runOnUiThread(() -> {
                setUpClient = client;
                updateSetUp();
            });
        }

        @JavascriptInterface
        public void setUpReply(int id, String json) {
            setUp.answer(id, json);
        }

        /** Whether the box has voice input: Google TV and Android TV do, Fire TV doesn't. */
        @JavascriptInterface
        public boolean canDictate() {
            return dictation.available() || listenIntent("").resolveActivity(getPackageManager()) != null;
        }

        /** Whether words arrive as they're heard, rather than as one phrase from the system's voice screen. */
        @JavascriptInterface
        public boolean dictatesLive() {
            return dictation.available();
        }

        /** Listen for one phrase, answered through `window.noflexDictation`; see Dictation. */
        @JavascriptInterface
        public void dictate(String prompt) {
            runOnUiThread(() -> MainActivity.this.dictate(prompt));
        }

        /** Stop listening, keeping what was heard. */
        @JavascriptInterface
        public void dictateStop() {
            runOnUiThread(dictation::stop);
        }

        /** Stop listening and drop it. */
        @JavascriptInterface
        public void dictateCancel() {
            runOnUiThread(dictation::cancel);
        }

        /** Whether the remote's search and voice keys come to the page, for a text field in front. */
        @JavascriptInterface
        public void takeVoiceKeys(boolean take) {
            voiceKeys = take;
        }

        /** What this box decodes and shows, for src/lib/player/android.ts; null if it couldn't say. */
        @JavascriptInterface
        public String capabilities() {
            try {
                String facts = Capabilities.facts(MainActivity.this);
                Log.i("NoFlexCapabilities", facts);
                return facts;
            } catch (JSONException | RuntimeException failed) {
                Log.w("NoFlexCapabilities", "couldn't list decoders", failed);
                return null;
            }
        }

        // The native player (NativePlayer), driven by src/lib/player/exoplayer.ts.
        @JavascriptInterface
        public void playerLoad(String source) {
            runOnUiThread(() -> {
                try {
                    player.load(new JSONObject(source));
                } catch (JSONException malformed) {
                    Log.w("NoFlexPlayer", "bad source", malformed);
                }
            });
        }

        @JavascriptInterface
        public void playerPlay() {
            runOnUiThread(player::play);
        }

        @JavascriptInterface
        public void playerPause() {
            runOnUiThread(player::pause);
        }

        @JavascriptInterface
        public void playerSeek(double seconds) {
            runOnUiThread(() -> player.seek(seconds));
        }

        @JavascriptInterface
        public void playerSetRate(double rate) {
            runOnUiThread(() -> player.setRate(rate));
        }

        @JavascriptInterface
        public void playerSetAudioTrack(int track) {
            runOnUiThread(() -> player.setAudioTrack(track));
        }

        /** Answers at once, so it reads only what the player keeps for any thread. */
        @JavascriptInterface
        public boolean playerSetDialogueBoost(boolean on) {
            return player.setDialogueBoost(on);
        }

        @JavascriptInterface
        public void playerDestroy(int id) {
            runOnUiThread(() -> player.destroy(id));
        }

        // Music's decks (MusicPlayer), driven by src/lib/music/exoDecks.ts.
        @JavascriptInterface
        public void musicStart(String track) {
            runOnUiThread(() -> {
                try {
                    music.start(new JSONObject(track));
                } catch (JSONException malformed) {
                    Log.w("NoFlexMusic", "bad track", malformed);
                }
            });
        }

        /** Whether the track joined the run; answered at once, as the page waits on it. */
        @JavascriptInterface
        public boolean musicAppend(String track) {
            try {
                JSONObject parsed = new JSONObject(track);
                java.util.concurrent.FutureTask<Boolean> task = new java.util.concurrent.FutureTask<>(() -> music.append(parsed));
                runOnUiThread(task);
                return task.get(2, java.util.concurrent.TimeUnit.SECONDS);
            } catch (Exception failed) {
                Log.w("NoFlexMusic", "append failed", failed);
                return false;
            }
        }

        @JavascriptInterface
        public void musicHandover(String track) {
            runOnUiThread(() -> {
                try {
                    music.handover(new JSONObject(track));
                } catch (JSONException malformed) {
                    Log.w("NoFlexMusic", "bad handover", malformed);
                }
            });
        }

        @JavascriptInterface
        public void musicCancelAfter(long key) {
            runOnUiThread(() -> music.cancelAfter(key));
        }

        @JavascriptInterface
        public void musicPlay() {
            runOnUiThread(music::play);
        }

        @JavascriptInterface
        public void musicPause() {
            runOnUiThread(music::pause);
        }

        @JavascriptInterface
        public void musicSeek(long ms) {
            runOnUiThread(() -> music.seek(ms));
        }

        @JavascriptInterface
        public void musicVolume(double volume) {
            runOnUiThread(() -> music.setVolume(volume));
        }

        @JavascriptInterface
        public void musicEqualizer(String eq) {
            runOnUiThread(() -> {
                try {
                    music.setEqualizer(new JSONObject(eq));
                } catch (JSONException malformed) {
                    Log.w("NoFlexMusic", "bad equalizer", malformed);
                }
            });
        }

        @JavascriptInterface
        public void musicLimiterCeiling(double db) {
            runOnUiThread(() -> music.setCeiling(db));
        }

        @JavascriptInterface
        public void musicLevel(long key, double gainDb, boolean limiter) {
            runOnUiThread(() -> music.setLevel(key, gainDb, limiter));
        }

        @JavascriptInterface
        public void musicStop() {
            runOnUiThread(music::stop);
        }

        @JavascriptInterface
        public void musicNowPlaying(String state) {
            runOnUiThread(() -> {
                try {
                    music.nowPlaying(state == null ? null : new JSONObject(state));
                } catch (JSONException malformed) {
                    Log.w("NoFlexMusic", "bad now playing", malformed);
                }
            });
        }

        /** Writes what music plays to a WAV file in the app's files, for measuring joins; debug builds only. */
        @JavascriptInterface
        public void musicCapture(String name) {
            if ((getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) == 0) return;
            java.io.File dir = getExternalFilesDir(null);
            runOnUiThread(() -> music.capture(name == null || dir == null ? null : new java.io.File(dir, name).getPath()));
        }

        /** Neither engine holds off the screensaver while playing, so the page asks. */
        @JavascriptInterface
        public void keepAwake(boolean on) {
            runOnUiThread(() -> {
                if (on) getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
                else getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
            });
        }
    }
}
