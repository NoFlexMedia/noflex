# Android host

`hosts/android/` is the `android` target's shell: one `MainActivity` hosting a `WebView`, in Java so there's no Kotlin plugin to keep in step. The page reaches it as `window.NoFlexHost` (`src/lib/host.ts`).

- It builds with the flake's `gradle` from the `flutter-android` shell, not a wrapper: keep the AGP version in `settings.gradle.kts` one that Gradle supports. That shell has no `just`: `nix develop .#flutter-android --command scripts/tasks/tv.sh package android`.
- The debug APK enables WebView debugging: `adb forward tcp:9222 localabstract:webview_devtools_remote_<pid>`, then `chrome://inspect`. On a phone AVD, set `immersive_mode_confirmations` to `confirmed`, or a dialog eats the first keys.
- **Back reaches the page only through `OnBackInvokedCallback`** plus the manifest's `enableOnBackInvokedCallback`; `dispatchKeyEvent` re-dispatches the media keys a WebView keeps.
