# third-party

`packaging/third-party/` records third-party code the Flutter apps ship that Flutter's license registry can't see: each platform's libmpv from [libmpv-builds](../libmpv/AGENTS.md) and the libraries linked into it, Windows' ANGLE, PDFium, CwlCatchException (voice input's Apple side, fetched by Swift Package Manager), and the Inter font. The record is `apps.toml`, with per-library notices in `notices/`; the code is `backend/xtask/src/third_party.rs`.

- `cargo xtask third-party check` (offline) fails when `packaging/libmpv/prebuilt.lock` pins a different libmpv-builds tag than `libmpv` names or a build's source isn't that release's corresponding source, the record names something missing, an iOS or macOS build lists a GPL library, or `flutter/assets/licenses/` differs from what the record generates. CI runs it through `the_record_matches_the_app`.
- `cargo xtask third-party sync` writes `flutter/assets/licenses/`, which the app reads. Never edit those files by hand.
- `cargo xtask third-party source <out>` gathers every build's source and pinned library source, each archive once, which the release attaches as the LGPL's corresponding source. It prints the sha256 of any `url` lacking one.

## The record

`apps.toml`'s comments describe its fields.

- **Each platform's libmpv build is one libmpv-builds release asset**, with the release's `libmpv-corresponding-source.tar.gz` as its `source`: libmpv-builds' scripts and patches, ffmpeg-builds' at the SDK's tag, and every library at the revision built.
- LGPL and Apache libraries get a `notice` naming their holders and the license this build uses. mpv's own `Copyright` describes its GPL default, not the `-Dgpl=false` build.
- A library's `url` is that version's release tarball, or GitHub's archive of the tag where there's none. Never a GitLab generated archive: its hash isn't stable.
- **ANGLE has no exact source**: media_kit's `ANGLE.7z` is a hand build, so the record names what its DLLs report and pins nothing.
- **PDFium is a binary release too**: pdfrx's `pdfium_dart` and `pdfium_flutter` name the release they download (`pdfiumRelease`, the podspec's `PDFIUM_URL`). When a pdfrx upgrade moves it, set `build.pdfium`'s version and rebuild `notices/pdfium.txt` from that release's `licenses/`.

## When the libmpv pin moves

`check` fails naming the new tag. Reading another project's release is judgment, not code:

1. Set `libmpv` to the tag, and every libmpv build's `source` to the release's `libmpv-corresponding-source.tar.gz` and its sha256 in `prebuilt.lock`.
2. Read what each asset links: its `notices/<target>/SOURCE.txt` names mpv's libraries and the FFmpeg SDK's, which differ by platform and sometimes by architecture. The SDK's `sdk/build.sh` in ffmpeg-builds says which FFmpeg features each platform enables.
3. Record each library at its new version, with its release tarball's `url`. Check the tarball's files match the tree in the corresponding source before taking its hash.
4. **Keep the flavors LGPL**: mpv with `-Dgpl=false`, FFmpeg without `--enable-gpl`, LGPL-3.0 where it's built with `--enable-version3` (OpenSSL), LGPL-2.1 elsewhere. `check` sees only the SPDX ids you write, so a GPL flavor recorded as LGPL passes.
5. Run `source <dir>` for any new `sha256`, then `sync`, and commit the record and `flutter/assets/licenses/` together.
