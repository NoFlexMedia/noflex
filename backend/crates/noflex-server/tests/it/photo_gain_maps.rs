// SPDX-License-Identifier: AGPL-3.0-only

//! Optimized copies keep a photo's HDR gain map, turned and shrunk with
//! the photo; stills too large to decode safely keep their originals
//! without being decoded; and a motion photo too large to hold whole keeps
//! its clip, or its original where the clip can't be found.

use std::sync::Arc;

use noflex_photos::gainmap::{
    self, GainMapChannel, GainMapMetadata, GainMapPicture, SignedFraction, UnsignedFraction,
};
use noflex_server::photos::{Deriver, Ingest, Optimizer, PhotoKeys};
use noflex_storage::PhotoFileOrigin;
use time::{Duration, OffsetDateTime};

use super::{photo_saver::upload, photos::fixture};

/// Whether the ffmpeg on hand encodes AV1 with SVT-AV1.
fn encodes_av1() -> bool {
    let ok = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "encoder=libsvtav1"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("SVT"));
    if !ok {
        eprintln!("skipped: no ffmpeg with SVT-AV1");
    }
    ok
}

fn jpeg(image: image::DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
        .encode_image(&image)
        .expect("jpeg");
    out
}

/// `jpeg` with `segments` added after its JFIF header.
fn with_segments(jpeg: &[u8], segments: &[(u8, Vec<u8>)]) -> Vec<u8> {
    let at = 4 + usize::from(u16::from_be_bytes([jpeg[4], jpeg[5]]));
    let mut out = jpeg[..at].to_vec();
    for (marker, body) in segments {
        out.extend_from_slice(&[0xFF, *marker]);
        out.extend_from_slice(&u16::try_from(body.len() + 2).expect("short").to_be_bytes());
        out.extend_from_slice(body);
    }
    out.extend_from_slice(&jpeg[at..]);
    out
}

/// EXIF saying the picture is shown turned a quarter clockwise.
fn exif_turned() -> Vec<u8> {
    let mut tiff = b"Exif\0\0MM\0\x2A\0\0\0\x08".to_vec();
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&0x0112u16.to_be_bytes());
    tiff.extend_from_slice(&3u16.to_be_bytes());
    tiff.extend_from_slice(&1u32.to_be_bytes());
    tiff.extend_from_slice(&[0, 6, 0, 0]);
    tiff.extend_from_slice(&0u32.to_be_bytes());
    tiff
}

/// An MPF index listing the primary picture and one of `len` bytes at
/// `offset` from the index's TIFF header.
fn mpf(len: u32, offset: u32) -> Vec<u8> {
    let mut tiff = b"MPF\0II*\0\x08\0\0\0".to_vec();
    tiff.extend_from_slice(&1u16.to_le_bytes());
    tiff.extend_from_slice(&0xB002u16.to_le_bytes());
    tiff.extend_from_slice(&7u16.to_le_bytes());
    tiff.extend_from_slice(&32u32.to_le_bytes());
    tiff.extend_from_slice(&26u32.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(&[0; 16]);
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(&len.to_le_bytes());
    tiff.extend_from_slice(&offset.to_le_bytes());
    tiff.extend_from_slice(&[0; 4]);
    tiff
}

fn metadata() -> GainMapMetadata {
    GainMapMetadata {
        use_base_colour_space: true,
        base_hdr_headroom: UnsignedFraction { n: 0, d: 1 },
        alternate_hdr_headroom: UnsignedFraction { n: 5, d: 2 },
        channels: vec![GainMapChannel {
            min: SignedFraction { n: 0, d: 1 },
            max: SignedFraction { n: 5, d: 2 },
            gamma: UnsignedFraction { n: 1, d: 1 },
            base_offset: SignedFraction { n: 1, d: 64 },
            alternate_offset: SignedFraction { n: 1, d: 64 },
        }],
    }
}

/// An Ultra HDR JPEG as libultrahdr lays one out: a `width` by `height`
/// primary shown turned a quarter clockwise, then a 160x120 gain map bright
/// in its top left quarter, with ISO 21496-1 metadata, found through MPF.
fn ultra_hdr_of(width: u32, height: u32) -> Vec<u8> {
    let picture = image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([(x * 200 / width) as u8, (y * 200 / height) as u8, 128])
    });
    let mut primary = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut primary, 100)
        .encode_image(&picture)
        .expect("jpeg");
    let map = jpeg(image::DynamicImage::ImageLuma8(image::GrayImage::from_fn(
        160,
        120,
        |x, y| image::Luma([if x < 80 && y < 60 { 255 } else { 0 }]),
    )));
    let map = with_segments(
        &map,
        &[(
            0xE2,
            [
                b"urn:iso:std:iso:ts:21496:-1\0".as_slice(),
                &metadata().write(),
            ]
            .concat(),
        )],
    );
    let map_len = u32::try_from(map.len()).expect("short");
    let laid_out = |offset| {
        with_segments(
            &primary,
            &[(0xE1, exif_turned()), (0xE2, mpf(map_len, offset))],
        )
    };
    let first = laid_out(0);
    // The index's TIFF header follows the JFIF header, the EXIF, and the
    // MPF segment's marker, length and `MPF\0`.
    let tiff_at =
        4 + usize::from(u16::from_be_bytes([primary[4], primary[5]])) + 4 + exif_turned().len() + 8;
    let mut photo = laid_out(u32::try_from(first.len() - tiff_at).expect("short"));
    photo.extend(map);
    photo
}

