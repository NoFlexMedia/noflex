# Packaging

A release bundle is a directory, and a `.tar.zst` of it, holding the server and everything it would otherwise need from the host:

```
noflex-server
plugins/      first-party plugins, as .wasm
ffmpeg/       ffmpeg, ffprobe and their libraries
onnxruntime/  ONNX Runtime, CPU build
assets/       the embedding model and Photos' gazetteer
```

Photos' models aren't in it: the server downloads them the first time Photos needs them ([`DEPLOYMENT.md`](DEPLOYMENT.md#photos-models)).

The server looks beside its own executable first, so unpacking and running it is the whole install. A plugin, `FFMPEG_BIN`, or `search.onnxruntime_library` on the host overrides what's in the bundle.

```sh
cargo xtask bundle x86_64-unknown-linux-gnu [--ffmpeg <dir>] [--web <dir>]
```

The bundle's ffmpeg is the build `packaging/ffmpeg/prebuilt.lock` pins (see [ffmpeg](#ffmpeg)), unless `--ffmpeg` names another. `--web` reuses a built web client, as the release does. A Linux bundle also carries `linux/`: the systemd unit, its sysusers account, and the service's config. Windows bundles are zips. NixOS doesn't use bundles: the flake's package pins the rest through nixpkgs, and fetches the same ffmpeg.

## Server targets

| Target                      | Packaged as                | Built by                   |
| --------------------------- | -------------------------- | -------------------------- |
| `x86_64-unknown-linux-gnu`  | tar.zst, .deb, .rpm, image | `release.yml`              |
| `aarch64-unknown-linux-gnu` | tar.zst, .deb, .rpm, image | `release.yml`              |
| `x86_64-pc-windows-msvc`    | zip, installer             | `release.yml`              |
| `aarch64-apple-darwin`      | tar.zst                    | `macos.yml` (not on a tag) |

On a tag, `.github/workflows/release.yml` builds a bundle with the pinned ffmpeg on each target's own runner, smoke-tests it there outside any Nix shell (`packaging/smoke/`), and packages it. It attaches everything to a draft release with `SHA256SUMS` and a provenance attestation, and pushes the container image.

No tag has run the server jobs: the arm64 runner, the MSVC build, and the installer on real Windows are untested, and the macOS bundle has run only on GitHub's runner.

## Linux packages

`packaging/linux/package.sh` turns a bundle into a .deb and an .rpm with [nfpm](https://nfpm.goreleaser.com/), from `packaging/linux/nfpm.yaml`: the bundle in `/opt/noflex`, the unit, the account, and the config as a conffile. The bundle's ffmpeg brings its own libraries, so the packages depend only on glibc 2.28 and libstdc++, and recommend what ffmpeg loads when present: libva, Mesa's VAAPI drivers, and a Vulkan loader. The packages are attached to the release; there is no apt or dnf repository, so they don't update with the system.

## Container image

`packaging/container/Containerfile` wraps the Linux bundles for amd64 and arm64 on `Containerfile.runtime`: `debian:trixie-slim` with what the bundle's ffmpeg looks for on a host (VAAPI with Mesa's and Intel's drivers, on x86 the oneVPL runtime for QSV and Intel's OpenCL driver from its own releases, Vulkan for tone-mapping, and the NVIDIA Container Toolkit's variables for Nvidia), plus that ffmpeg. The runtime is about 870 MB on x86, over half of it Intel's OpenCL compiler, and less on arm64, and is pushed once per ffmpeg pin as `noflex-runtime`, so updating to a release with the same ffmpeg pulls only the server's layer. tini is PID 1, to reap children.

## Windows

The server runs as a service (`noflex-server service install|uninstall|run`, `noflex-server/src/service.rs`) and keeps its system tier in `%ProgramData%\NoFlex` (`noflex_core::system_dirs`). `packaging/windows/noflex.iss` is the installer, compiled with Inno Setup 6 by `packaging/windows/installer.sh`; the release pins 6.7.4 by hash, because Inno Setup 7's compiler labels itself non-commercial. Release builds use rustup and MSVC on a Windows runner. The installer and server aren't signed, so SmartScreen warns.

To check a change without Windows:

1. Build with `cargo zigbuild --target x86_64-pc-windows-gnu -p noflex-server`, using a toolchain that has that target and `windres` on `PATH` (Turso's build script compiles a version resource with it).
2. Run the result, the service, and the installer under Wine. Keep `wineserver -p` running while testing a service the installer started, since Wine stops every service shortly after its last other process exits.

Wine can't set a service to restart after a non-crash failure, which `service install` warns about.

## ffmpeg

NoFlex ships the builds from [GodTamIt/ffmpeg-builds](https://github.com/GodTamIt/ffmpeg-builds), which we maintain for NoFlex and other servers: FFmpeg with only the libraries a media server uses, for Linux (glibc 2.28 and newer), Windows and Apple Silicon. Each change there is built once, tested on each platform, and published as a release with a `manifest.toml` of every archive's URL and sha256.

`packaging/ffmpeg/prebuilt.lock` is the manifest of the release NoFlex pins. Bundles, packages, the container image and the Nix flake all download that build, so a NoFlex release whose pin didn't move ships the same bytes, and Nix, Docker and package managers keep what they already have. `packaging/ffmpeg/ffmpeg.toml` lists what NoFlex needs from a build, which `cargo xtask ffmpeg-verify` checks, as every bundle does where it can run the build. [`packaging/AGENTS.md`](../packaging/AGENTS.md#ffmpeg) says how to move the pin.

The builds' NVENC headers alone set the oldest Nvidia driver that encodes: FFmpeg refuses to encode if the driver is older than the SDK it compiled against, whatever FFmpeg's own version.

| Build          | Headers    | Oldest driver (Linux) | AV1 NVENC | Split-frame encoding |
| -------------- | ---------- | --------------------- | --------- | -------------------- |
| BtbN 9.0       | `master`   | 610                   | yes       | yes                  |
| BtbN 8.1       | `sdk/13.0` | 570                   | yes       | yes                  |
| **Ours**       | `sdk/12.1` | **530.41**            | **yes**   | **yes**              |
| SDK 12.0       | `sdk/12.0` | 520.56                | yes       | no                   |

12.1 is the oldest SDK with split-frame encoding, which other users of the builds need, and every AV1-capable GPU needs a driver that new anyway. NoFlex doesn't ask for what it lacks (UHQ tuning, temporal filter, 4:2:2, MV-HEVC).

### What the host provides

ffmpeg loads these at runtime and does without them when they're absent:

- **NVENC:** the Nvidia driver, 530.41 or newer (Windows 531.61).
- **VAAPI:** `libva` and a driver for the GPU. The builds load libva lazily, and ffmpeg aborts rather than errors if it's missing, but only when VAAPI is tried, which hardware detection survives.
- **QSV:** Intel's oneVPL runtime.
- **AMF:** AMD's AMF runtime, which ships with the Adrenalin driver on Windows and only with the proprietary AMDGPU-PRO stack on Linux, where Mesa's VAAPI is the usual path.
- **libplacebo tone-mapping:** a Vulkan loader and driver.
- **OpenCL tone-mapping on VAAPI surfaces:** an OpenCL driver that can share them, Intel's compute runtime. The OpenCL loader is built in and reads drivers from `/etc/OpenCL/vendors`; the Nix package points it at `/run/opengl-driver/etc/OpenCL/vendors`. Without one, VAAPI encodes tone-map with the driver's `tonemap_vaapi`.

### License

The builds include libx264 and libx265, so a bundle ships GPL-3.0 software alongside AGPL-3.0 NoFlex, as separate programs. Their source is offered under GPL-3.0 §6(d) by pointing upstream: every build's `ffmpeg/SOURCE.txt` names FFmpeg's commit, ffmpeg-builds at the release's tag, and each library's repository and revision. That source must stay available as long as a NoFlex release offers the binary: if an upstream disappears, mirror its repository and say so in the notes of every release that still points at it.

## macOS

The server bundle is Apple Silicon only, because Microsoft publishes no Intel ONNX Runtime for macOS. `packaging/macos/build-and-test.sh` builds and exercises it on any Apple Silicon Mac, and `.github/workflows/macos.yml` runs it on a GitHub runner, since Apple's linker, SDK, and VideoToolbox exist nowhere else.

The macOS ffmpeg build is native, for VideoToolbox, from the same library versions as the others. Tone-mapping stays on the CPU there, since libplacebo would need MoltenVK.

Release builds use rustup and Xcode rather than the Nix flake, because a binary linked by Nix points into `/nix/store`; `packaging/macos/check-linkage.sh` fails the build if anything does. `search.device` reaches the GPU or Neural Engine through CoreML. Bundles are ad-hoc signed by the linker, so Gatekeeper quarantines a downloaded one until it's notarized, which needs an Apple Developer account.

## Linking the server

A binary linked in the Nix shell runs only where that Nix store exists, so Linux bundles link through [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) against glibc 2.28, the same floor as the ffmpeg images. musl isn't an option: loading ONNX Runtime needs `dlopen`. Microsoft's ONNX Runtime needs the host's `libstdc++`, which a minimal container won't have.

## Model acceleration

Linux and macOS bundles ship ONNX Runtime's CPU build, which runs everywhere, and the WebGPU accelerator pack (`onnxruntime/accelerators/webgpu/`), which drives any GPU with a Vulkan or Metal driver. Windows bundles ship the DirectML build of ONNX Runtime (1.24, the last Microsoft published) with `DirectML.dll` beside the server, which drives any vendor's GPU. Vendors' own packs, NVIDIA TensorRT for RTX and Intel OpenVINO, download from Administration → Acceleration; see [`CONFIGURATION.md`](CONFIGURATION.md#accelerators). All are pinned in `packaging/accelerators.toml` and `packaging/onnxruntime.toml`.

What has run on real hardware: TensorRT for RTX and WebGPU on an RTX 4090 under Linux, both as downloads and as the NixOS module's packs. Measured there with the built-in model, against 8 threads of a Threadripper PRO 5955WX, as the server runs it: a batch of 8 works at 256 tokens took 1019 ms on the CPU, 42 ms on WebGPU and 17 ms on TensorRT for RTX; a search query 22, 10.5 and 2 ms. TensorRT's first load compiles the model for the card, 13 s against WebGPU's 2. Intel's GPU and NPU, AMD, Windows' DirectML and macOS's Core ML and WebGPU haven't. The Acceleration tab shows where each kind of model actually loaded.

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

**Linux** needs from the host: GTK 3, `libsecret`, `libepoxy`, EGL and GLES (Mesa or a GPU driver), VA-API (`libva` 2.14 or newer with `libva-drm`), `libdrm`, `libdisplay-info`, Fontconfig, ALSA and PulseAudio libraries, `xdg-user-dirs`, and a Secret Service such as GNOME Keyring to stay signed in. A desktop install usually has them all. The bundle carries its own `libmpv.so.2` (libmpv-builds', see [`packaging/libmpv/AGENTS.md`](../packaging/libmpv/AGENTS.md)). It's built on Ubuntu 24.04, as that libmpv is, which sets a glibc floor of 2.38, so Debian 12 is too old.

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

**Third-party source.** The apps ship native libraries under the LGPL, mpv and FFmpeg among them, which requires their source beside the builds. Each platform's libmpv is a [libmpv-builds](https://github.com/GodTamIt/libmpv-builds) release (`packaging/libmpv/prebuilt.lock`). `packaging/third-party/apps.toml` records what each platform ships, and the release attaches `noflex-<version>-third-party-source.tar`: the libmpv release's corresponding source and every library source the record pins, gathered by `cargo xtask third-party source`. The same record generates the apps' license screen. Windows' ANGLE, from media_kit, is a hand build with no exact source, so the archive can only name it. [`packaging/third-party/AGENTS.md`](../packaging/third-party/AGENTS.md) says how to maintain the record.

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

### Svelte TV previews

After `just svelte-tv setup`, `just svelte-tv package` builds the debug-signed Android TV APK, and `just svelte-tv package webos` builds `dist/tv/dev.noflex.tv.svelte_0.0.1_all.ipk`. Both previews use `dev.noflex.tv.svelte` and install alongside SolidTV; neither is part of the release workflow. `just svelte-tv install` uses ADB for Android only. See the [Svelte TV README](../sveltetv/README.md) for Android setup and installation.

For webOS, enable [Developer Mode](https://webostv.developer.lge.com/develop/getting-started/developer-mode-app) and register the TV in the webOS CLI, then run from the repository root:

```sh
(cd sveltetv && npx ares-install --device YOUR_TV ../dist/tv/dev.noflex.tv.svelte_0.0.1_all.ipk)
```

Compatibility on physical LG TVs is unknown. `just tv package webos` still packages SolidTV.

The server must allow cross-origin requests for every target except `tvos` and `ios`, which is `cross_origin`'s default. Installed webOS packages run from `file://` with a `null` origin. Create the server's first account in a browser before connecting the TV, because the server does not answer cross-origin requests until then.
