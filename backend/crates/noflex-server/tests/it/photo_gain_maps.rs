// SPDX-License-Identifier: AGPL-3.0-only

//! Optimized copies keep a photo's HDR gain map, turned and shrunk with
//! the photo, and stills too large to decode safely keep their originals
//! without being decoded.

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

/// An Ultra HDR JPEG as libultrahdr lays one out: a 640x480 primary shown
/// turned a quarter clockwise, then a 160x120 gain map bright in its top
/// left quarter, with ISO 21496-1 metadata, found through MPF.
fn ultra_hdr() -> Vec<u8> {
    let primary = jpeg(image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(
        640,
        480,
        |x, y| image::Rgb([(x / 3) as u8, (y / 2) as u8, 128]),
    )));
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
    let photo = ultra_hdr();
    assert!(
        gainmap::find(&mut photo.as_slice()).is_some(),
        "the fixture's map is found"
    );
    let f = fixture().await;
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
    assert_eq!((copy.width, copy.height), (Some(480), Some(640)), "upright");

    let key = ingest.data_key(f.library).await.expect("key");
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
    // Turned as the photo is: 120 wide, and the bright quarter that was
    // top left is top right.
    assert_eq!(decoded.stdout.len(), 120 * 160);
    let at = |x: usize, y: usize| decoded.stdout[y * 120 + x];
    assert!(at(90, 40) > 200, "top right is bright: {}", at(90, 40));
    assert!(at(30, 40) < 50, "top left is dark: {}", at(30, 40));
    assert!(at(90, 120) < 50, "bottom right is dark: {}", at(90, 120));

    // The copy checks out, gain map and all, before the original goes.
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
    assert_eq!((copy.width, copy.height), (Some(4000), Some(4000)));
    let peak = peak_rss_mb();
    eprintln!("peak RSS {before} MB before, {peak} MB after");
    // Decoded whole in process, its pixels alone would be 432 MB.
    assert!(
        peak < before + 200,
        "peak RSS went from {before} to {peak} MB"
    );
}