async fn ingest(f: &super::photos::Fixture) -> Arc<Ingest> {
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    Arc::new(Ingest::new(
        f.store.clone(),
        keys,
        f.dir.path().join("photos"),
    ))
}

#[tokio::test]
async fn an_ultra_hdr_photo_s_copy_keeps_its_gain_map_turned_with_it() {
    if !encodes_av1() {
        return;
    }
    let photo = ultra_hdr_of(1280, 960);
    assert!(
        gainmap::find(&mut photo.as_slice()).is_some(),
        "the fixture's map is found"
    );
    let f = fixture().await;
    // Past the cap, so it's copied however compact it is.
    let mut library = f
        .store
        .get_photo_library(f.library)
        .await
        .expect("library")
        .expect("there");
    library.saver_max_megapixels = Some(1);
    f.store
        .update_photo_library(&library)
        .await
        .expect("update");
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "hdr.jpg", &photo).await;
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let copy = f
        .store
        .photo_files(work)
        .await
        .expect("files")
        .into_iter()
        .find(|f| f.origin == PhotoFileOrigin::Optimized)
        .expect("an optimized copy");
    assert_eq!(
        (copy.width, copy.height),
        (Some(866), Some(1154)),
        "upright"
    );

    let key = ingest.library_key(f.library).await.expect("key");
    let avif = ingest.read_file(&key, &copy).await.expect("read");
    let found = gainmap::find(&mut avif.as_slice()).expect("the copy has a gain map");
    assert_eq!(found.metadata, metadata());
    assert_eq!(found.orientation, 1, "the copy is upright");
    let GainMapPicture::Heif(map) = found.picture else {
        panic!("an AVIF's map is an item");
    };
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("map.avif");
    std::fs::write(&path, &map).expect("write");
    let decoded = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&path)
        .args(["-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .output()
        .expect("ffmpeg");
    assert!(decoded.status.success());
    // Turned and shrunk as the photo is: 108 wide, and the bright quarter
    // that was top left is top right.
    assert_eq!(decoded.stdout.len(), 108 * 144);
    let at = |x: usize, y: usize| decoded.stdout[y * 108 + x];
    assert!(at(81, 36) > 200, "top right is bright: {}", at(81, 36));
    assert!(at(27, 36) < 50, "top left is dark: {}", at(27, 36));
    assert!(at(81, 108) < 50, "bottom right is dark: {}", at(81, 108));

    // The copy checks out, gain map and all, before the original goes.
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 1);
}

