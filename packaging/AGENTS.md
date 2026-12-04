# Packaging

`packaging/` is what turns the source into what people install, and the pins behind it. [`docs/PACKAGING.md`](../docs/PACKAGING.md) is the operator's view; `cargo xtask` (in `backend/xtask/`) runs everything here.

## Layout

```
darwin/          # the iOS app's libmpv: mpv-build at a pin, built LGPL, as Mpv.xcframework
ffmpeg/          # ffmpeg.toml and the pipeline behind `cargo xtask ffmpeg-build`
flutter/build.sh # one Flutter target into dist/, as the release workflow runs it
linux/           # the systemd unit, account and config every Linux bundle carries; nfpm.yaml for .deb and .rpm
container/       # the image around the Linux bundles, and compose.yaml for the docs
windows/         # the Inno Setup installer and installer.sh, which compiles it
macos/           # the server bundle on Apple Silicon
smoke/           # what every bundle has to pass on its own platform
third-party/     # apps.toml and notices/: third-party code the apps ship
model.toml, onnxruntime.toml  # what a server bundle downloads, by hash
```

## The server's installs

- **Configure the server in its config file, not its environment,** wherever an operator can edit it: a `NOFLEX_*` variable outranks the file, so a unit that sets one silently overrides what's written there. The container is the exception, as its paths are fixed.
- **Every `NOFLEX_*` variable in `nix/`, `linux/`, `container/` and `windows/` must be one the server reads.** `packaging_sets_only_variables_the_server_reads` in noflex-server's `config.rs` fails otherwise, which is the bug that left the NixOS module's settings ignored. That includes comments, so don't name a variable for anything else there.
- Linux bundles install to `/opt/noflex`; the unit, the packages and the docs all assume it.
- Port 28793 is in the installer's firewall rule and Start menu link, the container's `EXPOSE` and compose file, and each config: change them together with the server's default.
- `.sh` files stay LF (`.gitattributes`), since Windows runners run them in Git Bash.
- Windows: Inno Setup **6** (`is-6_7_4`, by hash in `release.yml`). 7's compiler calls itself non-commercial. The installer's `AppId` never changes; Windows matches upgrades by it.
- Windows has no Nix: its release build uses rustup and MSVC. `docs/PACKAGING.md` says how to check a change with zig and Wine instead.

## The iOS app's libmpv

iOS doesn't use media_kit's frameworks. It needs mpv's AVFoundation video output, for picture-in-picture, background playback and HDR, and that lives in [edde746/mpv-build](https://github.com/edde746/mpv-build)'s Apple patch series. `darwin/` builds it from source at `mpv-build.pin`, with GPL off, into one dynamic `Mpv.xcframework`. `flutter/packages/noflex_video_ios` vends it under media_kit's package name, so media_kit loads it unchanged. macOS still uses media_kit's frameworks.

| Script | What it does |
| --- | --- |
| `build-libmpv.sh` | Fetches the pin into `dist/mpv-build/<commit>`, applies our patches and runs its `make build platform=ios,isimulator`. Needs Xcode with the iOS SDK, Homebrew and rustup (`brew install rustup`); it brews the rest. About an hour from cold. |
| `package-mpv-framework.sh` | Links each slice's static libraries into one dylib that exports only `mpv_*`, wraps it as `Mpv.xcframework` with mpv-build's license folder, minus the GPL texts and LuaJIT's, and writes a zip and its sha256. Rebuilds don't reproduce the bytes, so only a published zip is ever fetched. |
| `check-mpv-framework.sh` | Checks the exports and that only system libraries are linked, then runs `mpv-smoke.c` in an iPhone Simulator. That confirms the AVFoundation outputs, `-Dgpl=false` and the decoders, and plays `flutter/assets/decoder-probes/`. |
| `libmpv-key.sh` | Twelve hex digits over what decides the build: the pin, `patches/`, and the build and package scripts. The release carrying a build is `libmpv-ios-<key>`. |
| `fetch-mpv-framework.sh` | Puts this tree's framework next to the plugin's `Package.swift`: the `libmpv-ios-<key>` release, checked against its checksum and attested provenance, or a zip it's given. It does nothing if that build is already there. |

Nothing about a build is committed except its inputs: `Package.swift` takes whatever framework is next to it. `just app libmpv-ios` fetches this tree's, and `packaging/flutter/build.sh ios` does too. `just release libmpv-ios` builds, checks and installs one here instead.

- **Never `make build use-prebuilt`**, and never use mpv-build's published binaries: they're built GPL. mpv-build compiles mpv, FFmpeg, libass and SpatialAudioBridge itself and fetches everything else as prebuilt zips from `mpvkit/*-build` releases, all LGPL or permissive.
- **GPL off** is `patches/0001-build-lgpl.patch`: mpv `-Dgpl=false`, and FFmpeg without `--enable-gpl` or `--enable-version3`. No library we link needs version3, so FFmpeg stays LGPL-2.1-or-later. On iOS this costs FFmpeg's `delogo` filter and nothing in mpv: its GPL-only features are cdda, dvbin, dvdnav, jack, oss, caca, direct3d and x11. The deinterlacers the ivtc patch uses (`fieldmatch`, `decimate`, `bwdif`, `yadif`) are LGPL.
- **`patches/mpv/9001-…`** is ours and goes after the Apple series. vo_avfoundation waits on the main thread while it sets up and reshapes its layer, and Flutter runs Dart there, so a synchronous call from media_kit would deadlock. The patch lets a main thread that's waiting inside libmpv run that work itself. `flutter/AGENTS.md` has the app's side.
- zlib, libxml2, libiconv and ICU are the SDK's. The packager supplies `.pc` files for the first two, as mpv-build finds them through Homebrew's macOS shims.

