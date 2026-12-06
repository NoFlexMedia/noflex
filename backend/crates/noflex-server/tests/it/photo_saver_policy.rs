// SPDX-License-Identifier: AGPL-3.0-only

//! What the storage saver copies and what it keeps as sent: a RAW, alone or
//! beside its JPEG, never copied nor discarded; the library's format and
//! cap; a photo in the copy's format, compressed as far, or transparent
//! keeping its original, and saying why.

use std::sync::Arc;

use axum::{body::to_bytes, http::StatusCode};
use noflex_server::photos::{Deriver, Ingest, Optimizer, PhotoKeys};
use noflex_storage::{PhotoFileOrigin, PhotoFileRole, PhotoImageFormat, PhotoKeptReason};
use time::{Duration, OffsetDateTime};

use super::{
    photo_raw::dng,
    photo_saver::{upload, writes_avif},
    photos::{Fixture, fixture, noise_png, send},
};

async fn ingest(f: &Fixture) -> Arc<Ingest> {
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

/// Keep the library's copies as `format`, of at most `megapixels`.
async fn settings(f: &Fixture, format: PhotoImageFormat, megapixels: Option<u32>) {
    let mut library = f
        .store
        .get_photo_library(f.library)
        .await
        .expect("library")
        .expect("there");
    library.saver_format = format;
    library.saver_max_megapixels = megapixels;
    f.store
        .update_photo_library(&library)
        .await
        .expect("update");
}

/// Make pictures and copies for whatever has landed.
async fn settle(ingest: &Arc<Ingest>) -> Optimizer {
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    optimizer.optimize_once().await;
    optimizer
}

fn copies(files: &[noflex_storage::PhotoFile]) -> Vec<&noflex_storage::PhotoFile> {
    files
        .iter()
        .filter(|f| f.origin == PhotoFileOrigin::Optimized)
        .collect()
}

async fn kept(f: &Fixture, work: noflex_core::WorkId) -> Option<PhotoKeptReason> {
    f.store.photo_kept_original(work).await.expect("kept")
}

/// A smooth picture with a little grain, as a photo is.
fn photo_rgb(width: u32, height: u32) -> image::RgbImage {
    let mut seed = 0x9E37_79B9_u32;
    image::RgbImage::from_fn(width, height, |x, y| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let grain = (seed & 15) as u8;
        image::Rgb([
            (x * 200 / width) as u8 + grain,
            (y * 200 / height) as u8 + grain,
            120 + grain,
        ])
    })
}

fn png(image: impl Into<image::DynamicImage>) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .into()
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

/// A RAW alone is never copied, whatever the library keeps, and its
/// original never goes.
#[tokio::test]
async fn a_lone_raw_keeps_its_original() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let preview =
        noflex_core::jpeg::encode_rgb(photo_rgb(600, 400).as_raw(), 600, 400, 85).expect("jpeg");
    let bytes = dng(&preview, 1);
    let (_, work) = upload(&f, "IMG_0042.DNG", &bytes).await;
    let optimizer = settle(&ingest).await;
    assert!(copies(&f.store.photo_files(work).await.expect("files")).is_empty());
    assert_eq!(kept(&f, work).await, Some(PhotoKeptReason::Raw));
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 0);
    let original = send(
        &f,
        &f.owner,
        "GET",
        &format!("/photos/assets/{work}/original"),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(original.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(original.into_body(), usize::MAX)
            .await
            .expect("body"),
        bytes.as_slice()
    );
}

/// Of a RAW shot beside a JPEG, the JPEG may be copied and its original go;
/// the RAW stays as it was sent.
#[tokio::test]
async fn the_raw_of_a_pair_stays_when_its_partner_is_copied() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "IMG_0043.PNG", &noise_png()).await;
    let preview =
        noflex_core::jpeg::encode_rgb(photo_rgb(300, 300).as_raw(), 300, 300, 85).expect("jpeg");
    let raw = dng(&preview, 1);
    let (_, paired) = upload(&f, "IMG_0043.DNG", &raw).await;
    assert_eq!(paired, work, "the RAW joins its partner");
    let optimizer = settle(&ingest).await;
    let files = f.store.photo_files(work).await.expect("files");
    let made = copies(&files);
    assert_eq!(made.len(), 1, "{files:?}");
    assert_eq!(made[0].role, PhotoFileRole::Primary);

    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(
        optimizer.discard_due(later).await,
        1,
        "only the partner goes"
    );
    let files = f.store.photo_files(work).await.expect("files");
    let raws: Vec<_> = files
        .iter()
        .filter(|f| f.role == PhotoFileRole::Raw && f.origin == PhotoFileOrigin::Upload)
        .collect();
    assert_eq!(raws.len(), 1, "{files:?}");
    assert!(std::path::Path::new(&raws[0].path).exists());
    assert!(
        files
            .iter()
            .all(|f| f.role != PhotoFileRole::Primary || f.origin != PhotoFileOrigin::Upload)
    );
}