/// A library keeping JPEG copies keeps the gain map as Ultra HDR: a
/// secondary JPEG with ISO 21496-1 metadata, found through MPF, turned
/// with the photo.
#[tokio::test]
async fn an_ultra_hdr_photo_s_jpeg_copy_is_ultra_hdr_too() {
    if !encodes_av1() {
        return;
    }
    let f = fixture().await;
    let mut library = f
        .store
        .get_photo_library(f.library)
        .await
        .expect("library")
        .expect("there");
    library.saver_format = noflex_storage::PhotoImageFormat::Jpeg;
    // Past the cap, so a JPEG is copied at all.
    library.saver_max_megapixels = Some(1);
    f.store
        .update_photo_library(&library)
        .await
        .expect("update");
    let ingest = ingest(&f).await;
    // A 1600x1200 Ultra HDR photo.
    let photo = ultra_hdr_of(1600, 1200);
    let (_, work) = upload(&f, "hdr.jpg", &photo).await;
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let copy = f
        .store
        .photo_files(work)
        .await
        .expect("files")
        .into_iter()
        .find(|f| f.origin == PhotoFileOrigin::Optimized)
        .expect("an optimized copy");
    assert_eq!(copy.mime, "image/jpeg");
    assert_eq!(
        (copy.width, copy.height),
        (Some(866), Some(1154)),
        "upright"
    );
    let key = ingest.library_key(f.library).await.expect("key");
    let jpeg = ingest.read_file(&key, &copy).await.expect("read");
    let found = gainmap::find(&mut jpeg.as_slice()).expect("the copy has a gain map");
    assert_eq!(found.metadata, metadata());
    let GainMapPicture::Jpeg(map) = found.picture else {
        panic!("a JPEG's map is a JPEG");
    };
    let map = image::load_from_memory(&map).expect("map").to_luma8();
    // Turned and shrunk as the photo is: the bright quarter that was top
    // left is top right.
    assert_eq!(map.dimensions(), (87, 115));
    assert!(map.get_pixel(65, 29)[0] > 200);
    assert!(map.get_pixel(21, 29)[0] < 50);
    let metadata_of = noflex_photos::read_still(&jpeg);
    assert_eq!(metadata_of.orientation.value(), 1, "the copy is upright");

    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 1);
}

/// A PNG whose header says it's `width`x`height` and whose picture is
/// garbage: nothing may try to decode it.
fn claims_to_be(width: u32, height: u32) -> Vec<u8> {
    let mut png = b"\x89PNG\r\n\x1A\n\0\0\0\x0DIHDR".to_vec();
    png.extend_from_slice(&width.to_be_bytes());
    png.extend_from_slice(&height.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0]);
    png.extend_from_slice(&[0; 4]);
    png.extend(std::iter::repeat_n(0x55, 4096));
    png
}

#[tokio::test]
async fn a_still_too_large_to_decode_keeps_its_original() {
    let f = fixture().await;
    let ingest = ingest(&f).await;
    // A gigapixel panorama, as far as its header says.
    let (_, work) = upload(&f, "panorama.png", &claims_to_be(40_000, 25_000)).await;
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert_eq!((asset.width, asset.height), (Some(40_000), Some(25_000)));
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    optimizer.optimize_once().await;
    let files = f.store.photo_files(work).await.expect("files");
    assert!(
        files.iter().all(|f| f.origin != PhotoFileOrigin::Optimized),
        "no copy is made"
    );
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 0, "the original stays");
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_original);
}

/// This process's peak resident memory, in megabytes.
fn peak_rss_mb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status
                .lines()
                .find_map(|l| l.strip_prefix("VmHWM:"))
                .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
        })
        .map_or(0, |kb| kb / 1024)
}

/// A 144 MP JPEG gets its pictures and its copy without the server
/// holding it, or its pixels, whole: ffmpeg decodes it, a fraction of its
/// size for pictures.
#[tokio::test]
async fn a_large_still_is_pictured_and_copied_in_bounded_memory() {
    if !encodes_av1() || !cfg!(target_os = "linux") {
        return;
    }
    // Peak RSS is the process's, and the suite's other tests share this
    // process, so the measured run happens in a child running only this one.
    const ALONE: &str = "NOFLEX_TEST_LARGE_STILL_ALONE";
    if std::env::var_os(ALONE).is_none() {
        let status = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "photo_gain_maps::a_large_still_is_pictured_and_copied_in_bounded_memory",
                "--test-threads=1",
                "--nocapture",
            ])
            .env(ALONE, "1")
            .status()
            .expect("run alone");
        assert!(status.success(), "the measured run failed");
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("large.jpg");
    let made = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=12000x12000,format=yuvj420p",
            "-frames:v",
            "1",
            "-q:v",
            "4",
        ])
        .arg(&path)
        .status()
        .expect("ffmpeg");
    assert!(made.success());
    let large = std::fs::read(&path).expect("read");
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "large.jpg", &large).await;
    drop(large);
    let before = peak_rss_mb();
    assert_eq!(
        Deriver::new(ingest.clone(), "ffmpeg".into())
            .run_once()
            .await,
        1
    );
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let copy = f
        .store
        .photo_files(work)
        .await
        .expect("files")
        .into_iter()
        .find(|f| f.origin == PhotoFileOrigin::Optimized)
        .expect("an optimized copy");
    // Shrunk to the 50 MP cap, to even sides.
    assert_eq!((copy.width, copy.height), (Some(7070), Some(7070)));
    let peak = peak_rss_mb();
    eprintln!("peak RSS {before} MB before, {peak} MB after");
    // Decoded whole in process, its pixels alone would be 432 MB.
    assert!(
        peak < before + 200,
        "peak RSS went from {before} to {peak} MB"
    );
}

