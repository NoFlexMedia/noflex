# Packaging

`packaging/` turns the source into what people install, and holds the pins behind it. [`docs/PACKAGING.md`](../docs/PACKAGING.md) is the operator's view; `cargo xtask` (`backend/xtask/`) runs everything here.

## Layout

```
darwin/          # the iOS app's libmpv, built LGPL as Mpv.xcframework — see darwin/AGENTS.md
ffmpeg/          # prebuilt.lock (the pinned ffmpeg build) and ffmpeg.toml (what NoFlex needs from it)
libmpv/          # prebuilt.lock (the pinned libmpv-builds release the other apps play through) — see libmpv/AGENTS.md
flutter/build.sh # one Flutter target into dist/, as the release workflow runs it
linux/           # systemd unit, sysusers account and config every Linux bundle carries; nfpm.yaml for .deb and .rpm
container/       # the image around the Linux bundles, and compose.yaml for the docs
windows/         # the Inno Setup installer and installer.sh, which compiles it
macos/           # the Apple Silicon server bundle's build and linkage check
smoke/           # what every bundle must pass on its own platform
third-party/     # apps.toml and notices/: third-party code the apps ship — see third-party/AGENTS.md
model.toml, onnxruntime.toml  # what a server bundle downloads, by hash
```

## Rules

- **Configure the server in its config file, not its environment,** wherever an operator can edit it: a `NOFLEX_*` variable outranks the file, so a unit that sets one silently overrides it. The container is the exception, since its paths are fixed.
- **Every `NOFLEX_*` variable in `nix/`, `linux/`, `container/`, and `windows/` must be one the server reads**, comments included; `packaging_sets_only_variables_the_server_reads` in `noflex-server/src/config.rs` fails otherwise. Never name a variable there for anything else.
- Linux bundles install to `/opt/noflex`; the unit, the packages, and the docs all assume it.
- Port 28793 appears in the installer's firewall rule and Start menu link, the container's `EXPOSE` and compose file, and each config: change them together with the server's default.
- `.sh` files stay LF (`.gitattributes`), since Windows runners run them in Git Bash.
- **Windows uses Inno Setup 6** (`is-6_7_4`, by hash in `release.yml`): 7's compiler labels itself non-commercial. The installer's `AppId` never changes; Windows matches upgrades by it.
- Windows has no Nix: its release build uses rustup and MSVC. `docs/PACKAGING.md` says how to check a change with zig and Wine.

## ffmpeg

The server's ffmpeg is a release of [GodTamIt/ffmpeg-builds](https://github.com/GodTamIt/ffmpeg-builds), a separate public repository whose `README.md` and `AGENTS.md` say how builds are made, which libraries update themselves, and how to change the build. NoFlex never compiles ffmpeg.

- **`ffmpeg/prebuilt.lock` is the pinned release's `manifest.toml`, as published.** Only `cargo xtask ffmpeg-lock [<tag>]` writes it; `release.yml`'s `check` fails if it lacks a build for any target.
- **`ffmpeg/ffmpeg.toml` lists what NoFlex needs from a build**: each Rust target's build name, and the encoders, filters and muxers the transcoder, trickplay and thumbnails ask for. `cargo xtask ffmpeg-verify` checks a build against it, as `bundle` does wherever it can run the build.
- **Whatever NoFlex starts relying on goes into ffmpeg-builds' `ffmpeg.toml` too** (`[required]` or the target's lists), so its CI refuses a release that drops it.
- **Its NVENC headers set NoFlex's Nvidia driver floor**: SDK 12.1, so 530.41 on Linux and 531.61 on Windows. A release that raises them is a decision for NoFlex.
- **Move the pin on its own commit**, `packaging: ship ffmpeg <tag>`, after reading what moved in the release notes and running the tests in the dev shell (`nix develop` takes the new build from the lock). An SVT-AV1 minor version means rerunning [`docs/IMAGE_ENCODING.md`](../docs/IMAGE_ENCODING.md)'s comparison.
- **Every install runs the pinned build.** `bundle` fetches it by hash; `flake.nix`'s `packages.ffmpeg` patches it for Nix (falling back to nixpkgs' `ffmpeg-full` only for a system with no build); the container's runtime image (`container/Containerfile.runtime`) holds it beneath the server image.
- **Nix adds to the build what it loads at run time**: nixpkgs' libva, Vulkan loader and libvpl plus `/run/opengl-driver/lib` in its runpath, and `OCL_ICD_VENDORS` pointed at `/run/opengl-driver/etc/OpenCL/vendors` unless set, since its OpenCL loader otherwise reads only `/etc/OpenCL/vendors`.
- **Its source is offered by pointing upstream**: each build's `ffmpeg/SOURCE.txt`, written by ffmpeg-builds, which GPL-3.0 §6(d) allows. If an upstream vanishes while a release still offers a build of it, mirror that repository and add the mirror to those releases' notes.
- **Never delete an ffmpeg-builds release a NoFlex release pins**: the flake can't build without its archive.
