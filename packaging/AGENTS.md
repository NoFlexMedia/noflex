# Packaging

`packaging/` turns the source into what people install, and holds the pins behind it. [`docs/PACKAGING.md`](../docs/PACKAGING.md) is the operator's view; `cargo xtask` (`backend/xtask/`) runs everything here.

## Layout

```
darwin/          # the iOS app's libmpv, built LGPL as Mpv.xcframework — see darwin/AGENTS.md
ffmpeg/          # ffmpeg.toml and the pipeline behind `cargo xtask ffmpeg-build`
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
- **The server's ffmpeg source is offered by pointing upstream**: each bundle's `ffmpeg/SOURCE.txt` (`ffmpeg::write_source`), which GPL-3.0 §6(d) allows. Every `pipeline/scripts.d` script must set `SCRIPT_REPO` with `SCRIPT_COMMIT` (or `SCRIPT_REV` for SVN), or the bundle fails. If an upstream vanishes while a release still offers a build of it, mirror that repository under NoFlexMedia and add the mirror to those releases' notes.
- The NVENC headers' SDK in `ffmpeg/pipeline/scripts.d/50-ffnvcodec.sh` sets the oldest supported Nvidia driver; `ffmpeg/ffmpeg.toml` explains the choice. Raise it only for a feature the transcoder passes to ffmpeg.