/// A Google motion photo: a small JPEG listing `clip_len` bytes of clip in
/// its XMP directory, then `tail`.
fn motion_photo(clip_len: usize, tail: &[u8]) -> Vec<u8> {
    let primary = jpeg(image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(
        320,
        240,
        |x, y| image::Rgb([x as u8, y as u8, 90]),
    )));
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <rdf:Description xmlns:Camera="http://ns.google.com/photos/1.0/camera/" xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="http://ns.google.com/photos/1.0/container/item/" Camera:MotionPhoto="1">
        <Container:Directory><rdf:Seq>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary"/></rdf:li>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="{clip_len}"/></rdf:li>
        </rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#
    );
    let mut photo = with_segments(
        &primary,
        &[(
            0xE1,
            [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), xmp.as_bytes()].concat(),
        )],
    );
    photo.extend_from_slice(tail);
    photo
}

/// A second of video, then `padding` bytes in a `free` box, as one MP4.
fn padded_clip(padding: usize) -> Option<Vec<u8>> {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("clip.mp4");
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-f", "lavfi", "-i"])
        .args(["testsrc2=size=320x240:duration=1", "-pix_fmt", "yuv420p"])
        .arg(&path)
        .status();
    if !made.is_ok_and(|s| s.success()) {
        return None;
    }
    let mut clip = std::fs::read(&path).expect("clip");
    clip.extend_from_slice(&u32::try_from(padding + 8).expect("short").to_be_bytes());
    clip.extend_from_slice(b"free");
    clip.resize(clip.len() + padding, 0);
    Some(clip)
}

/// Past the 64 MiB a still is read whole up to, a motion photo's clip is
/// still found at landing, cut out whole, and outlives its original.
#[tokio::test]
async fn a_motion_photo_too_large_to_hold_whole_keeps_its_clip() {
    if !encodes_av1() {
        return;
    }
    let Some(clip) = padded_clip(66 << 20) else {
        eprintln!("skipped: no ffmpeg that writes MP4");
        return;
    };
    let photo = motion_photo(clip.len(), &clip);
    assert!(photo.len() > 64 << 20);
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "PXL_20261205_motion.MP.jpg", &photo).await;
    drop(photo);
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_motion, "found past the head it keeps");
    assert!(!asset.parts_unread);

    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let key = ingest.library_key(f.library).await.expect("key");
    let motion = |files: &[noflex_storage::PhotoFile]| {
        files
            .iter()
            .find(|f| {
                f.role == noflex_storage::PhotoFileRole::Motion
                    && f.origin == PhotoFileOrigin::Extracted
            })
            .cloned()
    };
    let cut =
        motion(&f.store.photo_files(work).await.expect("files")).expect("the clip is cut out");
    assert_eq!(cut.size_bytes, clip.len() as u64);
    let read = ingest.read_file(&key, &cut).await.expect("read");
    assert!(read == clip, "the clip is cut out byte for byte");
    drop(read);

    let optimizer = Optimizer::new(ingest.clone());
    optimizer.optimize_once().await;
    let files = f.store.photo_files(work).await.expect("files");
    assert!(
        files.iter().any(|f| f.origin == PhotoFileOrigin::Optimized
            && f.role == noflex_storage::PhotoFileRole::Primary),
        "the still is optimized"
    );
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 1, "the original goes");
    let files = f.store.photo_files(work).await.expect("files");
    let kept = motion(&files).expect("the clip outlives its original");
    assert_eq!(kept.size_bytes, clip.len() as u64);
}

/// A motion photo whose clip isn't where its XMP says is kept as uploaded:
/// no copy, and its original never goes.
#[tokio::test]
async fn a_still_whose_clip_cant_be_found_keeps_its_original() {
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let (_, work) = upload(
        &f,
        "PXL_cut_short.MP.jpg",
        &motion_photo(1 << 20, &[0; 4096]),
    )
    .await;
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.parts_unread);
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    optimizer.optimize_once().await;
    let files = f.store.photo_files(work).await.expect("files");
    assert!(
        files.iter().all(|f| f.origin != PhotoFileOrigin::Optimized),
        "no copy"
    );
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 0);
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_original);
}
