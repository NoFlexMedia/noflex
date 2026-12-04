# darwin

`packaging/darwin/` builds the iOS app's libmpv: [edde746/mpv-build](https://github.com/edde746/mpv-build) at `mpv-build.pin`, with GPL off, as one dynamic `Mpv.xcframework`. iOS needs mpv-build's Apple patch series for its AVFoundation video output (picture-in-picture, background playback, HDR). `flutter/packages/noflex_video_ios` vends the framework under media_kit's package name, so media_kit loads it unchanged. macOS uses media_kit's own frameworks.

| Script                     | What it does                                                                                                                                                                                                                                                                               |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `build-libmpv.sh`          | Fetches the pin into `dist/mpv-build/<commit>`, applies `patches/`, and runs `make build platform=ios,isimulator`. Needs Xcode with the iOS SDK, Homebrew, and rustup (`brew install rustup`); it brews the rest. About an hour from cold.                                                 |
| `package-mpv-framework.sh` | Links each slice's static libraries into one dylib exporting only `mpv_*`, wraps it as `Mpv.xcframework` with mpv-build's license folder (minus the GPL texts and LuaJIT's), and writes a zip and its sha256. Rebuilds don't reproduce the bytes, so only a published zip is ever fetched. |
| `check-mpv-framework.sh`   | Checks the exports and that only system libraries are linked, then runs `mpv-smoke.c` in an iPhone Simulator: AVFoundation outputs, `-Dgpl=false`, the decoders, and playback of `flutter/assets/decoder-probes/`.                                                                         |
| `libmpv-key.sh`            | Twelve hex digits over the pin, `patches/`, and the build and package scripts. The release carrying a build is `libmpv-ios-<key>`.                                                                                                                                                         |
| `fetch-mpv-framework.sh`   | Puts this tree's framework next to the plugin's `Package.swift`: the `libmpv-ios-<key>` release, checked against its checksum and attested provenance, or a zip it's given. No-op if that build is already there.                                                                          |

## Rules

- **Only inputs are committed.** `Package.swift` takes whatever framework sits next to it. `just app libmpv-ios` and `packaging/flutter/build.sh ios` fetch this tree's; `just release libmpv-ios` builds, checks, and installs one locally.
- **Never `make build use-prebuilt`**, and never use mpv-build's published binaries: they're built GPL. mpv-build compiles mpv, FFmpeg, libass, and SpatialAudioBridge itself and fetches everything else as prebuilt zips from `mpvkit/*-build` releases, all LGPL or permissive.
- **GPL off is `patches/0001-build-lgpl.patch`**: mpv `-Dgpl=false`, FFmpeg without `--enable-gpl` or `--enable-version3` (no linked library needs version3, so FFmpeg stays LGPL-2.1-or-later). On iOS this costs only FFmpeg's `delogo`; mpv's GPL-only features (cdda, dvbin, dvdnav, jack, oss, caca, direct3d, x11) don't apply. The ivtc deinterlacers (`fieldmatch`, `decimate`, `bwdif`, `yadif`) are LGPL.
- **`patches/mpv/9001-…` is ours** and applies after the Apple series. vo_avfoundation blocks the main thread while it sets up and reshapes its layer, and Flutter runs Dart there, so a synchronous media_kit call would deadlock. The patch lets a main thread waiting inside libmpv run that work itself; `flutter/AGENTS.md` has the app's side.
- zlib, libxml2, libiconv, and ICU come from the SDK. The packager supplies `.pc` files for zlib and libxml2, since mpv-build finds them through Homebrew's macOS shims.
- **mpv-build doesn't hash-pin its prebuilt zips** (`versions.json` marks them `TODO(provenance)`), so an iOS build trusts whatever those GitHub releases serve. `packaging/third-party/apps.toml` pins each library's upstream source instead.

## Publishing

The `ios` workflow keys the build on every change to `darwin/`. If no `libmpv-ios-<key>` release exists, it builds on `macos-26` (cached by key), checks it in the Simulator, and builds the app against it; from `main` it attaches the zip and sha256 to that prerelease with attested provenance. A pull request builds and checks without publishing. A release tag runs the same workflow before its iOS job.

- Between merging a `darwin/` change and that run finishing (an hour or two), an iOS build of `main` has nothing to fetch: build locally or wait.
- If what's linked changed, update `[build.ios]` in `packaging/third-party/apps.toml` in the same change.

## Moving the mpv-build pin

1. Change the commit in `mpv-build.pin` and rebuild. Port `0001-build-lgpl.patch` and `9001` if they no longer apply.
2. Diff `Sources/BuildScripts/XCFrameworkBuild/main.swift` and `versions.json` between the pins for new GPL switches, new `--enable-lib*` flags, and new or moved libraries.
3. Check that `mpv-configuration` still says `-Dgpl=false` and FFmpeg's `FFMPEG_LICENSE` says LGPL 2.1 (`check-mpv-framework.sh`, `config.h`), and what `pkg-config --static --libs mpv` links.
4. Record it in `[build.ios]`: the build's archive at the new pin and each library at the version `versions.json` names, then run `cargo xtask third-party source`, `sync`, and `check`.
