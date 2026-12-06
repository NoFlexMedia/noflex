<!-- SPDX-License-Identifier: AGPL-3.0-only -->

# Image encoding

What the server encodes pictures as, and the measurements behind it. Artwork is JPEG because TVs must show it; the AVIF results apply to photo libraries, which the TV app doesn't show ([For photos](#for-photos)).

Measured 2026-12-04 on an AMD Threadripper PRO 5955WX (16 cores, AVX2), one encode per core.

## What ships

- **Every JPEG the server writes comes from jpegli's encoder**, through zenjpeg (`noflex_core::jpeg`), progressive 4:4:4. Quality (`JPEG_QUALITY`) is 80 for resized artwork (`?w=`/`?h=` renders of a JPEG, `images.rs`), and 85 for generated movie art (`movie_art.rs`), episode thumbnails (`episode_thumbs.rs`), trickplay sheets (`trickplay.rs`) and profile pictures (`PICTURE_QUALITY` in `noflex-graphql/src/profile.rs`). At 80 it scores SSIMULACRA2 78–80, against 78 for the `image` crate at its default 75, in 82–90% of the bytes.
- **zenjpeg, not C++ jpegli.** It scores within a point of C++ jpegli on every set at the same speed, and it's pure Rust, so it builds under `cargo zigbuild` (the Linux bundles), MSVC and macOS. The `jpegli` crate's C++ build breaks the zig link and needs CMake everywhere. zenjpeg is AGPL-3.0-only, like the server.
- **ffmpeg hands video frames over as RGB, never JPEG**: a PPM on stdout, converted from the frame's tagged matrix with chroma interpolated at full resolution (`TO_RGB` in `noflex-server/src/subprocess.rs`). See [Frames from video](#frames-from-video).
- **HDR frames are tone-mapped to SDR first.** For a 100-tile sheet of a 4K HDR10 film that costs 4% more CPU, beside decoding.
- **No AVIF artwork**, because TVs can't all decode it:
  - The TV app renders with Skia under tvOS, which has no AVIF decoder.
  - Tizen before 2022 and webOS before webOS 22 run Chromium too old for AVIF.
  - Fire OS's WebView and RDK builds older than WPE 2.40 lack it or aren't known to have it.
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

The storage saver keeps a photo as an AVIF copy in place of its original (`noflex-server/src/photos/encode.rs`). Measured 2026-12-05 on the same machine, under load from other builds, against 8 photos from Wikimedia Commons' quality images (CC0 and CC BY-SA, 10–16 MP; an aircraft, a concert, food, a portrait, plants, stonework, an orchard, a snake), each capped at 4608 px and scored against its decoded JPEG.

