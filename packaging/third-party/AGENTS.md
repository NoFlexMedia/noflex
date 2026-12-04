# third-party

`packaging/third-party/` records third-party code the Flutter apps ship that Flutter's license registry can't see: the native libraries media_kit downloads prebuilt per platform, the iOS libmpv (`packaging/darwin/`), and the Inter font. The record is `apps.toml`; per-library notices are in `notices/`. The code is `backend/xtask/src/third_party.rs`.

| Command                                | Network | What it does                                                                                                                                                                                                                                                                                                                                   |
| -------------------------------------- | ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `cargo xtask third-party check`        | no      | Fails if `flutter/pubspec.lock` pins a different media_kit commit than `media_kit` names, the record names something missing, an iOS or macOS build lists a GPL library, or `flutter/assets/licenses/` differs from what the record generates. `the_record_matches_the_app` runs it, so CI does; the release workflow runs it before building. |
| `cargo xtask third-party sync`         | yes     | Writes `flutter/assets/licenses/`: every text plus `manifest.json`, which `flutter/lib/services/licenses.dart` reads. Never edit those files by hand.                                                                                                                                                                                          |
| `cargo xtask third-party source <out>` | yes     | Gathers each build's scripts and every pinned library source, with a README. The release attaches it as the LGPL's corresponding source. Prints the sha256 of any `url` lacking one.                                                                                                                                                           |

## The record

- `[library.<id>]`: `name`, `license` as SPDX, and its text from exactly one of `notice` (a file in `notices/`, plus the shared `texts` it names), `files` (copied from its first pinned source), or `license_urls` (branch heads, for a library no build pins).
- LGPL and Apache libraries get a `notice` naming their holders and the license this build uses. mpv's own `Copyright` describes its GPL default, not our `-Dgpl=false` build.
- `[build.<id>]`: the `platforms` it ships on, its `source` (the build's scripts and patches, also corresponding source), and a `[[build.<id>.library]]` per library with `version`, plus `url` and `sha256` when the build pins it.
- `url` is the archive the build fetched, or the same version's release tarball when it cloned a tag. Never a GitLab generated archive: its hash isn't stable.
- Each library has one text across platforms, from the first build (in name order) that pins its source.
- **Windows has no exact source** for most libraries: media_kit's Windows libmpv builds them from branch heads, so `source` can only name them.

## When media_kit moves

`check` fails naming the new commit. Reading other projects' build scripts is judgment, not code:

1. Set `media_kit` to the commit `flutter/pubspec.lock` resolves.
2. Find each platform package's pinned build in media_kit at that commit: `MPV_XCFRAMEWORKS_VERSION` in `libs/macos/…/Makefile`, the jar URLs in `libs/android/…/build.gradle`, `LIBMPV_URL` and `MIMALLOC_URL` in the Windows and Linux `CMakeLists.txt`. Unchanged pins need nothing.
3. Read each changed build at its new tag and record what ships:
   - **macOS:** the frameworks in media_kit's `Package.swift`, matched to libmpv-darwin-build's `packages.lock.nix`, whose `url` and `sha256` copy across as is.
   - **Android:** mpv's dependency tree for the flavor (`dep_*` in `include/depinfo.sh`, without `ENCODERS_GPL`), at those versions; `include/download-deps.sh` names the repositories.
   - **Windows:** the DLL itself, since the build floats: mpv's `List of enabled features` (`strings libmpv-2.dll`), FFmpeg's flags in `packages/ffmpeg.cmake`, and what each links in `packages/*.cmake`.
4. Keep the flavors LGPL: mpv with `-Dgpl=false`, FFmpeg without `--enable-gpl`. `check` sees only the SPDX ids you write, so a GPL flavor recorded as LGPL passes.
5. Run `source <dir>` for any new `sha256`, then `sync`, and commit the record and `flutter/assets/licenses/` together.
