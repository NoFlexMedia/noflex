<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Image encoding

What the server encodes pictures as, and the measurements behind the choice. Today that's JPEG artwork, since TVs have to show it. The AVIF results are kept for photo libraries, which won't come to the TV app: [For photos](#for-photos) covers what changes when the pictures are the media.

Measured 2026-12-04 on an AMD Threadripper PRO 5955WX (16 cores, AVX2), one encode per core.

## What ships

- **Every JPEG the server writes is jpegli's encoder**, through zenjpeg (`noflex_core::jpeg`), progressive 4:4:4. That covers resized artwork (`?w=`/`?h=` renders of a JPEG, quality 80), generated movie art and profile pictures (quality 85), episode thumbnails and trickplay sheets (85). At quality 80 it scores SSIMULACRA2 78–80, against 78 for the `image` crate at its default 75, in 82–90% of the bytes.
- **ffmpeg hands frames over as RGB**, not as JPEG: a PPM on stdout, converted from the matrix the frame is tagged with, chroma interpolated at full resolution (`TO_RGB` in `noflex-server/src/subprocess.rs`). HDR sources are tone-mapped to SDR first, as movie art always was: a 100-tile sheet of a 4K HDR10 film took 4% more CPU for it, beside decoding. See [Frames from video](#frames-from-video).
- **zenjpeg, not C++ jpegli:** it scored within a point of C++ jpegli on every set, at the same speed. It's pure Rust, so it builds under `cargo zigbuild` (the Linux bundles), MSVC and macOS as it is. The `jpegli` crate's C++ build broke the zig link, and needs CMake everywhere. It's AGPL-3.0-only, like the server.
- **No AVIF artwork:** TVs can't count on decoding it.
  - The TV app's renderer decodes on Skia under tvOS, which has no AVIF decoder.
  - Tizen before 2022 and webOS before webOS 22 run Chromium too old for AVIF.
  - Fire OS's WebView and RDK builds older than WPE 2.40 are unknown or lack it.
  - Google's Cast documentation lists no AVIF.
- **SVT-AV1 is v4.3.1 everywhere**, for AV1 transcodes: the release ffmpeg's pin (`packaging/ffmpeg/pipeline/scripts.d/50-svtav1.sh`), and an override of nixpkgs' 4.1.0 for `ffmpeg-full` in `flake.nix`.

## Method

- **Corpus.** 10 posters (TMDb originals 680–1000 px wide, rendered at 480 px) and 14 backdrops and stills (1920–3840 px, rendered at 1280 px) from `just demo`'s films. 12 photos from Wikimedia Commons' featured pictures, CC0 and CC BY-SA, 3–6k px across landscapes, people, animals, architecture and plants, rendered at 512 and 2048 px on the long edge. All renders went through the server's own resize (image-rs, Lanczos3).
- **Encoders.**
  - image-rs 0.25.9 `JpegEncoder`: baseline 4:2:2 with the standard Huffman tables. This is the server's JPEG.
  - jpegli (google/jpegli `c7d342c`) through `cjpegli`, at its default 4:4:4 and at 4:2:0.
  - The `jpegli` crate 0.1.0 (libjxl 0.10.2's jpegli, C++) and zenjpeg 0.8.4 (Rust), progressive 4:4:4, in process.
  - SVT-AV1 v4.3.1 in ffmpeg 9.0, built from the commit the pipeline pins, writing `-f avif` from rgb24 as the server does. SVT-AV1 4.1.0 (nixpkgs) was timed for comparison.
- **Decoding** was done as browsers do it: libjpeg-turbo's `djpeg`, and libavif 1.4.2's `avifdec` (dav1d), which reads the colour box.
- **Score.** SSIMULACRA2 2.1 against the render. About 90 is visually lossless, 80 very high, 70 high and 50 medium.
- **Size at equal quality.** Each encoder was swept over its quality knob (CRF 2–50, JPEG quality 50–99). For each image, the bytes needed to reach a score were interpolated on log bytes. The table gives the geometric mean of their ratio to image-rs JPEG at the same score.
- **CPU** is the encoding process's user+sys time on one thread (`lp=1`). Encoder speeds come from `SvtAv1EncApp`, run one at a time.

## Results

### Size at equal quality

Percent of image-rs JPEG's bytes at the same SSIMULACRA2. A dash means most images never reach that score.

| Encoder | Set | @75 | @80 | @85 | @90 |
| --- | --- | --- | --- | --- | --- |
| jpegli 4:4:4 | posters | 82% | 84% | 85% | 85% |
| | backdrops | 77% | 81% | 85% | 88% |
| | photos 512 | 82% | 85% | 85% | 84% |
| | photos 2048 | 77% | 81% | 87% | 88% |
| AVIF preset 6 | posters | 57% | 59% | 67% | 91% (6 of 10) |
| | backdrops | 55% | 61% | 69% | 92% (11 of 14) |
| | photos 512 | 65% | 77% | 72% | – (7 of 12) |
| | photos 2048 | 57% | 64% | 73% | – (5 of 12) |
| AVIF preset 8 | posters | 63% | 65% | 72% | 93% |
| | backdrops | 60% | 66% | 73% | 94% |
| | photos 512 | 69% | 76% | 76% | – |
| | photos 2048 | 60% | 68% | 76% | – |

- C++ jpegli, the `jpegli` crate and zenjpeg land within a point or two of each other everywhere: zenjpeg is 83/84/85/86% on posters, 78/82/86/91% on backdrops, 83/85/86/83% and 78/81/87/83% on photos. All encode as fast as the `image` crate in process, 23–29 ms/MP.
- AVIF's lead is widest at the qualities artwork and previews use, and gone by 90. SVT-AV1 encodes only 4:2:0, so chroma caps what it can reach: even at CRF 2, half the photos stop below 90, the lowest at 83.
- jpegli 4:2:0 is a few points smaller than 4:4:4 up to 80. Past that it's no better, and fewer images reach 90.

### Tune and bit depth (preset 6)

- `tune=3` (IQ) is the smallest: 55–65% of JPEG at 75, against 62–71% for `tune=0` and `tune=1`, which made identical files. `tune=4` (MS-SSIM) is within a point of IQ.
- 10-bit is 1–2 points smaller than 8-bit at the same score, for about 10% more CPU. It also avoids banding in skies and gradients.
- Neither tune 0 nor tune 1 reached 85 even at CRF 15, so they aren't usable for high-quality stills.

### Presets

Size at SSIMULACRA2 80, against the encoder's CPU per megapixel (4.3.1, one thread):

| Preset | Size @80, posters / backdrops / photos 2048 | CPU ms/MP, poster / photo 2048 |
| --- | --- | --- |
| 2 | 54% / 57% / 60% | about 3,600 / 3,000 (whole ffmpeg run, under load) |
| 4 | 56% / 58% / 62% | 609 / 499 |
| 6 | 59% / 61% / 64% | 191 / 143 |
| 8 | 65% / 66% / 66% | 74 / 48 |
| 10 | 69% / 68% / 69% | 57 / 36 |

Preset 6 is the knee. Preset 4 saves another 3% for three times the CPU; preset 8 costs about 5% for 40% of it. A picture made once and served many times wants preset 6; bulk ingest may want 8.

### SVT-AV1 4.3.1 against 4.1.0

Encoder alone, CRF 24, IQ, one thread, the same y4m input:

| Preset | Less CPU with 4.3.1 | Bytes, 4.3.1 / 4.1.0 |
| --- | --- | --- |
| 4 | −4% to +4% | 0.985–0.992 |
| 6 | 14–19% | 0.993–0.994 |
| 8 | 13–16% | 0.979–0.996 |
| 10 | 16–24% | 0.991–0.999 |

### Where a render's time goes

| Step | Poster 480 | Backdrop 1280 | Photo → 512 | Photo → 2048 |
| --- | --- | --- | --- | --- |
| image-rs decode of the source | 7 ms | 32 ms | 116 ms | 115 ms |
| Lanczos3 resize | 25 ms | 87 ms | 148 ms | 279 ms |
| AVIF, preset 6, one thread (wall) | 79 ms | 167 ms | 43 ms | 349 ms |
| AVIF, preset 6, four threads (wall) | 56 ms | 92 ms | 36 ms | 151 ms |
| image-rs JPEG | 8 ms | 21 ms | 4 ms | 63 ms |
| jpegli (crate) q80 | 9 ms | 22 ms | 4 ms | 74 ms |

- Encoding through ffmpeg adds its start-up to every picture: 10 ms for a lean build, 120 ms for nixpkgs' `ffmpeg-full`, which loads about 300 libraries. That's more than a poster's encode.
- More threads halve a large picture's wall time and do nothing for a poster's. Encodes made on request should use one thread each, since a page of them fills the cores on its own.

### The shipped setting against before

| Set | Before: `image` crate q75 | jpegli (zenjpeg) q80 | Size | For reference: AVIF preset 6, CRF 24 |
| --- | --- | --- | --- | --- |
| posters | 78.7, 59.5 KiB | 80.2, 53.6 KiB | 90% | 80.2, 40.2 KiB |
| backdrops | 77.6, 121.2 KiB | 78.2, 100.0 KiB | 82% | 79.5, 84.4 KiB |
| photos 512 | 78.0, 37.4 KiB | 79.1, 33.7 KiB | 89% | 79.4, 28.5 KiB |
| photos 2048 | 77.6, 457.1 KiB | 78.7, 401.0 KiB | 84% | 79.3, 326.3 KiB |

Each cell is the mean SSIMULACRA2 score and mean size. The jpegli column was measured with the `jpegli` crate, which zenjpeg matches within a point. jpegli at q75 would be 71–80% of before's bytes but score 1–2 points under it; q85 would match before's bytes for 3–4 points more.

### Frames from video

Episode thumbnails (640 px, one frame) and trickplay sheets (10×10 tiles of 160 px) used to be ffmpeg's `mjpeg` at `-q:v 3`, and movie art grabbed its frame as a `-q:v 2` JPEG before rendering it. Measured on 12 stills and 6 sheets from six Person of Interest episodes (1080p AV1, untagged), each encoder fed the same RGB frame:

| | ffmpeg `-q:v 3` | zenjpeg, same score | zenjpeg as shipped |
| --- | --- | --- | --- |
| thumbnails | 83.1, 23 KiB | q83, 87% of the bytes | q85: 84.1, 21 KiB |
| trickplay sheets | 83.9, 350 KiB | q89, 95% of the bytes | q85: 80.9, 281 KiB |

A sheet is all tile edges, where jpegli's encoder saves little at equal quality, so sheets take 3 points less for 80% of the bytes: tiles are 160 px glimpses while scrubbing. zenjpeg takes 4 ms for a thumbnail and 30 ms for a sheet, against seconds of decoding.

Two more things changed the path itself, both measured on stills re-encoded as BT.709-tagged 10-bit:

- **The colour was wrong.** ffmpeg's JPEG keeps the source's BT.709 YUV, but a JPEG decoder reads BT.601: pure red came out as 232, 0, 0, and the stills lost 3–5 points before compression. ffmpeg's conversion to RGB reads the tag. Untagged sources are taken as BT.601 either way, which was already the case.
- **Chroma has to be interpolated at full resolution.** The default RGB conversion scored 87–89; `full_chroma_int` with `accurate_rnd` scored 95–97.

## For photos

What the numbers say for a library of photographs:

- **Thumbnails and previews should be AVIF**, at SSIMULACRA2 75–85: CRF 30 down to about 15. They come in at 55–75% of JPEG's bytes.
- **Never re-encode an original, and don't use AVIF for full-quality views.** Near 90, SVT-AV1's 4:2:0 output is no smaller than JPEG, and many photos can't get there at all. Serve the original, or use jpegli (4:4:4), or a 4:4:4 AVIF encoder (libaom) if a full-size derivative is needed.
- **Bulk ingest is CPU-bound, so weigh preset 8.** A 2048 px preview takes 0.35 s of CPU at preset 6 and 0.11 s at preset 8, for 4–5% more bytes. That's about 10 or 3 core-hours per 100,000 photos.
- **Decoding and resizing cost more than encoding.** For a 512 px thumbnail of a 12 MP photo, image-rs spends 116 ms decoding and 148 ms resizing, against 43 ms for the AVIF encode. Scale in the DCT domain while decoding (libjpeg-turbo's `scale_denom`) and use a SIMD resizer before tuning the encoder.
- **Per-picture ffmpeg start-up adds up**: 10–120 ms each, depending on the build. At photo volumes, link libSVT-AV1 in process or keep one ffmpeg running.
- **Clients have to decode it first.** Flutter's engine has no AVIF decoder of its own: iOS needs 16, macOS 13, Windows an optional extension, Linux nothing, and Android 12's path probably mangles 10-bit. A package (`avif_native`, libavif and dav1d) covers every platform, but its Android build isn't 16 KB-page aligned, which Play requires. Browsers decode it through `<img>` and ask for it in `Accept`.

## Rerunning

The harness was throwaway scripts around the tools above. To repeat it:

1. Render each source as the server does, and write PNG and PPM references.
2. Encode each reference with every setting: rgb24 in for ffmpeg, PPM for `cjpegli`, and image-rs's `JpegEncoder` in process.
3. Decode with `djpeg` or `avifdec --depth 8`, then score with `ssimulacra2 <reference> <decoded>`.
4. Compare sizes at equal scores, not at equal knobs: CRF and JPEG quality mean different things for each encoder, and for each image.

Rerun before changing a `JPEG_QUALITY` (`images.rs`, `episode_thumbs.rs`, `trickplay.rs` and `movie_art.rs` in `noflex-server/src`), the JPEG encoder, or, for photos, the AVIF settings, or when SVT-AV1 moves a minor version.
