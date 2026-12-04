# Apple host

`hosts/nativescript/` runs the TV app on tvOS and iOS through NativeScript, with no browser engine. None of it has run on a device or simulator: building and running need a Mac (`just tv run`).

- **Video is an `AVPlayerLayer` in a sibling `UIView` below the canvas** (`app/avplayer.ts`). During playback `app.ts` sets `opaque` false down the canvas's view tree; `@nativescript/canvas` has no switch for transparency and its backing layer is in a binary framework.
- **`awaitPlaylist` holds until the encoder has written a playlist**, as Flutter's `_awaitPlaylist` does: AVPlayer gives up on the first failed fetch. AVFoundation's segment timeout isn't settable, and the server may hold a segment up to 45 s while it encodes.
- **A seek with a completion handler throws before the item is ready**, so a resume point waits for ready, and status events wait for the seek (`holding`).
- Status is polled every 250 ms, not observed: KVO from NativeScript means subclassing `NSObject` with exposed selectors.
- `app/capabilities.ts` asks `isPlayableExtendedMIMEType` and `VTIsHardwareDecodeSupported`. The C functions aren't in `@nativescript/types`, so they're declared by hand.
- Sessions live in `ApplicationSettings` (`NSUserDefaults`), unencrypted, not the polyfill's `localStorage`: that's a debounced file in tvOS's purgeable Caches.
- iOS has no remote, so `bindTouch` maps swipes to arrows, tap to Enter, long press to Back. It's the TV interface in a 16:9 area at the left of a wider screen; Flutter's is the real iOS app.
- `webpack` is pinned to 5.111 by `overrides`: newer ones moved files `@nativescript/webpack` requires. Packages are npm, not the NativeScript demo's pnpm.
- App Store submission needs a tvOS asset catalog (layered icon, top shelf), which `App_Resources/tvOS` lacks. Team IDs go in `App_Resources/*/build.xcconfig`.