/// A library keeping JPEG copies gets them from zenjpeg, checked before the
/// original goes; a JPEG within the cap stays as it was sent.
#[tokio::test]
async fn a_library_keeping_jpeg_gets_jpeg_copies() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    settings(&f, PhotoImageFormat::Jpeg, Some(50)).await;
    let (_, work) = upload(&f, "noise.png", &noise_png()).await;
    let image = photo_rgb(800, 600);
    let jpeg = noflex_core::jpeg::encode_rgb(image.as_raw(), 800, 600, 95).expect("jpeg");
    let (_, same) = upload(&f, "camera.jpg", &jpeg).await;
    let optimizer = settle(&ingest).await;

    let files = f.store.photo_files(work).await.expect("files");
    let made = copies(&files);
    assert_eq!(made.len(), 1, "{files:?}");
    assert_eq!(made[0].mime, "image/jpeg");
    assert_eq!((made[0].width, made[0].height), (Some(300), Some(300)));
    assert_eq!(kept(&f, work).await, None);
    assert!(copies(&f.store.photo_files(same).await.expect("files")).is_empty());
    assert_eq!(kept(&f, same).await, Some(PhotoKeptReason::SameFormat));

    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(
        optimizer.discard_due(later).await,
        1,
        "the copy decodes whole"
    );
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(!asset.has_original);
}

/// Past the cap a photo is always copied, shrunk to it, even in the copy's
/// own format and compressed hard; within it, a photo compressed as far as
/// a copy would be stays as it was sent.
#[tokio::test]
async fn the_cap_is_kept_and_a_compact_photo_is_left_be() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    settings(&f, PhotoImageFormat::Jpeg, Some(1)).await;
    let image = photo_rgb(1600, 1000);
    let large = noflex_core::jpeg::encode_rgb(image.as_raw(), 1600, 1000, 40).expect("jpeg");
    let (_, work) = upload(&f, "large.jpg", &large).await;
    settle(&ingest).await;
    let files = f.store.photo_files(work).await.expect("files");
    let made = copies(&files);
    assert_eq!(made.len(), 1, "{files:?}");
    let (w, h) = (made[0].width.expect("w"), made[0].height.expect("h"));
    assert!(u64::from(w) * u64::from(h) <= 1_000_000, "{w}x{h}");
    assert!((f64::from(w) / f64::from(h) - 1.6).abs() < 0.01);

    // Within an AVIF library's cap, the same photo is already compact.
    settings(&f, PhotoImageFormat::Avif, Some(50)).await;
    let small =
        noflex_core::jpeg::encode_rgb(photo_rgb(800, 500).as_raw(), 800, 500, 40).expect("jpeg");
    let (_, compact) = upload(&f, "small.jpg", &small).await;
    settle(&ingest).await;
    assert!(copies(&f.store.photo_files(compact).await.expect("files")).is_empty());
    assert_eq!(kept(&f, compact).await, Some(PhotoKeptReason::Compact));
}

/// A picture with transparency keeps its original: neither copy keeps it.
#[tokio::test]
async fn a_transparent_picture_keeps_its_original() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    for format in [PhotoImageFormat::Jpeg, PhotoImageFormat::Avif] {
        settings(&f, format, Some(50)).await;
        let rgb = photo_rgb(400, 300);
        let rgba = image::RgbaImage::from_fn(400, 300, |x, y| {
            let [r, g, b] = rgb.get_pixel(x, y).0;
            image::Rgba([r, g, b, if x < 200 { 255 } else { 0 }])
        });
        let mut bytes = png(rgba);
        // A distinct file each time round.
        bytes.extend_from_slice(&[u8::from(format == PhotoImageFormat::Jpeg)]);
        let (_, work) = upload(&f, &format!("cutout-{format:?}.png"), &bytes).await;
        settle(&ingest).await;
        assert!(copies(&f.store.photo_files(work).await.expect("files")).is_empty());
        assert_eq!(kept(&f, work).await, Some(PhotoKeptReason::Transparent));
    }
    // An opaque PNG with an alpha channel is copied.
    let rgba = image::RgbaImage::from_fn(300, 300, |x, y| {
        let [r, g, b] = noise_rgb(x, y);
        image::Rgba([r, g, b, 255])
    });
    let (_, opaque) = upload(&f, "opaque.png", &png(rgba)).await;
    settle(&ingest).await;
    assert_eq!(
        copies(&f.store.photo_files(opaque).await.expect("files")).len(),
        1
    );
}

fn noise_rgb(x: u32, y: u32) -> [u8; 3] {
    let seed = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503);
    let [r, g, b, _] = (seed ^ (seed >> 13))
        .wrapping_mul(0x5bd1_e995)
        .to_le_bytes();
    [r, g, b]
}
