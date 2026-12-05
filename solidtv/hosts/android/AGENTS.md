# Android host

`hosts/android/` is the `android` target's shell: one `MainActivity` hosting a `WebView`, in Java so there's no Kotlin plugin to keep in step.

- **`WebViewAssetLoader` serves the app on `http://appassets.androidplatform.net`**, a real origin, so module scripts load. It's `http`, not the usual `https`: an https page's `<video>` is upgraded to https whatever the mixed content mode says, so a plain-HTTP home server fails with "Format error" while `fetch` and images work. The page isn't a secure context as a result; nothing needs one.
- **`dispatchKeyEvent` re-dispatches Back and media keys into the page**, which a WebView otherwise keeps. From `targetSdk` 36 Back never reaches it and would leave the app, hence the `OnBackInvokedCallback`. The manifest's `enableOnBackInvokedCallback` routes Back to that callback on Android 13 to 15 as well, where `dispatchKeyEvent` would otherwise swallow it.
- `getDefaultVideoPoster` returns a blank bitmap, or the WebView draws a grey play button over every `<video>`.
- `window.NoFlexHost` is `exit`, `keepAwake`, `deviceName`, `awaitSetUp` and `setUpReply`. A `<video>` in a WebView doesn't hold off the screensaver, so `keepAwake` does; `deviceName` tells Fire TV, Google TV and Android TV apart.
- Performance is the system WebView's. GeckoView is the documented fallback for boxes whose WebView can't cope.
- The debug APK enables WebView debugging: `adb forward tcp:9222 localabstract:webview_devtools_remote_<pid>`, then `chrome://inspect`. On a phone AVD, set `immersive_mode_confirmations` to `confirmed`, or a dialog eats the first keys.
- It builds with the flake's `gradle` from the `flutter-android` shell, not a wrapper: keep the AGP version in `settings.gradle.kts` one that Gradle supports. That shell has no `just`, so run `nix develop .#flutter-android --command scripts/tasks/tv.sh package android`.
- `SetUpListener` is the phone set-up's network end: `POST /setup` on a port the system picks, announced through `NsdManager` while the page asks (`awaitSetUp`) and the activity is resumed. It holds each request, one at a time, until the page answers through `setUpReply`, for at most 40 s.
- The launcher icon is adaptive (`mipmap-anydpi-v26`): the glyph over the mark's lime, as Google TV crops icons to a circle and fills around a plain PNG in white. `scripts/build-icons.mjs` draws the foreground.
