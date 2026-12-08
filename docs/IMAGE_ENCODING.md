<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Image encoding

What the server encodes pictures as, and the measurements behind it. Artwork is JPEG because TVs must show it; the AVIF results apply to photo libraries, which the TV app doesn't show ([For photos](#for-photos)).

Measured 2026-12-04 on an AMD Threadripper PRO 5955WX (16 cores, AVX2), one encode per core.

## What ships

- **Every JPEG the server writes comes from jpegli's encoder**, through zenjpeg (`noflex_core::jpeg`), progressive 4:4:4. Quality (`JPEG_QUALITY`) is 80 for resized artwork (`?w=`/`?h=` renders of a JPEG, `images.rs`), and 85 for generated movie art (`movie_art.rs`), episode thumbnails (`episode_thumbs.rs`), trickplay sheets (`trickplay.rs`) and profile pictures (`PICTURE_QUALITY` in `noflex-graphql/src/profile.rs`). At 80 it scores SSIMULACRA2 78–80, against 78 for the `image` crate at its default 75, in 82–90% of the bytes.
- **The storage saver's JPEG copies are zenjpeg's too**, progressive 4:4:4 at 92 ([Optimized photos](#optimized-photos)).
- **zenjpeg, not C++ jpegli.** It scores within a point of C++ jpegli on every set at the same speed, and it's pure Rust, so it builds under `cargo zigbuild` (the Linux bundles), MSVC and macOS. The `jpegli` crate's C++ build breaks the zig link and needs CMake everywhere. zenjpeg is AGPL-3.0-only, like the server.
- **ffmpeg hands video frames over as RGB, never JPEG**: a PPM on stdout, converted from the frame's tagged matrix with chroma interpolated at full resolution (`TO_RGB` in `noflex-server/src/subprocess.rs`). See [Frames from video](#frames-from-video).
- **HDR frames are tone-mapped to SDR first.** For a 100-tile sheet of a 4K HDR10 film that costs 4% more CPU, beside decoding.
- **No AVIF artwork**, because TVs can't all decode it:
  - Older LG webOS releases run Chromium too old for AVIF.
  - AVIF can't be assumed in the WebView on older Android TV or Fire TV devices.
  - Google's Cast documentation lists no AVIF.
- **SVT-AV1 is the pinned ffmpeg build's everywhere**, for AV1 transcodes: v4.3.1 when this was measured. ffmpeg-builds tracks SVT-AV1's newest 4.x release and the dev shell runs the pinned build, so `packaging/ffmpeg/prebuilt.lock`'s `[components]` says which ships.

## Method

- **Corpus.** 10 posters (TMDb originals 680–1000 px wide, rendered at 480 px) and 14 backdrops and stills (1920–3840 px, rendered at 1280 px) from `just demo`'s films. 12 photos from Wikimedia Commons' featured pictures (CC0 and CC BY-SA, 3–6k px; landscapes, people, animals, architecture, plants), rendered at 512 and 2048 px on the long edge. Every render goes through the server's own resize (image-rs, Lanczos3).
- **Encoders.**
  - image-rs 0.25.9 `JpegEncoder`: baseline 4:2:2, standard Huffman tables.
  - jpegli (google/jpegli `c7d342c`) through `cjpegli`, at its default 4:4:4 and at 4:2:0.
  - The `jpegli` crate 0.1.0 (libjxl 0.10.2's jpegli, C++) and zenjpeg 0.8.4 (Rust), progressive 4:4:4, in process.
  - SVT-AV1 v4.3.1 in ffmpeg 9.0, built from the pipeline's pinned commit, writing `-f avif` from rgb24. SVT-AV1 4.1.0 (nixpkgs) for comparison.
- **Decoding** as browsers do: libjpeg-turbo's `djpeg`, and libavif 1.4.2's `avifdec` (dav1d), which reads the colour box.
- **Score.** SSIMULACRA2 2.1 against the render: about 90 is visually lossless, 80 very high, 70 high, 50 medium.
- **Size at equal quality.** Sweep each encoder's quality knob (CRF 2–50, JPEG quality 50–99), interpolate per image the bytes needed to reach a score on log bytes, and take the geometric mean of the ratio to image-rs JPEG at that score.
- **CPU** is the encoding process's user+sys time on one thread (`lp=1`). Encoder speeds come from `SvtAv1EncApp`, run one at a time.

## Results

### Size at equal quality

Percent of image-rs JPEG's bytes at the same SSIMULACRA2. A dash means most images never reach that score.

| Encoder       | Set         | @75 | @80 | @85 | @90            |
| ------------- | ----------- | --- | --- | --- | -------------- |
| jpegli 4:4:4  | posters     | 82% | 84% | 85% | 85%            |
|               | backdrops   | 77% | 81% | 85% | 88%            |
|               | photos 512  | 82% | 85% | 85% | 84%            |
|               | photos 2048 | 77% | 81% | 87% | 88%            |
| AVIF preset 6 | posters     | 57% | 59% | 67% | 91% (6 of 10)  |
|               | backdrops   | 55% | 61% | 69% | 92% (11 of 14) |
|               | photos 512  | 65% | 77% | 72% | – (7 of 12)    |
|               | photos 2048 | 57% | 64% | 73% | – (5 of 12)    |
| AVIF preset 8 | posters     | 63% | 65% | 72% | 93%            |
|               | backdrops   | 60% | 66% | 73% | 94%            |
|               | photos 512  | 69% | 76% | 76% | –              |
|               | photos 2048 | 60% | 68% | 76% | –              |

- C++ jpegli, the `jpegli` crate and zenjpeg land within a point or two of each other. zenjpeg is 83/84/85/86% on posters, 78/82/86/91% on backdrops, 83/85/86/83% on photos 512 and 78/81/87/83% on photos 2048. All encode as fast as the `image` crate in process, 23–29 ms/MP.
- AVIF's lead is widest at the qualities artwork and previews use, and gone by 90. SVT-AV1 encodes only 4:2:0, which caps its quality: even at CRF 2, half the photos stop below 90, the lowest at 83.
- jpegli 4:2:0 is a few points smaller than 4:4:4 up to 80; past that it's no smaller, and fewer images reach 90.

### Tune and bit depth (AVIF preset 6)

- `tune=3` (IQ) is smallest: 55–65% of JPEG at 75, against 62–71% for `tune=0` and `tune=1` (which produce identical files). `tune=4` (MS-SSIM) is within a point of IQ.
- Tunes 0 and 1 never reach 85, even at CRF 15.
- 10-bit is 1–2 points smaller than 8-bit at the same score for about 10% more CPU, and avoids banding in skies and gradients.

### Presets

Size at SSIMULACRA2 80 against encoder CPU per megapixel (SVT-AV1 4.3.1, one thread):

| Preset | Size @80, posters / backdrops / photos 2048 | CPU ms/MP, poster / photo 2048                     |
| ------ | ------------------------------------------- | -------------------------------------------------- |
| 2      | 54% / 57% / 60%                             | about 3,600 / 3,000 (whole ffmpeg run, under load) |
| 4      | 56% / 58% / 62%                             | 609 / 499                                          |
| 6      | 59% / 61% / 64%                             | 191 / 143                                          |
| 8      | 65% / 66% / 66%                             | 74 / 48                                            |
| 10     | 69% / 68% / 69%                             | 57 / 36                                            |

Preset 6 is the knee: preset 4 saves another 3% for three times the CPU, and preset 8 costs about 5% for 40% of it.

### SVT-AV1 4.3.1 against 4.1.0

Encoder alone, CRF 24, IQ, one thread, the same y4m input:

| Preset | Less CPU with 4.3.1 | Bytes, 4.3.1 / 4.1.0 |
| ------ | ------------------- | -------------------- |
| 4      | −4% to +4%          | 0.985–0.992          |
| 6      | 14–19%              | 0.993–0.994          |
| 8      | 13–16%              | 0.979–0.996          |
| 10     | 16–24%              | 0.991–0.999          |

### Where a render's time goes

| Step                                | Poster 480 | Backdrop 1280 | Photo → 512 | Photo → 2048 |
| ----------------------------------- | ---------- | ------------- | ----------- | ------------ |
| image-rs decode of the source       | 7 ms       | 32 ms         | 116 ms      | 115 ms       |
| Lanczos3 resize                     | 25 ms      | 87 ms         | 148 ms      | 279 ms       |
| AVIF, preset 6, one thread (wall)   | 79 ms      | 167 ms        | 43 ms       | 349 ms       |
| AVIF, preset 6, four threads (wall) | 56 ms      | 92 ms         | 36 ms       | 151 ms       |
| image-rs JPEG                       | 8 ms       | 21 ms         | 4 ms        | 63 ms        |
| jpegli (crate) q80                  | 9 ms       | 22 ms         | 4 ms        | 74 ms        |

- ffmpeg start-up adds 10 ms per picture for a lean build and 120 ms for nixpkgs' `ffmpeg-full`, which loads about 300 libraries: more than a poster's encode.
- More threads halve a large picture's wall time and do nothing for a poster's. Give each on-request encode one thread; a page of them fills the cores.

### Shipped setting against the `image` crate

Mean SSIMULACRA2 and mean size. The jpegli column used the `jpegli` crate, which zenjpeg matches within a point.

| Set         | `image` crate q75 | jpegli q80      | Size | AVIF preset 6, CRF 24 |
| ----------- | ----------------- | --------------- | ---- | --------------------- |
| posters     | 78.7, 59.5 KiB    | 80.2, 53.6 KiB  | 90%  | 80.2, 40.2 KiB        |
| backdrops   | 77.6, 121.2 KiB   | 78.2, 100.0 KiB | 82%  | 79.5, 84.4 KiB        |
| photos 512  | 78.0, 37.4 KiB    | 79.1, 33.7 KiB  | 89%  | 79.4, 28.5 KiB        |
| photos 2048 | 77.6, 457.1 KiB   | 78.7, 401.0 KiB | 84%  | 79.3, 326.3 KiB       |

jpegli q75 would be 71–80% of the `image` crate's bytes but score 1–2 points under it; q85 would match its bytes for 3–4 points more.

### Frames from video

12 episode thumbnails (640 px, one frame) and 6 trickplay sheets (10×10 tiles of 160 px) from six Person of Interest episodes (1080p AV1, untagged), each encoder fed the same RGB frame. The baseline is ffmpeg's `mjpeg` at `-q:v 3`:

|                  | ffmpeg `-q:v 3` | zenjpeg, same score   | zenjpeg q85   |
| ---------------- | --------------- | --------------------- | ------------- |
| thumbnails       | 83.1, 23 KiB    | q83, 87% of the bytes | 84.1, 21 KiB  |
| trickplay sheets | 83.9, 350 KiB   | q89, 95% of the bytes | 80.9, 281 KiB |

- A sheet is all tile edges, where jpegli saves little at equal quality. Sheets ship 3 points lower for 80% of the bytes, since tiles are 160 px glimpses while scrubbing.
- zenjpeg takes 4 ms for a thumbnail and 30 ms for a sheet, against seconds of decoding.

Two findings on stills re-encoded as BT.709-tagged 10-bit set the path:

- **ffmpeg's JPEG gets colour wrong.** It keeps the source's BT.709 YUV, but JPEG decoders read BT.601: pure red comes out as 232, 0, 0, and stills lose 3–5 points before compression. ffmpeg's conversion to RGB reads the tag. Untagged sources are taken as BT.601 either way.
- **Chroma must be interpolated at full resolution.** The default RGB conversion scores 87–89; `full_chroma_int` with `accurate_rnd` scores 95–97.

## For photos

What the measurements mean for a library of photographs:

- **Thumbnails and previews: AVIF** at SSIMULACRA2 75–85 (CRF 30 down to about 15), 55–75% of JPEG's bytes.
- **Never re-encode an original, and don't use AVIF for full-quality views.** Near 90, SVT-AV1's 4:2:0 is no smaller than JPEG, and many photos can't reach it. Serve the original; for a full-size derivative use jpegli 4:4:4 or a 4:4:4 AVIF encoder (libaom).
- **Weigh preset 8 for bulk ingest**, which is CPU-bound. A 2048 px preview takes 0.35 s of CPU at preset 6 and 0.11 s at preset 8 for 4–5% more bytes: about 10 or 3 core-hours per 100,000 photos.
- **Decoding and resizing cost more than encoding.** For a 512 px thumbnail of a 12 MP photo, image-rs spends 116 ms decoding and 148 ms resizing against 43 ms for the AVIF encode. Scale in the DCT domain while decoding (libjpeg-turbo's `scale_denom`) and use a SIMD resizer before tuning the encoder.
- **Avoid per-picture ffmpeg start-up** (10–120 ms each): link libSVT-AV1 in process or keep one ffmpeg running.
- **Flutter has no AVIF decoder of its own.** The platform decoder needs iOS 16, macOS 13, Android 12, or an optional extension on Windows; Linux has none. `avif_native` (libavif and dav1d) covers every platform, but its Android build isn't 16 KB-page aligned, which Play requires. Browsers decode it in `<img>` and ask for it in `Accept`.

## Optimized photos

The storage saver keeps a photo as a copy in place of its original once the grace period ends (`noflex-server/src/photos/`: `optimize.rs` runs it, `saver.rs` decides, `avif.rs` and `jpeg_copy.rs` make the copies). A library chooses the copies' format, AVIF (the default) or JPEG, and their largest size: 16, 24, 50 (the default) or 100 MP, or every pixel. A change applies to copies made from then on; copies are never made again from copies.

Measured 2026-12-06 on the same machine, sharing it with other builds, with the committed harness ([Rerunning](#rerunning)): 26 photos from Wikimedia Commons (CC0, public domain, CC BY and CC BY-SA). Ten phone photos (Pixel 7 and 8 Pro, Galaxy S23 Ultra, iPhone 15 Pro; 12 to 124 MP), fourteen from cameras (20 to 99 MP: wildlife, portraits, night, ISO 6400, food, macro, a sunset sky, a studio shell, interiors, architecture) and two PNGs. Each is decoded and shrunk to 50 MP as copies are, and every copy is scored against that with SSIMULACRA2, decoded as browsers decode it.

### What a copy is made with

| Setting | Mean SSIMULACRA2 | Lowest | Bits a pixel | Of the original | CPU s/MP |
| --- | --- | --- | --- | --- | --- |
| AVIF p6 CRF 4 | 87.6 | 84.2 | 2.46 | 81% | 0.34 |
| AVIF p6 CRF 6 | 87.2 | 83.9 | 1.89 | 62% | 0.32 |
| AVIF p6 CRF 8 | 86.6 | 83.6 | 1.58 | 53% | 0.31 |
| AVIF p6 CRF 10 | 86.1 | 83.3 | 1.37 | 46% | 0.30 |
| **AVIF p6 CRF 12** | **85.3** | **82.5** | **1.16** | **39%** | **0.29** |
| AVIF p6 CRF 14 | 84.4 | 81.7 | 1.02 | 34% | 0.27 |
| AVIF p4 CRF 6 | 87.1 | 83.9 | 1.89 | 62% | 0.96 |
| AVIF p8 CRF 6 | 87.2 | 83.9 | 1.92 | 64% | 0.15 |
| JPEG 4:4:4 q88 | 83.4 | 80.5 | 1.12 | 38% | 0.03 |
| JPEG 4:4:4 q90 | 84.7 | 81.8 | 1.25 | 42% | 0.03 |
| **JPEG 4:4:4 q92** | **85.9** | **82.8** | **1.44** | **49%** | **0.03** |
| JPEG 4:4:4 q94 | 87.1 | 84.0 | 1.70 | 57% | 0.03 |
| JPEG 4:4:4 q96 | 88.2 | 85.1 | 2.05 | 68% | 0.03 |
| JPEG 4:2:0 q92 | 84.7 | 81.5 | 1.22 | 41% | 0.02 |
| JPEG 4:2:0 q94 | 86.2 | 83.1 | 1.43 | 48% | 0.02 |
| JPEG 4:2:0 q96 | 87.6 | 84.6 | 1.75 | 58% | 0.02 |

CPU is the encoder's: ffmpeg's whole run for AVIF, decoding included, and zenjpeg alone for JPEG, whose ffmpeg decode adds about what AVIF's run spends decoding.

Sizes at equal quality, each photo's JPEG bytes interpolated (on log bytes) to the score its AVIF copy got, then the geometric mean:

| Against AVIF p6 at | Its mean score | JPEG 4:4:4 | JPEG 4:2:0 |
| --- | --- | --- | --- |
| CRF 12 | 85.3 | 117% (26 photos) | 116% (24) |
| CRF 6 | 87.2 | 90% (24) | 84% (18) |

- **At about 87 and above, zenjpeg's JPEG is the same size as SVT-AV1's AVIF or smaller, and about 10 times faster.** SVT-AV1 encodes only 4:2:0, which caps it: CRF 4 reaches a mean of 87.6 for 30% more bytes than CRF 6, and a mean of 88 isn't reachable.
- **So AVIF's default sits at about 85, by the user's choice, where it's clearly smaller**: a sixth smaller than JPEG at the same score.
- **AVIF: SVT-AV1 4.3.1, preset 6, CRF 12, `tune=3` (IQ), 10-bit 4:2:0** (`STILL_CRF`, `STILL_PRESET` in `encode.rs`): a mean of 85.3, every photo at least 82.5, 1.16 bits a pixel. CRF 14 drops the mean under 85 and the lowest under 82 for 12% fewer bytes.
- **Preset 6, not 8**: preset 8 is 1.6% larger at the same CRF for 46% of the CPU, and storage is kept for good while CPU is spent once. Preset 4 buys nothing for three times the CPU. A 50 MP copy takes about 15 s of CPU at preset 6.
- **JPEG: zenjpeg q92, progressive 4:4:4** (`STILL_JPEG_QUALITY`, `STILL_JPEG_CHROMA` in `jpeg_copy.rs`), the first setting at or above AVIF's mean and lowest score: 85.9 and 82.8, 1.44 bits a pixel. 4:2:0 is within a point of 4:4:4 at equal scores, so it stays 4:4:4, which keeps red edges.
- **4:4:4 AVIF needs libaom**, which the pinned ffmpeg doesn't build: SVT-AV1 encodes 4:2:0 alone. libavif 1.4.2 with libaom 3.15.2 (speed 6, `tune=iq`, 10-bit) on 8 of the photos, against JPEG 4:4:4: 4:4:4 is 87% at 86 and 94% at 88, 4:2:0 86% and 89%. So libaom is about 10% smaller than SVT-AV1 there, its 4:4:4 no smaller than its own 4:2:0, and it takes about 1 s of CPU a megapixel on one thread, three times SVT-AV1's. Not worth a second encoder in the ffmpeg build.

### What a copy carries

- **The original's EXIF (orientation reset to 1), XMP and ICC profile**, the picture turned upright first. An AVIF copy carries them as items and a `colr`, laid out as libavif lays one out: ffmpeg writes bare AV1 (`-f obu`) to a pipe and `noflex_photos::avif` writes the AVIF, as ffmpeg's AVIF muxer seeks in its output. A JPEG copy carries them as APP1 and APP2 segments, its XMP without what describes the original's layout (`noflex_photos::strip::without_layout`: a container directory, a motion photo's clip, a gain map's XMP and the orientation), which would point readers at parts the copy doesn't have. EXIF or XMP too long for one JPEG segment is left out.
- **A gain map, where the original has one**: an Ultra HDR JPEG's (ISO 21496-1 APP2, else `hdrgm` XMP), a HEIF's or AVIF's `tmap`, or Apple's earlier auxiliary map, recoded to ISO 21496-1 (`noflex_photos::gainmap`), decoded, turned and shrunk as the photo is.
  - In an AVIF copy, an 8-bit 4:2:0 AV1 item at the copy's CRF, under a `tmap` item with the original's metadata. Checked with libavif 1.4.2: a libultrahdr Ultra HDR JPEG's map comes back from `avifgainmaputil extractgainmap` at 54 dB PSNR against the original map turned as the photo is; a libavif AVIF with a 4:4:4 map keeps identical metadata, its map at 39 dB, and its tone-mapped HDR rendition at 45 dB against the source's own.
  - In a JPEG copy, Ultra HDR's ISO 21496-1 form: the map as a second JPEG at the copy's quality, listed in an MPF index, its metadata in an APP2 segment, and the photo naming the standard in one of its own. No `hdrgm` XMP is written, so readers of only that (Android 14) show the copy SDR; Android 15, Chrome and Apple's read ISO 21496-1.
  - A map that can't be read or encoded is left out, and the copy is SDR.
- **No transparency.** A picture with any pixel short of opaque (checked on a copy shrunk to a megapixel, so a speck that averages away doesn't count) keeps its original, whatever the format: the AVIF writer keeps no alpha item, and JPEG has none.

### When a photo keeps its original

Copying is worth it only when the copy saves more than re-encoding loses, which is never the case for some photos. Why a photo kept its original is recorded (`photo_assets.kept_original`) and shown in its details.

- **A RAW (DNG, ProRAW, CR3, NEF, ARW and the rest) is never copied nor discarded**, alone or beside its JPEG, whose own copy is made as any JPEG's: ffmpeg reads only the picture in front of the sensor data, and the sensor data is why it was kept.
- **Animations, stills whose parts couldn't all be read, and stills past 150 MP or 256 MiB** keep theirs, as before.
- **A photo past the cap is always copied, shrunk to it**, whatever the rules below say, its own format and compressed as it may be.
- **HEIC, HEIF, JPEG XL and TIFF are always converted** (`saver::needs_converting`): Safari and Apple's own systems alone show HEIC, Safari alone JPEG XL, and almost nothing TIFF. A copy that comes out much larger than its original is made again a step lower (AVIF CRF 14 or JPEG q88: a mean of 84.4 and 83.4) and kept if that comes within the limit; otherwise the original stays. The limit is 1.25 times for AVIF (`MAX_GROWTH_AVIF`) and 2 for JPEG (`MAX_GROWTH_JPEG`), since JPEG takes a sixth more than AVIF for the same picture and a HEIC is compressed as an AVIF is.
- Anything else within the cap keeps its original when:
  - **it's already in the copy's format** (a JPEG in a library keeping JPEG, an AVIF in one keeping AVIF), which counts as optimized: there's no copy and nothing is discarded;
  - **it has at most 0.9 bits a pixel of the copy for AVIF, 1.25 for JPEG** (`COMPACT_BPP_AVIF`, `COMPACT_BPP_JPEG`), judged before anything is decoded;
  - **its copy saves less than 20%** (`MIN_SAVING`).

The thresholds come from the `skip` and `quality` phases. The `skip` phase recompressed the corpus as phones and the web compress (JPEG 4:2:0 q50–92 for AVIF copies, AVIF CRF 20–44 for JPEG copies) and made copies of those at CRF 6 and q94. The figures below scale each copy by what its own photo's CRF 12 or q92 copy took against its CRF 6 or q94 copy in the `quality` phase, rather than encoding everything again:

| Source bits a pixel | AVIF CRF 12 copies | Copy / original, median | Saved 20% | JPEG q92 copies | Copy / original, median |
| --- | --- | --- | --- | --- | --- |
| under 0.5 | 47 | 0.93 | 17 | 66 | 3.53 |
| 0.5–0.9 | 44 | 0.96 | 9 | 22 | 2.29 |
| 0.9–1.25 | 21 | 0.90 | 6 | 11 | 1.63 |
| 1.25 and over | 18 | 0.79 | 10 | 5 | 1.61 |

- **Compact.** The old limit, 1.5 bits a pixel for CRF 6 copies of 1.89, scales with what a copy takes: 0.9 for CRF 12's 1.16, and 1.25 for q92's 1.44. Below 0.9, a typical AVIF copy saves 6%, and 65 of 91 save less than 20%.
- **Saving.** At CRF 12 every one of the 26 original photos saved at least 31% as AVIF: phone photos 31–46%, camera photos and exports 51–95%. A copy saving less than 20% is a recompressed original's, so the cut stays at 20%.
- **Converting.** At CRF 12, 4 of 130 AVIF copies of recompressed originals came out more than 1.25 times the size, all of originals under 0.75 bits a pixel; CRF 14 brings 3 of them within it. A JPEG at q92 is never smaller than a HEIC-like original (1.5 to 6.6 times), and at q88 a median 1.2 to 1.7 times for originals of 0.5 to 1.5 bits a pixel, which 2 times keeps; only the most compressed originals stay as they are.

### Memory

Every decode and copy waits for its share of `DECODE_BUDGET_MB` (`still.rs`, 3 GB), so the workers and on-demand previews can't run out of memory together.

- **SVT-AV1 holds about 100 MB and 30 bytes a pixel of the copy**, beside the decode (the input plus about 3 bytes a pixel of the original): ffmpeg peaks at 0.9 GB making a 16 MP copy of a 99 MP JPEG, 1.1 GB at 24 MP, 1.9 GB at 50 MP and 2.9 GB at 86 MP. Fewer threads hardly help: `lp=2` peaks at 1.5 GB at 50 MP for 60% more wall time.
- **An AVIF copy has at most 88 MP** (`saver::AVIF_MAX_PIXELS`), whatever the cap: ffmpeg's SVT-AV1 wrapper refuses a 10-bit frame past about 89.4 MP ("TU size > 8 raw frame size"), as its packet limit, eight times the raw frame's size, overflows an `int`. "Full resolution" and 100 MP mean 88 MP for AVIF.
- **A JPEG copy is held in this process as RGB while zenjpeg keeps its coefficients**: about 8 bytes a pixel, 390 MB at 50 MP, counted as 9.
- For pictures, a JPEG decodes at a fraction of its size (`-lowres`): 73 MB peak for a 144 MP JPEG's preview against 290 MB whole.

Thumbnails (CRF 30) and previews (CRF 24) use preset 8: they're remade freely and seen small.

## Optimized videos

The storage saver's copy of a video, made only where it may stand in for the original (`noflex-server/src/photos/video.rs`). A video kept as it is that a browser can't decode (HEVC in Firefox, or in Chrome without a hardware decoder) is transcoded live by the stream stack, as a title is. Measured 2026-12-06 on the same machine, under load from other builds, with the pinned ffmpeg 9.0.3 and SVT-AV1 4.3.1.

- **Corpus.** Six of Xiph's test sequences (natural camera video, uncompressed): five 1080p50 clips of 150 frames (crowd_run, park_joy, ducks_take_off, old_town_cross, in_to_tree) and Netflix's Boat, 4K60 10-bit, 60 frames cropped to 3840x2160. Each was made into a phone's original as a phone's hardware encoder would: x265 `fast`, one pass at a bit rate (12 Mb/s for 1080p50 and 50 Mb/s for 4K60, as an iPhone's 1080p60 and 4K60 HEVC, about 0.1 bits a pixel), and again at half, double and four times that. A second set was made with x264 `fast` at 12–100 Mb/s, as phones' "most compatible" H.264.
- **Score.** SSIMULACRA2 2.1 on every 10th frame, as RGB through ffmpeg's `full_chroma_int` conversion, against the decoded original: the copy replaces it, so that's the reference. Against the uncompressed source too, to see what re-encoding adds to what the phone already lost. VMAF (nixpkgs' ffmpeg, `vmaf_v0.6.1`, the pinned build has no libvmaf) sat at 97–100 for every setting below and told them apart no better than size did.
- **Setting: SVT-AV1 preset 6, CRF 20, `tune=0` (visual quality), 10-bit 4:2:0, a keyframe every 2 s, capped at 0.8 of the source's bit rate (`mbr`).** Turned upright, HDR kept (HLG or PQ, BT.2020, mastering metadata), frame rate and each frame's own time kept (`-fps_mode passthrough` with the source's time base, `-enc_time_base:v demux`, so a phone's uneven frames stay uneven; 240 fps slow motion included). AAC is copied; ALAC or anything else becomes Opus at 80 kb/s a channel. Apple's QuickTime keys (when and where) carry over. Dolby Vision's dynamic metadata is dropped, leaving the HLG it's built on; ffmpeg's encoder adds none of its own.

### Quality and size

Against the 12 Mb/s (1080p50) and 50 Mb/s (4K60) HEVC originals, SVT-AV1 preset 6. Size is the copy's as a share of its original (geometric mean), quality the mean SSIMULACRA2 against the original over all clips, the worst clip's mean and the worst frame, and the points lost against the uncompressed source beyond what the original lost:

| Tune | CRF | Size of the original | Mean | Worst clip | Worst frame | Lost against the source | CPU per clip |
| ---- | --- | -------------------- | ---- | ---------- | ----------- | ----------------------- | ------------ |
| VQ   | 16  | 326%                 | 83.8 | 81.2       | 79.6        | 1.2                     | 32 s         |
| VQ   | 20  | 243%                 | 80.6 | 76.4       | 72.5        | 1.7                     | 32 s         |
| VQ   | 24  | 191%                 | 77.9 | 72.4       | 67.7        | 2.4                     | 32 s         |
| VQ   | 28  | 136%                 | 73.3 | 64.7       | 59.8        | 4.1                     | 33 s         |
| VQ   | 32  | 101%                 | 68.8 | 58.2       | 50.3        | 5.9                     | 34 s         |
| PSNR | 20  | 232%                 | 79.8 | 74.8       | 65.6        | 1.8                     | 33 s         |
| PSNR | 24  | 183%                 | 77.0 | 70.7       | 62.6        | 2.6                     | 34 s         |

- **A phone's HEVC can't be made smaller at a quality worth keeping.** At about 0.1 bits a pixel the original is already lossy, and a re-encode that's faithful to it spends bits copying its noise and artifacts: crowd_run's copy is 4.6 times the original at CRF 24. Only CRF 32 reaches the original's size on average, at SSIMULACRA2 69, and the worst clip there is 58.
- The setting this replaces, preset 8 at CRF 30 with SVT-AV1's default PSNR tune, came out at 129% of the originals at a mean of 71.9 (worst frame 58.8): larger and visibly worse.
- VQ against PSNR: the same size within 5%, a point higher on average, and 7 points higher on the worst frames, where PSNR's tune lets fine texture go.
- Preset 4 is 4% smaller than 6 at equal quality for 1.8 times the CPU; preset 8 is 4–5% larger for two thirds of it. A 4K60 copy holds 3.6 GB at preset 6 (1.6 GB for 1080p), whatever SVT-AV1's `lp`.

### When a copy saves space

The copy's size against its original's bits a pixel, at CRF 20. A copy stands in for its original only at two thirds of its size or less:

| Original, 1080p50 HEVC | Bits a pixel | Copies' sizes, easiest to hardest | Copies at two thirds or less |
| ---------------------- | ------------ | --------------------------------- | ---------------------------- |
| 6 Mb/s                 | 0.06         | 161%–900%                         | 0 of 6                       |
| 12 Mb/s                | 0.12         | 96%–581%                          | 0 of 6                       |
| 24 Mb/s                | 0.24         | 67%–340%                          | 1 of 6                       |
| 48 Mb/s                | 0.48         | 50%–190%                          | 1 of 5                       |

The 4K60 Boat (in the first three rows at 25, 50 and 100 Mb/s) came out at 281%, 146% and 73%. As x264, which phones write in their compatibility mode, nothing measured below 0.3 bits a pixel came out under 92%, and at 0.41–0.56 the easier clips came to 62–81%. Content decides more than the bit rate: grain, water and crowds cost AV1 as much as HEVC, and only a smooth scene recorded generously shrinks.

So:

- **Nothing is copied into its own codec or a less efficient one**: AV1 is never re-encoded, and an H.264 copy is never made of HEVC, VP9 or AV1, nor of HDR, which H.264 would flatten.
- **H.264 and VP9, which every browser plays, are copied only from 0.3 bits a pixel** (`COPY_FROM_BPP`; 0.6 for an H.264 copy, `COPY_FROM_BPP_H264`, as H.264 needs about twice AV1's bits), and the copy is kept only at two thirds of its original's size or less. Capping it at 0.8 of the source's bit rate keeps a hard clip from being encoded far past its original only to be thrown away.
- **Anything else is converted**: HEVC, which Firefox and Chrome without a hardware decoder can't play, and older codecs (MJPEG, MPEG-2, MPEG-4, DV, ProRes). The copy is capped at the source's bit rate and kept whenever it's smaller, so a phone's HEVC usually becomes AV1 of about its size: a browser plays it without a live transcode, at the cost of a second generation of loss on the hardest clips, where the cap binds.
- A copy that isn't kept is thrown away and the original kept as it is, whatever the library keeps.
- **A motion photo's or Live Photo's clip gets no copy for browsers either.** A Live Photo's 3 s 1440x1080 HEVC clip took 650–850 ms from `startPhotoPlayback` to its one segment transcoded (H.264 on the CPU of a desktop under a load average of 50, or AV1 on NVENC), against 20 ms to the first bytes played directly; a 30 s 1080x1920 HLG clip took 2 s to its first segment on NVENC, tone-mapped. A copy beside it would cost about 80% of the clip again for every Live Photo, so the web viewer hides the wait instead: it opens the clip's session a quarter second after the photo is shown, so holding it plays at once.

### Encoders and effort

Each library chooses how its copies are made, among what the administrator allows server-wide (Administration → Photos → Videos) and what the server runs (`video::VideoEncoders`): AV1 or H.264, on the graphics hardware the transcoder resolved or on the processor, or no copies at all. One that hasn't chosen gets the first offered of SVT-AV1, hardware AV1, x264, hardware H.264 and originals: the processor first, as its copies are about two thirds the size of the hardware's at the same quality and a background copy has time to spare.

#### Effort

The processor's encoders take an effort, at most the administrator's (Balanced unless raised). Measured 2026-12-07 on 8 s of 1080p24 film (lossless source) pinned to 4 cores, as a small server has, CRF 20 and x264 CRF 18:

| Effort   | SVT-AV1 preset | Time  | Size  | x264 preset | Time   |
| -------- | -------------- | ----- | ----- | ----------- | ------ |
| Quick    | 8              | 4.1 s | +10%  | `veryfast`  | ~3 s   |
| Balanced | 6              | 7.1 s | —     | `medium`    | 8.1 s  |
| Thorough | 4              | 10.8 s | −6.5% | `slower`   | 20.5 s |

Preset 10 was 3.3 s at +15%, and SVT-AV1 warns that presets past 9 are for tooling and may show artifacts, so Quick stops at 8. x264's presets moved its size by under 2% at a CRF: what they buy is quality at that size.

#### Hardware

Hardware runs at its best preset with no effort to choose, 10-bit only for HDR (an 8-bit frame is what each encoder proved at startup), on NVENC, Quick Sync, VAAPI or AMF; VideoToolbox and Media Foundation aren't used. Its quality (`video::hardware_quality`) is set to land where SVT-AV1's CRF 20 and x264's CRF 18 do.

Measured 2026-12-07 on an Arc A380 (BeastieServerV2, iHD, the pinned ffmpeg) with two 8 s 1080p clips, a grainy film and a clean digital series tone-mapped to SDR, from near-lossless x264. SSIMULACRA2 is the mean of four frames against the source, film then series:

| Encoder                  | Setting           | Film | Series | Size against the processor's |
| ------------------------ | ----------------- | ---- | ------ | ---------------------------- |
| SVT-AV1 preset 6         | CRF 20            | 84.6 | 81.2   | —                            |
| VAAPI AV1                | CQP 40            | 84.5 | 80.9   | +61%, +45%                   |
| Quick Sync AV1           | `-q:v` 16         | 84.6 | 81.8   | +67%, +82%                   |
| Quick Sync AV1           | `-q:v` 22         | 83.7 | 80.5   | +42%, +42%                   |
| x264 `medium`            | CRF 18            | 83.1 | 83.5   | —                            |
| VAAPI H.264              | CQP 18            | 84.2 | 82.3   | −1%, +7%                     |
| Quick Sync H.264         | `-q:v` 18         | 84.2 | 82.6   | −16%, −15%                   |

- **A constant quantizer needs about half the AV1 index SVT-AV1's CRF maps to**: CQP 80, the CRF's own base, scored 77.0 and 71.3. It has no adaptive quantization. Quick Sync's `-q:v` raises B-frames' quantizer too, so its 80 scored 68.9 and 63.5.
- **ICQ costs about the same per byte** as a constant quantizer (VAAPI ICQ 20: 85.0 and 83.6 at +53% and +57%), and the iHD driver's AV1 takes CQP, CBR, VBR and ICQ but not QVBR. A constant quantizer is used, as it means the same on every driver.
- Each copy took 0.7–0.9 s for 8 s of 1080p on the Arc beside the server's own load, against 7.1 s on four cores for SVT-AV1.
- An HDR10 clip's copy through `format=p010,hwupload` keeps 10 bits, PQ and BT.2020.
- **Quick Sync needs `ONEVPL_SEARCH_PATH`** pointing at the oneVPL runtime (`/run/opengl-driver/lib` on NixOS), or it can't open a session (MFX error −9); VAAPI needs nothing.
- NVENC's and AMF's settings are from their documented ranges, unmeasured: NVENC couldn't open on the machine at hand.

Rerun this before changing `VIDEO_CRF` or its neighbours, and when SVT-AV1 moves a minor version: make the originals from Xiph's sequences with x265 and x264 at phones' bit rates, encode each with the server's own arguments (`video::copy_args`), take every 10th frame of both as PNG through `scale=flags=accurate_rnd+full_chroma_int,format=rgb24`, and score them with `ssimulacra2`.

### Phones' own video

The Xiph originals above are x265's, which is more efficient than a phone's hardware encoder, so the same check was run on real camera originals, measured 2026-12-06. Fourteen clips published online with their camera metadata intact: Apple's QuickTime make, model and software keys with Core Media's handlers, Android's manufacturer, model and capture rate with MediaMuxer's handlers, and Samsung's `smta` atoms. Each was cut to 5–12 s of whole GOPs by stream copy and encoded with the server's arguments at preset 6, without the bit-rate cap. Size is the copy's video against the original's over the same frames; CPU is seconds a second of video.

| Device, codec           | Picture          | Scene                      | Mb/s | Bits a pixel | CRF 20 | CRF 24 | CRF 24, grain 8 |
| ----------------------- | ---------------- | -------------------------- | ---- | ------------ | ------ | ------ | --------------- |
| iPhone 12, H.264        | 1080p30          | Fast ride, indoor          | 14.8 | 0.24         | 54%    | 42%    | 39%             |
| iPhone 12 Pro Max, HEVC | 4K30 HLG         | Low light, stage           | 38.8 | 0.16         | 45%    | 37%    | 34%             |
| iPhone 17 Pro Max, HEVC | 1080p30 HLG      | Low light, exhibit         | 14.9 | 0.24         | 56%    | 44%    | 40%             |
| Pixel 7a, HEVC          | 4K60             | Daylight, zoomed, grass    | 64.2 | 0.13         | 49%    | 39%    | 33%             |
| Galaxy S24 Ultra, HEVC  | 1080p30          | Indoor, close up           | 13.4 | 0.22         | 41%    | 30%    | 25%             |
| Samsung, H.264          | 1080p30          | Dim indoor                 | 16.8 | 0.27         | 49%    | 35%    | 25%             |
| Pixel 9, HEVC           | 1080p slow-mo    | Dusk, tree                 | 8.1  | 0.13         | 148%   | 115%   | 107%            |
| iPhone 11, HEVC         | 4K24             | Indoor, people             | 13.7 | 0.07         | 157%   | 125%   | 115%            |
| iPhone 13, HEVC         | 4K24 HLG         | Daylight, city view        | 20.2 | 0.10         | 162%   | 126%   | 118%            |
| iPhone 8 Plus, HEVC     | 1080p30          | Low light, concert         | 7.7  | 0.12         | 167%   | 132%   | 107%            |
| Pixel 7 Pro, HEVC       | 1080p30          | Daylight, branches, pan    | 19.9 | 0.32         | 253%   | 199%   | 194%            |
| iPhone 12 Pro, HEVC     | 1080p60 DV 8.4   | Daylight, train            | 13.5 | 0.11         | 292%   | 236%   | 224%            |
| Pixel 6 Pro, HEVC       | 4K30             | Daylight, waterfall        | 42.4 | 0.17         | 318%   | 264%   | 250%            |
| Galaxy A25, HEVC        | 4K30             | Daylight, white water      | 27.8 | 0.11         | 683%   | 569%   | 543%            |

- **Six of fourteen stand in at today's CRF 20**, at 41–56% of their originals, and the same six at CRF 24 or with grain: the rest are 107% and up at every setting. Geometric means are 120% at CRF 20, 95% at CRF 24 and 85% with grain.
- **What a phone already smoothed shrinks.** Low light under the phone's noise reduction, digital zoom and close ups go to half; water, foliage and fine texture cost more than the original, as do the phones' leanest defaults (iPhone 1080p30 at 7.7 Mb/s, a Pixel's slow motion at 8 Mb/s). Codec and bit rate alone don't decide it: the 0.32 bits a pixel of branches doubles, the 0.13 of zoomed grass halves.
- **The six at CRF 20 score VMAF 95.6–99.7** (NEG 91.8–99.0, the 4K model at 4K) against their originals, and side-by-side 1:1 crops of the low-light and close-up clips show no difference by eye.
- **Film grain** (`film-grain=8`, SVT-AV1's own denoise) takes 3–28% off on top of CRF 24, most on noisy and Samsung clips, for 2.3 times the CPU (median), and moves no clip across two thirds. It isn't used.
- **CPU at preset 6**, CRF 20: 5–7 s a second of 1080p30, 11 s of 1080p60, 15–29 s of 4K24–30 and 34 s of 4K60.

`VIDEO_CRF` stays at 20: a higher CRF or grain would shrink the copies that already stand in without letting another one do so.

## Rerunning

Rerun before changing a `JPEG_QUALITY` or `PICTURE_QUALITY`, the JPEG encoder, the storage saver's settings or thresholds (`STILL_CRF` and its neighbours in `noflex-server/src/photos/encode.rs`, `jpeg_copy.rs` and `saver.rs`), and when SVT-AV1 moves a minor version.

The storage saver has a harness, `saver_bench` (`noflex-server/src/photos/saver_bench.rs`), an ignored test running the copies' own picture paths. It fetches its corpus from Wikimedia Commons into `SAVER_BENCH_DIR` the first time, checking each file's licence; never commit the corpus. From `backend/`, in the dev shell:

```sh
nix shell --inputs-from .. nixpkgs#ssimulacra2 nixpkgs#libavif nixpkgs#libjpeg -c \
  env SAVER_BENCH_DIR=/some/scratch cargo test -p noflex-server --lib saver_bench -- --ignored --nocapture
```

Run it in a memory-capped scope (`systemd-run --user --scope -p MemoryMax=20G -p MemorySwapMax=0 -- …`) on a shared machine: SSIMULACRA2 holds 3 to 4 GB scoring a 50 MP photo, so the harness scores two copies at a time, and a photo past 24 MP's one at a time. Rerun only what a change needs: `SAVER_BENCH_ONLY` takes a comma-separated list of settings' labels (`AVIF p6 crf12,JPEG 4:4:4 q92`) and runs those alone.

`SAVER_BENCH_PHASE=quality` (the default) scores every setting in its grid, which reaches past the tables above to CRF 24 and q84, and prints the tables (`out/quality.tsv` has each photo's), about an hour; `skip` writes what the shipped settings' copies save by how compressed their originals were (`out/skip.tsv`; run with `SAVER_BENCH_CAP_MP=24` to halve its time), and `memory` this process's peak as zenjpeg encodes copies of rising size. `SAVER_BENCH_CAP_MP` sets the cap (50).

The other measurements have no harness; script these steps around the tools above:

1. Render each source as the server does, and write PNG and PPM references.
2. Encode each reference with every setting: rgb24 into ffmpeg, PPM into `cjpegli`, and the in-process encoders directly.
3. Decode with `djpeg` or `avifdec --depth 8`, then score with `ssimulacra2 <reference> <decoded>`.
4. Compare sizes at equal scores, never at equal knobs: CRF and JPEG quality mean different things for each encoder and each image.