- **Setting: SVT-AV1 4.3.1 through the pinned ffmpeg, preset 6, CRF 14, `tune=3` (IQ, which needs `avif=1`'s all-intra coding), 10-bit 4:2:0, capped at 16 MP.** The picture is turned upright first.
- **ffmpeg writes bare AV1 (`-f obu`) to a pipe, and `noflex_photos::avif` writes the AVIF around it**, laid out as libavif lays one out. ffmpeg's AVIF muxer seeks in its output, which only a file allows, and writes no metadata. The original's EXIF (orientation reset to 1), XMP and ICC profile go in as items and a `colr`. The picture is the same bitstream ffmpeg's muxer wrapped, so sizes and scores below hold; the container is 14 bytes smaller.
- **A gain map is carried** where the original has one: an Ultra HDR JPEG's (ISO 21496-1 APP2, else `hdrgm` XMP), a HEIF's or AVIF's `tmap`, or Apple's earlier auxiliary map, recoded to ISO 21496-1 (`noflex_photos::gainmap`). It's decoded, turned and shrunk as the photo is, and encoded as an 8-bit 4:2:0 AV1 item at the same CRF, under a `tmap` item with the original's metadata. A map that can't be read or encoded is left out and the copy is SDR.
  - Checked with libavif 1.4.2: a libultrahdr Ultra HDR JPEG's map comes back from `avifgainmaputil extractgainmap` at 54 dB PSNR against the original map turned as the photo is; a libavif AVIF with a 4:4:4 map keeps identical metadata, its map at 39 dB, and its tone-mapped HDR rendition at 45 dB against the source's own.
  - A map costs what its pixels do: 2.4 KB for a 320x240 synthetic one.
- **A still past 150 MP or 256 MiB keeps its original** (`MAX_DECODE_PIXELS`, `MAX_DECODE_BYTES` in `noflex-server/src/photos/still.rs`). ffmpeg's peak making a copy is 730 MB for a 48 MP JPEG and 870 MB for 144 MP, mostly SVT-AV1's; decoding alone is the input plus about 2 bytes a pixel. For pictures, a JPEG decodes at a fraction of its size (`-lowres`): 73 MB peak for a 144 MP JPEG's preview against 290 MB whole.

| Preset | CRF | Mean SSIMULACRA2 | Lowest | Mean size | Size of the JPEG | CPU per photo, one thread |
| ------ | --- | ---------------- | ------ | --------- | ---------------- | ------------------------- |
| 6      | 6   | 88.1             | 82.6   | 3.50 MB   | 60%              | 3.1 s                     |
| 6      | 10  | 86.8             | 81.8   | 2.55 MB   | 45%              | 3.0 s                     |
| 6      | 14  | 85.2             | 80.6   | 1.94 MB   | 35%              | 2.8 s                     |
| 6      | 18  | 83.1             | 79.4   | 1.56 MB   | 27%              | 2.7 s                     |
| 6      | 22  | 81.0             | 78.2   | 1.29 MB   | 22%              | 2.4 s                     |
| 8      | 12  | 85.8             | 81.0   | 2.22 MB   | 40%              | 1.2 s                     |
| 8      | 14  | 84.9             | 80.3   | 1.99 MB   | 35%              | 1.1 s                     |

- CRF 14 is where the mean reaches 85. The lowest scorer (a Canon frame of fine foliage) gains little from lower CRFs, which only grow everything else.
- A whole 12 MP run, decode and conversion included, takes about 1 s of wall time and 3.2 s of CPU with ffmpeg's default threads. ffmpeg's own start-up is 10 ms of that, which is why the copy is made by the pinned ffmpeg rather than libavif in process.
- Preset 8 is 3% larger at the same CRF for 40% of the CPU; it's the setting to weigh for bulk imports.
- Thumbnails (CRF 30) and previews (CRF 24) use preset 8: they're remade freely and seen small.

## Optimized videos

The storage saver's copy of a video, which is also what browsers play when they can't play the original (`noflex-server/src/photos/video.rs`). Measured 2026-12-06 on the same machine, under load from other builds, with the pinned ffmpeg 9.0.3 and SVT-AV1 4.3.1.

- **Corpus.** Six of Xiph's test sequences (natural camera video, uncompressed): five 1080p50 clips of 150 frames (crowd_run, park_joy, ducks_take_off, old_town_cross, in_to_tree) and Netflix's Boat, 4K60 10-bit, 60 frames cropped to 3840x2160. Each was made into a phone's original as a phone's hardware encoder would: x265 `fast`, one pass at a bit rate (12 Mb/s for 1080p50 and 50 Mb/s for 4K60, as an iPhone's 1080p60 and 4K60 HEVC, about 0.1 bits a pixel), and again at half, double and four times that. A second set was made with x264 `fast` at 12–100 Mb/s, as phones' "most compatible" H.264.
- **Score.** SSIMULACRA2 2.1 on every 10th frame, as RGB through ffmpeg's `full_chroma_int` conversion, against the decoded original: the copy replaces it, so that's the reference. Against the uncompressed source too, to see what re-encoding adds to what the phone already lost. VMAF (nixpkgs' ffmpeg, `vmaf_v0.6.1`, the pinned build has no libvmaf) sat at 97–100 for every setting below and told them apart no better than size did.
- **Setting: SVT-AV1 preset 6, CRF 20, `tune=0` (visual quality), 10-bit 4:2:0, a keyframe every 2 s, capped at 0.8 of the source's bit rate (`mbr`).** Turned upright, HDR kept (HLG or PQ, BT.2020, mastering metadata), frame rate and timestamps kept (`-fps_mode passthrough`, 240 fps slow motion included). AAC is copied; ALAC or anything else becomes Opus at 80 kb/s a channel. Apple's QuickTime keys (when and where) carry over. Dolby Vision's dynamic metadata is dropped, leaving the HLG it's built on; ffmpeg's encoder adds none of its own.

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

- **AV1 is never copied**, and **H.264 or VP9 below 0.3 bits a pixel** isn't either (`COPY_FROM_BPP`): browsers play them, and a copy wouldn't come out small enough to stand in.
- **HEVC is always copied**, as Firefox and Chrome without a hardware decoder can't play it. Capping the copy at 0.8 of the source's bit rate keeps a copy made for browsers alone from growing past its original; that cap rarely binds on a copy small enough to stand in.
- **A copy stands in for its original only at two thirds of its size or less**; otherwise the original is kept beside it for good, whatever the library keeps. Phones' video mostly keeps its original: the storage saver shrinks generously recorded video (100 Mb/s 4K, H.264 at high bit rates, screen recordings), and leaves the rest as it was shot.

Rerun this before changing `VIDEO_CRF` or its neighbours, and when SVT-AV1 moves a minor version: make the originals from Xiph's sequences with x265 and x264 at phones' bit rates, encode each with the server's own arguments (`video::copy_args`), take every 10th frame of both as PNG through `scale=flags=accurate_rnd+full_chroma_int,format=rgb24`, and score them with `ssimulacra2`.

## Rerunning

Rerun before changing a `JPEG_QUALITY` or `PICTURE_QUALITY`, the JPEG encoder, or the AVIF settings for photos (`STILL_CRF` and its neighbours in `noflex-server/src/photos/encode.rs`), and when SVT-AV1 moves a minor version. There is no committed harness; script these steps around the tools above:

1. Render each source as the server does, and write PNG and PPM references.
2. Encode each reference with every setting: rgb24 into ffmpeg, PPM into `cjpegli`, and the in-process encoders directly.
3. Decode with `djpeg` or `avifdec --depth 8`, then score with `ssimulacra2 <reference> <decoded>`.
4. Compare sizes at equal scores, never at equal knobs: CRF and JPEG quality mean different things for each encoder and each image.
