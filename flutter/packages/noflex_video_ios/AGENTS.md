# noflex_video_ios

iOS's video output, standing in for `media_kit_libs_ios_video`. It owns the `AVSampleBufferDisplayLayer` that mpv's AVFoundation output (`vo=avfoundation`, from our own libmpv, see [`packaging/libmpv/AGENTS.md`](../../../packaging/libmpv/AGENTS.md)) draws into, which PiP, background playback and HDR need. `lib/features/player/video_surface.dart` is the Dart side.

- **One layer per player, for its whole life** (`VideoSurface.swift`). Every `PlayerPicture` is a `UiKitView`, and the layer's view moves into the newest one on screen. `PlayerController.video` is null on iOS; `surfaceHandle` says when the layer is ready.
- **Never clip the platform view in Flutter.** Corners are rounded natively (`radius`), and the view keeps the video's aspect so `PlayerPicture.fill` draws the bars.
- **The main thread.** Dart runs on iOS's main thread, media_kit calls libmpv synchronously from it, and vo_avfoundation waits on the main thread to set up and resize. libmpv-builds' mpv patch (`9001-apple-main-thread-waiting-in-libmpv-runs-vo-work.patch`) makes a main thread waiting inside libmpv run that work itself. The plugin still sets its own options from a serial queue per player, never the main thread.
- PiP is `AVPictureInPictureController` on the layer (`PictureInPicture.swift`), and sends the same `PipAction`s as Android's window.
- This package has run only in the Simulator, which decodes in software and has no HDR display or spatial audio. The iPhone Simulator reports PiP unsupported; use the iPad Simulator.
