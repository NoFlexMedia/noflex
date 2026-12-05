# libmpv

The apps' libmpv is a release of [GodTamIt/libmpv-builds](https://github.com/GodTamIt/libmpv-builds), a separate public repository: mpv with GPL features off, linked against the static LGPL FFmpeg SDK of [ffmpeg-builds](https://github.com/GodTamIt/ffmpeg-builds) (FFmpeg 9, with dav1d, libxml2, and OpenSSL on Android and Linux). NoFlex never compiles libmpv. libmpv-builds carries [mpv-build](https://github.com/edde746/mpv-build)'s patches (FFmpeg's in the SDK), which iOS needs for its AVFoundation video output, Dolby Vision and HDR10+ metadata, and spatial audio (`ao=spatial`), and our own that makes a main thread waiting in libmpv run vo_avfoundation's work (`noflex_video_ios/AGENTS.md`).

- **`prebuilt.lock` is the pinned release's `manifest.toml`, as published**: the tag, and each asset's sha256 and size. Every build reads it; nothing else names a version.
- Each platform's libmpv comes in through a package standing in for media_kit's, named as media_kit's so `flutter/pubspec.yaml`'s `dependency_overrides` swap it in and media_kit and media_kit_video use it unchanged:

| Package | Stands in for | Gets libmpv by |
| --- | --- | --- |
| `flutter/packages/noflex_libmpv_android` | `media_kit_libs_android_video` | its Gradle build: `libmpv-android.aar`'s `jni/`, beside media_kit's helper library built from source (`src/main/cpp`, MIT) |
| `flutter/packages/noflex_libmpv_macos` | `media_kit_libs_macos_video` | `fetch.sh macos`, before the build: Swift Package Manager can't download it |
| `flutter/packages/noflex_video_ios` | `media_kit_libs_ios_video` | `fetch.sh ios`, the same way; the package also draws iOS's picture (its own `AGENTS.md`) |
| `flutter/packages/noflex_libmpv_windows` | `media_kit_libs_windows_video` | its CMake: the DLL, import library and headers, and media_kit's ANGLE as before |
| `flutter/packages/noflex_libmpv_linux` | `media_kit_libs_linux` | its CMake: `libmpv.so.2` into the bundle's `lib/`, and `mpv.pc` for media_kit_video's build |

- **A download must match the lock's sha256**, or the build fails. `fetch.sh` also checks libmpv-builds' attested provenance where `gh` can, and in CI must.
- **To try an unreleased libmpv**, give the build a local one: `NOFLEX_LIBMPV_AAR` (Android), `NOFLEX_LIBMPV_ZIP` (Windows), `NOFLEX_LIBMPV_TAR` (Linux), each a path to a libmpv-builds asset or CI artifact, or `fetch.sh macos|ios <zip>`.
- **Linux builds in the Nix shells use nixpkgs' libmpv** (`NOFLEX_LIBMPV=system`, set by `flake.nix`): the release's is built on Ubuntu 24.04 and can't load on NixOS. A Linux bundle carries libmpv-builds' and needs the host's glibc 2.38 or newer, VA-API, DRM, libdisplay-info, Fontconfig, ALSA and PulseAudio.
- On Linux, `main.dart` hands media_kit the bundled `libmpv.so.2` by path, so a system's libmpv is never opened instead, and the Linux package gives the plugins after it (media_kit_video) a build runpath of `$ORIGIN`, so they find libraries beside themselves in the bundle: Flutter copies plugins as built, so their build runpath is what ships.
- **Move the pin on its own commit**, `packaging: ship libmpv <tag>`: copy the release's `manifest.toml` over `prebuilt.lock` (keeping its header), after reading what moved in libmpv-builds' notes. A new FFmpeg or mpv version is worth a pass over playback on a phone.
- **Never delete a libmpv-builds release a NoFlex release pins**: its builds download it.
