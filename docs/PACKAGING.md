# Packaging

A release bundle is a directory, and a `.tar.zst` of it, holding the server and everything it would otherwise need from the host:

```
noflex-server
plugins/      first-party plugins, as .wasm
ffmpeg/       ffmpeg, ffprobe and their libraries
onnxruntime/  ONNX Runtime, CPU build
assets/       the embedding model
```

The server looks beside its own executable first, so unpacking and running it is the whole install. A plugin, `FFMPEG_BIN`, or `search.onnxruntime_library` on the host overrides what's in the bundle.

```sh
cargo xtask bundle x86_64-unknown-linux-gnu [--ffmpeg <dir>] [--web <dir>]
```

`--ffmpeg` and `--web` reuse a finished ffmpeg build and web client, as the release does. A Linux bundle also carries `linux/`: the systemd unit, its sysusers account, and the service's config. Windows bundles are zips. NixOS doesn't use bundles: the flake's package pins all of this through nixpkgs.

## Server targets

| Target                      | Packaged as                | Built by                   |
| --------------------------- | -------------------------- | -------------------------- |
| `x86_64-unknown-linux-gnu`  | tar.zst, .deb, .rpm, image | `release.yml`              |
| `aarch64-unknown-linux-gnu` | tar.zst, .deb, .rpm, image | `release.yml`              |
| `x86_64-pc-windows-msvc`    | zip, installer             | `release.yml`              |
| `aarch64-apple-darwin`      | tar.zst                    | `macos.yml` (not on a tag) |

On a tag, `.github/workflows/release.yml` builds ffmpeg once per target (cached on a hash of the pipeline), then a bundle on each target's own runner, smoke-tests it there outside any Nix shell (`packaging/smoke/`), and packages it. It attaches everything to a draft release with `SHA256SUMS` and a provenance attestation, and pushes the container image.

No tag has run the server jobs: the cold ffmpeg builds, the arm64 runner, the MSVC build, and the installer on real Windows are untested, and the macOS bundle has run only on GitHub's runner.

## Linux packages

