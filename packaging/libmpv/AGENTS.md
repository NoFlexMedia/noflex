# libmpv

The apps' libmpv is a release of [GodTamIt/libmpv-builds](https://github.com/GodTamIt/libmpv-builds), a separate public repository: mpv with GPL features off, linked against [ffmpeg-builds](https://github.com/GodTamIt/ffmpeg-builds)' static LGPL FFmpeg SDK, with [mpv-build](https://github.com/edde746/mpv-build)'s patches that iOS needs (see `noflex_video_ios/AGENTS.md`). NoFlex never compiles libmpv.

- **`prebuilt.lock` is the pinned release's `manifest.toml`, as published.** Every build reads it; nothing else names a version.
- Each platform's libmpv comes in through a package named as media_kit's, which `flutter/pubspec.yaml`'s `dependency_overrides` swap in, so media_kit and media_kit_video use it unchanged:

| Package | Stands in for | Gets libmpv by |
| --- | --- | --- |
| `flutter/packages/noflex_libmpv_android` | `media_kit_libs_android_video` | its Gradle build, beside media_kit's helper library built from source |
| `flutter/packages/noflex_libmpv_macos` | `media_kit_libs_macos_video` | `fetch.sh macos` before the build: Swift Package Manager can't download it |
| `flutter/packages/noflex_video_ios` | `media_kit_libs_ios_video` | `fetch.sh ios`; the package also draws iOS's picture (its own `AGENTS.md`) |
| `flutter/packages/noflex_libmpv_windows` | `media_kit_libs_windows_video` | its CMake |
| `flutter/packages/noflex_libmpv_linux` | `media_kit_libs_linux` | its CMake, into the bundle's `lib/` |

- **A download must match the lock's sha256**, or the build fails. `fetch.sh` also checks attested provenance where `gh` can, and in CI must.
- **To try an unreleased libmpv**, point the build at a local asset: `NOFLEX_LIBMPV_AAR` (Android), `NOFLEX_LIBMPV_ZIP` (Windows), `NOFLEX_LIBMPV_TAR` (Linux), or `fetch.sh macos|ios <zip>`.
- **Linux builds in the Nix shells use nixpkgs' libmpv** (`NOFLEX_LIBMPV=system`): the release's is built on Ubuntu 24.04 and can't load on NixOS.
- **Move the pin on its own commit**, `packaging: ship libmpv <tag>`: copy the release's `manifest.toml` over `prebuilt.lock`, keeping its header, after reading libmpv-builds' notes, and record what the release ships in [`../third-party/`](../third-party/AGENTS.md). A new FFmpeg or mpv version is worth a pass over playback on a phone, and over a HEIC, AVIF and JPEG XL photo: the app decodes stills through libmpv too (`flutter/lib/utils/stills/`).
- **Never delete a libmpv-builds release a NoFlex release pins**: its builds download it.
