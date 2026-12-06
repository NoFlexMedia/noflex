# Apple host

`hosts/nativescript/` runs the TV app on tvOS and iOS through NativeScript, with no browser engine: video is an `AVPlayerLayer` in a view behind a transparent canvas (`app/avplayer.ts`, `app/app.ts`). None of it has run on a device or simulator; building and running need a Mac (`just tv run`).

- iOS gets the TV interface in a 16:9 area, driven by touch (`bindTouch`); Flutter's is the real iOS app.
- `webpack` is pinned to 5.111 by `overrides`: newer ones moved files `@nativescript/webpack` requires. Packages are npm, not the NativeScript demo's pnpm.
- App Store submission needs a tvOS asset catalog (layered icon, top shelf), which `App_Resources/tvOS` lacks. Team IDs go in `App_Resources/*/build.xcconfig`.
