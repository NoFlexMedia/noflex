# third-party

`packaging/third-party/` records third-party code the Flutter apps ship that Flutter's license registry can't see: the native libraries behind media_kit on each platform, and the Inter font. The record is `apps.toml`, with per-library notices in `notices/`; the code is `backend/xtask/src/third_party.rs`.

- `cargo xtask third-party check` (offline) fails when `flutter/pubspec.lock` pins a different media_kit commit than `media_kit` names, the record names something missing, an iOS or macOS build lists a GPL library, or `flutter/assets/licenses/` differs from what the record generates. CI runs it through `the_record_matches_the_app`.
- `cargo xtask third-party sync` writes `flutter/assets/licenses/`, which the app reads. Never edit those files by hand.
- `cargo xtask third-party source <out>` gathers every build's scripts and pinned library source, which the release attaches as the LGPL's corresponding source. It prints the sha256 of any `url` lacking one.

## The record

`apps.toml`'s comments describe its fields.

- LGPL and Apache libraries get a `notice` naming their holders and the license this build uses. mpv's own `Copyright` describes its GPL default, not our `-Dgpl=false` build.
- A library's `url` is the archive the build fetched, or that version's release tarball when it cloned a tag. Never a GitLab generated archive: its hash isn't stable.
- **Windows has no exact source** for most libraries: media_kit's Windows libmpv builds them from branch heads, so `source` can only name them.

## When media_kit moves

`check` fails naming the new commit. Reading other projects' build scripts is judgment, not code:

1. Set `media_kit` to the commit `flutter/pubspec.lock` resolves.
2. Find each platform package's pinned build in media_kit at that commit: `MPV_XCFRAMEWORKS_VERSION` in `libs/macos/…/Makefile`, the jar URLs in `libs/android/…/build.gradle`, `LIBMPV_URL` and `MIMALLOC_URL` in the Windows and Linux `CMakeLists.txt`. Unchanged pins need nothing.
3. Read each changed build at its new tag and record what ships:
   - **macOS:** the frameworks in media_kit's `Package.swift`, matched to libmpv-darwin-build's `packages.lock.nix`, whose `url` and `sha256` copy across as is.
   - **Android:** mpv's dependency tree for the flavor (`dep_*` in `include/depinfo.sh`, without `ENCODERS_GPL`), at those versions; `include/download-deps.sh` names the repositories.
   - **Windows:** the DLL itself, since the build floats: mpv's `List of enabled features` (`strings libmpv-2.dll`), FFmpeg's flags in `packages/ffmpeg.cmake`, and what each links in `packages/*.cmake`.
4. **Keep the flavors LGPL**: mpv with `-Dgpl=false`, FFmpeg without `--enable-gpl`. `check` sees only the SPDX ids you write, so a GPL flavor recorded as LGPL passes.
5. Run `source <dir>` for any new `sha256`, then `sync`, and commit the record and `flutter/assets/licenses/` together.
