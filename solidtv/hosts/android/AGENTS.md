# Android host

`hosts/android/` is the `android` target's shell: one `MainActivity` hosting a `WebView`, in Java so there's no Kotlin plugin to keep in step. The page reaches it as `window.NoFlexHost` (`src/lib/host.ts`).

- **Video plays through Media3's ExoPlayer, not the WebView** (`NativePlayer`, driven by `src/lib/player/exoplayer.ts`): Chromium has no Dolby Vision outside Cast and Windows, and can't pass Dolby audio through. It draws on a `SurfaceView` under the WebView, which turns transparent while playing; never a `TextureView`, which loses HDR and hardware composition.
- **Capabilities come from the box, not the page** (`Capabilities`, turned into `ClientCapabilities` by `src/lib/player/android.ts`): decoders from `MediaCodecList`, HDR and Dolby Vision only where the display takes them, HEVC, AV1 and VP9 only in hardware, Dolby audio as the HDMI sink passes it through.
- **ExoPlayer has to wait for the encoder as hls.js does**: the server holds a segment up to 45 s and answers 404 until a playlist exists, so `NativePlayer` reads for 60 s, retries for about 80 s, and never drops a quality step for failing.
- It builds with the flake's `gradle` from the `flutter-android` shell, not a wrapper: keep the AGP version in `settings.gradle.kts` one that Gradle supports. That shell has no `just`: `nix develop .#flutter-android --command scripts/tasks/tv.sh package android`.
- On the emulator use `-gpu swiftshader_indirect`; `-gpu host` crashes the player. The debug APK (`gradle assembleDebug`) enables WebView debugging: `adb forward tcp:9222 localabstract:webview_devtools_remote_<pid>`, then `chrome://inspect`. On a phone AVD, set `immersive_mode_confirmations` to `confirmed`, or a dialog eats the first keys.
- **Back reaches the page only through `OnBackInvokedCallback`** plus the manifest's `enableOnBackInvokedCallback`; `dispatchKeyEvent` re-dispatches the media keys a WebView keeps.