### Publishing a build

Automatic. The `ios` workflow names the build for every change to `darwin/`. If no `libmpv-ios-<key>` release has it yet, the workflow builds it on `macos-26` (cached by key), checks it in the Simulator and builds the app against it. From `main` it then attaches the zip and its sha256 to that prerelease, with attested build provenance. A pull request builds and checks but doesn't publish. A release tag runs the same workflow before its iOS job, so a tag whose build isn't published yet publishes it first.

Between merging a change to `darwin/` and that run finishing (an hour or two), an iOS build of `main` has nothing to fetch. Build it locally meanwhile, or wait. If what's linked changed, update `[build.ios]` in `third-party/apps.toml` in the same change.

### When mpv-build moves

1. Change the commit in `mpv-build.pin` and rebuild. If `0001-build-lgpl.patch` or `9001` no longer applies, port them.
2. Diff `Sources/BuildScripts/XCFrameworkBuild/main.swift` and `versions.json` between the pins. Look for new GPL switches, new `--enable-lib*` flags and new or moved libraries.
3. Check `mpv-configuration` still says `-Dgpl=false` and FFmpeg's `FFMPEG_LICENSE` says LGPL 2.1 (`check-mpv-framework.sh` and `config.h`). Check what `pkg-config --static --libs mpv` links.
4. Record it in `[build.ios]`: the build's archive at the new pin, each library at the upstream version `versions.json` names, then `source`, `sync` and `check`.

## Third-party code in the apps

Flutter's license registry covers Dart packages and the engine by itself. `third-party/apps.toml` records what it can't see: the native libraries media_kit downloads prebuilt for each platform, iOS's own libmpv, and the Inter font.

| Command | Network | What it does |
| --- | --- | --- |
| `cargo xtask third-party check` | no | Fails if `flutter/pubspec.lock` pins another media_kit commit than `media_kit` names, the record names something missing, an iOS or macOS build lists a GPL library, or `flutter/assets/licenses/` differs from what the record makes. A test (`the_record_matches_the_app`) runs it, so CI does, and the release workflow runs it before building. |
| `cargo xtask third-party sync` | yes | Writes `flutter/assets/licenses/`: every text, and `manifest.json`, which `services/licenses.dart` reads. Never edit those files by hand. |
| `cargo xtask third-party source <out>` | yes | Gathers each build's scripts and every pinned library source, with a README. The release workflow attaches it as the LGPL's corresponding source. Prints the sha256 of any `url` that lacks one. |

### The record

- `[library.<id>]`: `name`, `license` as SPDX, and its text from exactly one of `notice` (a file in `third-party/notices/`, plus the shared `texts` it names), `files` (copied from its first pinned source) or `license_urls` (branch heads, for a library no build pins).
- LGPL and Apache libraries get a `notice`: their holders, and which license this build uses them under. mpv's own `Copyright` file describes its GPL default, not our `-Dgpl=false` build.
- `[build.<id>]`: the `platforms` it ships on, its `source` (the build's scripts and patches, also corresponding source), and a `[[build.<id>.library]]` per library, with `version`, `url` and `sha256` when the build pins it.
- `url` is the archive the build actually fetched, or the same version's release tarball when it cloned a tag. Never a GitLab generated archive: its hash isn't stable.
- One text per library across platforms, from the first build that pins its source, in build name order.

### When media_kit moves

`check` fails naming the new commit. This is reading other projects' build scripts, so it's judgment rather than code:

1. Set `media_kit` to the commit `flutter/pubspec.lock` resolves.
2. Find each platform package's pinned build in media_kit at that commit: `MPV_XCFRAMEWORKS_VERSION` in `libs/macos/…/Makefile`, the jar URLs in `libs/android/…/build.gradle`, `LIBMPV_URL` and `MIMALLOC_URL` in the Windows and Linux `CMakeLists.txt`. Unchanged pins need nothing.
3. Read each changed build at its new tag and record what ships:
   - **macOS:** the frameworks in media_kit's `Package.swift`, matched to libmpv-darwin-build's `packages.lock.nix`, whose `url` and `sha256` copy across as they are.
   - **Android:** mpv's dependency tree for the flavor (`dep_*` in `include/depinfo.sh`, without `ENCODERS_GPL`), at the versions there; `include/download-deps.sh` names the repositories.
   - **Windows:** the DLL itself, since the build floats: mpv's `List of enabled features` (`strings libmpv-2.dll`), FFmpeg's flags in `packages/ffmpeg.cmake`, and what each links in `packages/*.cmake`. Most libraries can't be pinned.
4. Keep the flavors LGPL: mpv with `-Dgpl=false`, FFmpeg without `--enable-gpl`. `check` only sees the SPDX ids you write, so a GPL flavor recorded as LGPL passes it.
5. `source <dir>` for any new `sha256`, then `sync`, and commit the record and `flutter/assets/licenses/` together.

### Gaps

- **mpv-build doesn't hash-pin its prebuilt zips** (`versions.json` marks them `TODO(provenance)`), so an iOS build trusts whatever those GitHub releases serve. The record pins each library's upstream source rather than the zip.
- **Windows has no exact source** for most of its libraries, so `source` can only list them. Building that DLL ourselves from pinned inputs is the fix.
- The server's ffmpeg is offered as source by pointing upstream: `ffmpeg/SOURCE.txt` in each bundle (`ffmpeg::write_source`), which GPL-3.0 §6(d) allows. A dependency script must pin `SCRIPT_REPO` with `SCRIPT_COMMIT` or `SCRIPT_REV`, or the bundle fails. If an upstream vanishes while a release still offers a build of it, mirror that repository under NoFlexMedia and add the mirror to those releases' notes.
