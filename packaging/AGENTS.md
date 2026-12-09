# Packaging

`packaging/` turns the source into what people install, and holds the pins behind it. [`docs/PACKAGING.md`](../docs/PACKAGING.md) is the operator's view; `cargo xtask` (`backend/xtask/`) runs everything here.

## Layout

```
ffmpeg/          # prebuilt.lock (the pinned ffmpeg build) and ffmpeg.toml (what NoFlex needs from it)
libmpv/          # prebuilt.lock (the pinned libmpv-builds release the apps play through) — see libmpv/AGENTS.md
flutter/build.sh # one Flutter target into dist/, as the release workflow runs it
linux/           # systemd unit, sysusers account and config every Linux bundle carries; nfpm.yaml for .deb and .rpm
container/       # the image around the Linux bundles, and compose.yaml for the docs
windows/         # the Inno Setup installer and installer.sh, which compiles it
macos/           # the Apple Silicon server bundle's build and linkage check
smoke/           # what every bundle must pass on its own platform
third-party/     # apps.toml and notices/: third-party code the apps ship — see third-party/AGENTS.md
model.toml, onnxruntime.toml  # what a server bundle downloads, by hash
photo-models.toml # Photos' models and GeoNames, by hash; geonames/derive.awk makes places.tsv
music-models.toml # music's sound model, by hash
```

## Rules

- **Configure the server in its config file, not its environment**, wherever an operator can edit it: a `NOFLEX_*` variable silently outranks the file. The container is the exception, since its paths are fixed.
- **Every `NOFLEX_*` name in `nix/`, `linux/`, `container/` and `windows/`, comments included, must be one the server reads**; `packaging_sets_only_variables_the_server_reads` in `noflex-server/src/config.rs` enforces it.
- Linux bundles install to `/opt/noflex`; the unit, the packages and the docs all assume it.
- Port 28793 is in the installer, the container and each config: change them together with the server's default.
- **Photos' models are pinned one `[[model]]` per dir in `photo-models.toml`**, each with its license. The dir name is the model's name in the analysis worker, so a new export gets a new dir. Never change a pinned file's hash under the same dir: a server trusts a file it downloaded by the hash it was stamped with.
- **Music's models are pinned the same way in `music-models.toml`**: the dir is the namespace every sonic vector is stored under, so a new export gets a new dir and every track is heard again.
- **The server compiles `photo-models.toml`, `music-models.toml` and `model.toml` in and downloads their models when first needed** (`noflex-server/src/models/`), so release bundles and the flake's `assets` carry only the embedding model and the gazetteer. `build.rs` reads them from here, or from `NOFLEX_MODEL_PINS` in the Nix build, which sees only `backend/`. Every `base_url` is on a host `models/fetch.rs`'s `PINNED_HOSTS` allows; a test fails otherwise.
- `redistribute = false` (KP-RPE, whose weights follow WebFace12M's research-only terms) means the server downloads the model only once an administrator accepts its terms; `model-fetch` and the flake's `photos-face-model` still fetch it for an operator. `photos-models`, `music-models` and `assets-offline` (the module's `offlineModels`) are the redistributable ones, for servers that can't download.
- **GeoNames republishes at fixed URLs, so its pin is an Internet Archive snapshot.** `geonames/derive.awk` turns it into `places.tsv` for both `model-fetch` and the flake, under `LC_ALL=C`; a change to the script changes `places_sha256`, which is also the flake's fixed-output hash.
- Windows has no Nix: its release build uses rustup and MSVC. `docs/PACKAGING.md` says how to check a change with zig and Wine.

## ffmpeg

The server's ffmpeg is a release of [GodTamIt/ffmpeg-builds](https://github.com/GodTamIt/ffmpeg-builds), a separate public repository whose `README.md` and `AGENTS.md` say how builds are made and changed. NoFlex never compiles ffmpeg.

- **Every install runs the pinned build**: bundles, the container's runtime image, the Nix package and the dev shell, so tests see what ships.
- **`ffmpeg/prebuilt.lock` is the pinned release's `manifest.toml`, as published.** Only `cargo xtask ffmpeg-lock [<tag>]` writes it.
- **`ffmpeg/ffmpeg.toml` lists what NoFlex needs from a build**, which `cargo xtask ffmpeg-verify` (and `bundle`) checks. Whatever NoFlex starts relying on goes into ffmpeg-builds' `ffmpeg.toml` too, so its CI refuses a release that drops it.
- **Its NVENC headers set NoFlex's Nvidia driver floor**: SDK 12.1, so 530.41 on Linux and 531.61 on Windows. A release that raises them is a decision for NoFlex.
- **Move the pin on its own commit**, `packaging: ship ffmpeg <tag>`, after reading the release notes and running the tests in the dev shell. A new SVT-AV1 minor version means rerunning [`docs/IMAGE_ENCODING.md`](../docs/IMAGE_ENCODING.md)'s comparison.
- **Its source is offered by pointing upstream** (each build's `ffmpeg/SOURCE.txt`, under GPL-3.0 §6(d)). If an upstream vanishes while a release still offers a build of it, mirror it and add the mirror to those releases' notes.
- **Never delete an ffmpeg-builds release a NoFlex release pins**: the flake can't build without it.
