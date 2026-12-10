// SPDX-License-Identifier: AGPL-3.0-only
//
// Dictation into the page's text fields through the system's speech recognizer,
// in the app rather than over it: the words so far arrive as they're heard, and
// the voice's level moves the page's microphone. The page asks through
// `NoFlexHost.dictate` and hears back through `window.noflexDictation`; see
// src/lib/speech.svelte.ts.

package dev.noflex.tv;

import android.content.Context;
import android.content.Intent;
import android.os.Bundle;
import android.os.SystemClock;
import android.speech.RecognitionListener;
import android.speech.RecognizerIntent;
import android.speech.SpeechRecognizer;
import android.util.Log;
import java.util.ArrayList;
import org.json.JSONException;
import org.json.JSONObject;

final class Dictation implements RecognitionListener {
    interface Page {
        void send(String json);
    }

    // onRmsChanged fires at the recognizer's frame rate; the page eases between levels anyway.
    private static final long LEVEL_EVERY_MS = 60;

    private final Context context;
    private final Page page;
    private SpeechRecognizer recognizer;
    private boolean listening;
    private String heard = "";
    private long levelAt;

    Dictation(Context context, Page page) {
        this.context = context;
        this.page = page;
    }

    /** Whether the box has a recognizer the app can run itself, rather than only the system's voice screen. */
    boolean available() {
        return SpeechRecognizer.isRecognitionAvailable(context);
    }

    boolean listening() {
        return listening;
    }

    void start(String prompt) {
        cancelQuietly();
        try {
            if (recognizer == null) {
                recognizer = SpeechRecognizer.createSpeechRecognizer(context);
                recognizer.setRecognitionListener(this);
            }
            Intent intent = new Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH)
                    .putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                    .putExtra(RecognizerIntent.EXTRA_PARTIAL_RESULTS, true)
                    .putExtra(RecognizerIntent.EXTRA_MAX_RESULTS, 1)
                    .putExtra(RecognizerIntent.EXTRA_PROMPT, prompt)
                    .putExtra(RecognizerIntent.EXTRA_CALLING_PACKAGE, context.getPackageName());
            heard = "";
            listening = true;
            recognizer.startListening(intent);
        } catch (RuntimeException failed) {
            Log.w("NoFlexDictation", "couldn't start", failed);
            finish("Voice input couldn’t start.");
        }
    }

    /** Stop listening; what was heard so far still arrives as the phrase. */
    void stop() {
        if (listening && recognizer != null) recognizer.stopListening();
    }

    /** Stop and drop it: Back while listening. */
    void cancel() {
        if (!listening) return;
        cancelQuietly();
        finish(null);
    }

    void destroy() {
        cancelQuietly();
        if (recognizer != null) recognizer.destroy();
        recognizer = null;
    }

    private void cancelQuietly() {
        if (listening && recognizer != null) recognizer.cancel();
        listening = false;
    }

    private void send(JSONObject event) {
        page.send(event.toString());
    }

    private void text(String text, boolean done) {
        try {
            send(new JSONObject().put("type", "text").put("text", text).put("final", done));
        } catch (JSONException impossible) {
            throw new IllegalStateException(impossible);
        }
    }

    private void finish(String error) {
        listening = false;
        try {
            send(new JSONObject().put("type", "end").put("error", error == null ? JSONObject.NULL : error));
        } catch (JSONException impossible) {
            throw new IllegalStateException(impossible);
        }
    }

    private static String first(Bundle results) {
        ArrayList<String> found = results == null ? null : results.getStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION);
        return found == null || found.isEmpty() || found.get(0) == null ? "" : found.get(0);
    }

    @Override
    public void onReadyForSpeech(Bundle params) {
        try {
            send(new JSONObject().put("type", "ready"));
        } catch (JSONException impossible) {
            throw new IllegalStateException(impossible);
        }
    }

    @Override
    public void onBeginningOfSpeech() {}

    @Override
    public void onRmsChanged(float rmsdB) {
        long now = SystemClock.uptimeMillis();
        if (!listening || now - levelAt < LEVEL_EVERY_MS) return;
        levelAt = now;
        // Google's recognizer reports about −2 dB in a quiet room and 10 dB for a raised voice.
        double level = Math.max(0, Math.min(1, (rmsdB + 2) / 12));
        try {
            send(new JSONObject().put("type", "level").put("level", Math.round(level * 100) / 100.0));
        } catch (JSONException impossible) {
            throw new IllegalStateException(impossible);
        }
    }

    @Override
    public void onBufferReceived(byte[] buffer) {}

    @Override
    public void onEndOfSpeech() {}

    @Override
    public void onError(int error) {
        if (!listening) return;
        switch (error) {
            // Silence, and a stop with nothing said, aren't failures.
            case SpeechRecognizer.ERROR_NO_MATCH:
            case SpeechRecognizer.ERROR_SPEECH_TIMEOUT:
                if (!heard.isEmpty()) text(heard, true);
                finish(null);
                break;
            case SpeechRecognizer.ERROR_INSUFFICIENT_PERMISSIONS:
                finish("The microphone is off for NoFlex. Turn it on in the TV’s app settings.");
                break;
            case SpeechRecognizer.ERROR_NETWORK:
            case SpeechRecognizer.ERROR_NETWORK_TIMEOUT:
            case SpeechRecognizer.ERROR_SERVER:
                finish("Voice input needs the TV to be online.");
                break;
            case SpeechRecognizer.ERROR_AUDIO:
                finish("The TV couldn’t hear the microphone.");
                break;
            case SpeechRecognizer.ERROR_RECOGNIZER_BUSY:
                finish("Voice input is busy. Try again in a moment.");
                break;
            default:
                finish("Voice input stopped.");
                break;
        }
    }

    @Override
    public void onResults(Bundle results) {
        if (!listening) return;
        String found = first(results);
        if (found.isEmpty()) found = heard;
        if (!found.isEmpty()) text(found, true);
        finish(null);
    }

    @Override
    public void onPartialResults(Bundle partial) {
        if (!listening) return;
        String found = first(partial);
        if (found.isEmpty() || found.equals(heard)) return;
        heard = found;
        text(found, false);
    }

    @Override
    public void onEvent(int eventType, Bundle params) {}
}