`packaging/linux/package.sh` turns a bundle into a .deb and an .rpm with [nfpm](https://nfpm.goreleaser.com/), from `packaging/linux/nfpm.yaml`: the bundle in `/opt/noflex`, the unit, the account, and the config as a conffile. The bundle's ffmpeg brings its own libraries, so the packages depend only on glibc 2.28 and libstdc++, and recommend what ffmpeg loads when present: libva, Mesa's VAAPI drivers, and a Vulkan loader. The packages are attached to the release; there is no apt or dnf repository, so they don't update with the system.

## Container image

`packaging/container/Containerfile` wraps the Linux bundles for amd64 and arm64 in `debian:trixie-slim`, with what the bundle's ffmpeg looks for on a host: VAAPI with Mesa's and Intel's drivers, the oneVPL runtime for QSV on x86, Vulkan for tone-mapping, and the NVIDIA Container Toolkit's variables for Nvidia. It's about 430 MB before the bundle, mostly Mesa. tini is PID 1, to reap children.

## Windows

The server runs as a service (`noflex-server service install|uninstall|run`, `noflex-server/src/service.rs`) and keeps its system tier in `%ProgramData%\NoFlex` (`noflex_core::system_dirs`). `packaging/windows/noflex.iss` is the installer, compiled with Inno Setup 6 by `packaging/windows/installer.sh`; the release pins 6.7.4 by hash, because Inno Setup 7's compiler labels itself non-commercial. Release builds use rustup and MSVC on a Windows runner. The installer and server aren't signed, so SmartScreen warns.

To check a change without Windows:

1. Build with `cargo zigbuild --target x86_64-pc-windows-gnu -p noflex-server`, using a toolchain that has that target and `windres` on `PATH` (Turso's build script compiles a version resource with it).
2. Run the result, the service, and the installer under Wine. Keep `wineserver -p` running while testing a service the installer started, since Wine stops every service shortly after its last other process exits.

Wine can't set a service to restart after a non-crash failure, which `service install` warns about.

## ffmpeg

`packaging/ffmpeg/pipeline/` builds ffmpeg from source. It's based on [BtbN's FFmpeg-Builds](https://github.com/BtbN/FFmpeg-Builds) (MIT): one script per dependency, each pinning a commit, compiled in a container against a cross-toolchain for the target's oldest libc. `cargo xtask ffmpeg-build` builds that image the first time (an hour or more), tags it with a hash of `pipeline/`, and reuses it until something there changes. Nothing is pulled from BtbN at build time. [`pipeline/README.md`](../packaging/ffmpeg/pipeline/README.md) lists how it differs from upstream and which inputs aren't pinned.

`packaging/ffmpeg/ffmpeg.toml` pins the ffmpeg commit, and `pipeline/scripts.d` each dependency. Dependency pins are taken alongside a commit of ffmpeg's release branch, whose APIs they can outrun, so bump them together. `cargo xtask ffmpeg-verify` checks that a build has every encoder, filter, and muxer the transcoder can ask for.

The NVENC headers alone set the oldest Nvidia driver that works: FFmpeg refuses to encode if the driver is older than the SDK it compiled against, whatever FFmpeg's own version. The pipeline uses `sdk/12.0`, the oldest with AV1 NVENC:

| Headers               | Oldest driver (Linux) | AV1 NVENC |
| --------------------- | --------------------- | --------- |
| `master`              | 610                   | yes       |
| `sdk/13.0`            | 570                   | yes       |
| **`sdk/12.0`** (ours) | **520.56**            | yes       |
| `sdk/11.1`            | 470.57                | no        |

Every AV1-capable GPU needs a driver that new anyway; only Kepler-era cards on the 470 legacy driver fall back to software encoding. NoFlex doesn't use what 12.0 lacks (UHQ tuning, temporal filter, 4:2:2, MV-HEVC), so raise the headers only for a feature the transcoder actually passes to ffmpeg.

### What the host provides

ffmpeg loads these at runtime and does without them when they're absent:

- **NVENC:** the Nvidia driver, 520.56 or newer (Windows 522.25).
- **VAAPI:** `libva` and a driver for the GPU. BtbN's images load libva lazily, and ffmpeg aborts rather than errors if it's missing, but only when VAAPI is tried, which hardware detection survives.
- **QSV:** Intel's oneVPL runtime.
- **AMF:** AMD's AMF runtime, which ships with the Adrenalin driver on Windows and only with the proprietary AMDGPU-PRO stack on Linux, where Mesa's VAAPI is the usual path.
- **libplacebo tone-mapping:** a Vulkan loader and driver.

### License

The `gpl` variant is required for libx264 and libx265, so a bundle ships GPL-3.0 software alongside AGPL-3.0 NoFlex, as separate programs. Its source is offered under GPL-3.0 §6(d) by pointing upstream: every bundle's `ffmpeg/SOURCE.txt` (`ffmpeg::write_source`) names FFmpeg's commit, this repository's `packaging/ffmpeg` at the bundle's commit, and each library's repository and revision. That source must stay available as long as a release offers the binary: if an upstream disappears, mirror its repository under the NoFlexMedia organization and say so in the notes of every release that still points at it.

## macOS

The server bundle is Apple Silicon only, because Microsoft publishes no Intel ONNX Runtime for macOS. `packaging/macos/build-and-test.sh` builds and exercises it on any Apple Silicon Mac, and `.github/workflows/macos.yml` runs it on a GitHub runner, since Apple's linker, SDK, and VideoToolbox exist nowhere else.

`packaging/ffmpeg/build-macos.sh` compiles the same dependency commits as the Linux images, natively and statically, so versions can't drift. It also runs on Linux, without VideoToolbox, to test changes without a Mac runner. Tone-mapping stays on the CPU, since libplacebo would need MoltenVK.

Release builds use rustup and Xcode rather than the Nix flake, because a binary linked by Nix points into `/nix/store`; `packaging/macos/check-linkage.sh` fails the build if anything does. `search.device` reaches the GPU or Neural Engine through CoreML. Bundles are ad-hoc signed by the linker, so Gatekeeper quarantines a downloaded one until it's notarized, which needs an Apple Developer account.

## Linking the server

A binary linked in the Nix shell runs only where that Nix store exists, so Linux bundles link through [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) against glibc 2.28, the same floor as the ffmpeg images. musl isn't an option: loading ONNX Runtime needs `dlopen`. Microsoft's ONNX Runtime needs the host's `libstdc++`, which a minimal container won't have.

## Embedding acceleration

Bundles ship ONNX Runtime's CPU build, because it runs everywhere and the accelerated builds are large. To use an accelerator, install an ONNX Runtime build made for it, then set `search.device` and `search.onnxruntime_library` (see [`CONFIGURATION.md`](CONFIGURATION.md)):

- **Nvidia GPU:** Microsoft's `gpu_cuda` release, plus the CUDA and cuDNN versions it names. On an RTX 4090 it embeds about 30 times faster than 16 CPU threads, and shares the GPU with hardware transcodes.
- **Intel NPU:** the `onnxruntime-openvino` build. The model ships a fixed-shape graph for it, and the host embeds one sequence at a time.
- **Qualcomm NPU:** a QNN build.

Neither NPU path has run on real hardware. The Indexing tab shows where the model actually loaded.

## Client apps

`.github/workflows/release.yml` builds the Flutter app for every client target, and `packaging/flutter/build.sh <target>` does the work, so any machine that can build a target runs the same thing. Pushing a `v*` tag attaches the builds to a draft release to review and publish; running the workflow by hand leaves them as artifacts. The tag sets the version, and the run number the build number.

| Target    | Output                                   | Built on     |
| --------- | ---------------------------------------- | ------------ |
| `android` | one APK per ABI, plus an AAB when signed | Nix shell    |
| `linux`   | `tar.gz` of the bundle                   | Ubuntu 24.04 |
| `windows` | `zip` of the bundle                      | Windows      |
| `macos`   | `zip` of the app, ad-hoc signed          | macOS        |
| `ios`     | unsigned `ipa`, for sideloading          | macOS        |

The Windows, macOS, and iOS builds have never run. Only Android builds in the Nix shell (the `flutter-android` one), since its output doesn't link against the host. The others use the same Flutter version installed directly, for the reason under [Linking the server](#linking-the-server), and the workflow fails if that version drifts from the flake's.

**Linux** needs from the host: GTK 3, `libmpv.so.2`, `libsecret`, `libepoxy`, EGL and GLES (Mesa or a GPU driver), `xdg-user-dirs`, and a Secret Service such as GNOME Keyring to stay signed in. A desktop install usually has all but libmpv. It's built on Ubuntu 24.04 because the video plugin links whichever libmpv it finds, and older releases have only `libmpv.so.1`, which current distributions don't ship. That sets a glibc floor of 2.38, so Debian 12 is too old.

**Android** signs with the debug key unless the repository has the secrets below, and debug-signed builds can't update an install from another build. Create the key once and keep a copy, since Android refuses updates signed by any other:

```sh
keytool -genkeypair -keystore release.jks -alias noflex -keyalg RSA -keysize 4096 -validity 10000
base64 -w0 release.jks | gh secret set ANDROID_KEYSTORE_BASE64
gh secret set ANDROID_KEYSTORE_PASSWORD
gh secret set ANDROID_KEY_ALIAS
gh secret set ANDROID_KEY_PASSWORD
```

Locally, `flutter/android/key.properties` with `storeFile`, `storePassword`, `keyAlias`, and `keyPassword` does the same; git ignores it.

**Windows, macOS, and iOS** builds aren't signed. Windows shows a SmartScreen warning, macOS quarantines the app until it's notarized, and iOS installs only through a sideloading tool. Signing needs a certificate for Windows and an Apple Developer account for the others.

**Third-party source.** The apps ship native libraries media_kit downloads prebuilt, mpv and FFmpeg among them, under the LGPL, which requires their source beside the builds. `packaging/third-party/apps.toml` records what each platform ships, and the release attaches `noflex-<version>-third-party-source.tar`: each build's scripts and every library source it pins, gathered by `cargo xtask third-party source`. The same record generates the apps' license screen. media_kit's Windows libmpv builds most of its libraries from branch heads, so for Windows the archive can only name them. [`packaging/third-party/AGENTS.md`](../packaging/third-party/AGENTS.md) says how to maintain the record.

## TV app

`just tv package <target>` builds one target of `solidtv/` into `dist/tv/`. It isn't part of the release workflow; [`solidtv/AGENTS.md`](../solidtv/AGENTS.md) says what each target has run on.

| Target     | Output                    | Needs                                                                                             | Install on a device                                                                        |
| ---------- | ------------------------- | ------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| `tizen`    | signed `.wgt`             | Samsung's `tizen` CLI and a certificate made with it; without them, stops at `solidtv/dist/tizen` | Developer mode on the TV (`12345` in Apps), then `tizen install`                           |
| `webos`    | `.ipk`                    | nothing beyond `just tv install`                                                                  | Developer Mode app, then `npx ares-install` from `solidtv/`                                |
| `android`  | APK, debug-signed         | the `flutter-android` shell                                                                       | `adb install`; covers Android TV, Google TV and Fire TV                                    |
| `firebolt` | `tar.gz` to host at a URL | nothing                                                                                           | Register the URL with the RDK platform                                                     |
| `browser`  | `tar.gz` to host at a URL | nothing                                                                                           | Also how to reach TVs with no store of their own: Vizio, Hisense, Titan OS, Xbox's browser |
| `tvos`     | built by `ns`             | a Mac with Xcode, the tvOS platform, and the `xcodeproj` gem                                      | `just tv run tvos --device <id>`, with a team ID in `App_Resources/tvOS/build.xcconfig`    |
| `ios`      | built by `ns`             | the same                                                                                          | The same, under `App_Resources/iOS`                                                        |

The server must allow cross-origin requests for every target except `tvos` and `ios`, which is `cross_origin`'s default. Every web host runs from another origin, or from `file://` with none.
