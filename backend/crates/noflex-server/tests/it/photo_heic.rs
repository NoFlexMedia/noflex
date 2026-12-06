// SPDX-License-Identifier: AGPL-3.0-only

//! HEIC as phones write it, end to end: what it says of itself, pictures
//! upright and in sRGB, its optimized copy, and the captures it's part of.
//!
//! The fixtures are synthetic, made with libheif's `heif-enc` 1.23 from a
//! JPEG tagged with exiftool, and are laid out as an iPhone's are: a grid of
//! 256 px tiles turned by `irot` and by EXIF orientation 6 both, a Display
//! P3 profile, EXIF with its time zone and place, and Apple's maker note
//! with a Live Photo ContentIdentifier or a BurstUUID. The picture, as
//! shown, is grey with a red bar along its top, a blue one down its left,
//! and a square of P3 (200, 60, 60) in the middle.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use noflex_core::WorkId;
use noflex_server::photos::{Deriver, Ingest, Optimizer, PhotoKeys};
use noflex_storage::{PhotoFileOrigin, PhotoFileRole};
use tower::ServiceExt as _;

use super::{
    photo_saver::upload,
    photos::{Fixture, bearer, fixture},
};

fn fixture_file(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .expect("fixture")
}

/// Whether the ffmpeg on hand reads HEIF and writes AV1 with SVT-AV1.
fn ffmpeg_reads_heif() -> bool {
    let ok = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "encoder=libsvtav1"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("SVT"));
    if !ok {
        eprintln!("skipped: no ffmpeg with SVT-AV1");
    }
    ok
}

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

async fn get(f: &Fixture, uri: &str, accept: &str) -> Vec<u8> {
    let response = f
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri(uri)
                .header(header::AUTHORIZATION, bearer(&f.owner))
                .header(header::ACCEPT, accept)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert!(
        response.status().is_success(),
        "{uri}: {}",
        response.status()
    );
    to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body")
        .to_vec()
}

/// `picture` shows the fixture upright: red along its top, blue down its
/// left, grey elsewhere.
fn assert_upright(picture: &image::RgbImage, what: &str) {
    let (w, h) = picture.dimensions();
    assert!(h > w, "{what} is portrait: {w}x{h}");
    let at = |x: f32, y: f32| {
        picture
            .get_pixel((x * w as f32) as u32, (y * h as f32) as u32)
            .0
    };
    let top = at(0.6, 0.03);
    assert!(
        top[0] > 180 && top[1] < 80 && top[2] < 80,
        "{what}: top {top:?}"
    );
    let left = at(0.03, 0.6);
    assert!(left[2] > 180 && left[0] < 80, "{what}: left {left:?}");
    let right = at(0.97, 0.6);
    assert!(right[0].abs_diff(right[2]) < 20, "{what}: right {right:?}");
}

/// The P3 square as stored is (200, 60, 60); in sRGB it's redder still.
fn square(picture: &image::RgbImage) -> [u8; 3] {
    let (w, h) = picture.dimensions();
    picture.get_pixel(w * 57 / 100, h / 2).0
}

/// An iPhone's HEIC lands with its time, zone, place and Live Photo id,
/// shown upright once and only once; its pictures are made upright and
/// converted from Display P3 to sRGB; and its optimized copy is upright,
/// keeps its profile and its numbers as they are.
#[tokio::test]
async fn an_iphone_heic_is_read_shown_and_copied_upright_in_its_colours() {
    if !ffmpeg_reads_heif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "IMG_4321.HEIC", &fixture_file("iphone-live.heic")).await;
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    // imagesize applies `irot`; EXIF's orientation 6 repeats it and is
    // ignored, so it isn't turned twice.
    assert_eq!(
        (asset.width, asset.height, asset.orientation),
        (Some(384), Some(512), 1)
    );
    assert_eq!(asset.taken_offset_minutes, Some(120));
    assert_eq!(
        asset.taken_at,
        time::macros::datetime!(2026-07-04 16:30:12 UTC)
    );
    let place = asset.location.expect("a place");
    assert!((place.latitude - 48.8584).abs() < 1e-3 && (place.longitude - 2.2945).abs() < 1e-3);
    assert_eq!(
        asset.content_id.as_deref(),
        Some("6F1C2E8A-4B3D-4E5F-9A7B-1C2D3E4F5A6B")
    );
    assert_eq!(asset.camera_make.as_deref(), Some("Apple"));

    assert_eq!(
        Deriver::new(ingest.clone(), "ffmpeg".into())
            .run_once()
            .await,
        1
    );
    let thumb = image::load_from_memory(
        &get(&f, &format!("/photos/assets/{work}/thumb"), "image/jpeg").await,
    )
    .expect("a JPEG")
    .to_rgb8();
    assert_upright(&thumb, "the thumbnail");
    let [r, g, b] = square(&thumb);
    assert!(
        r > 205 && g < 50 && b < 55,
        "P3's (200, 60, 60) in sRGB, not as stored: {:?}",
        [r, g, b]
    );

    assert_eq!(Optimizer::new(ingest.clone()).optimize_once().await, 1);
    let files = f.store.photo_files(work).await.expect("files");
    let copy = files
        .iter()
        .find(|f| f.role == PhotoFileRole::Primary && f.origin == PhotoFileOrigin::Optimized)
        .expect("an optimized copy");
    assert_eq!((copy.width, copy.height), (Some(384), Some(512)));
    let avif = get(
        &f,
        &format!("/photos/assets/{work}/files/{}", copy.media_file_id),
        "*/*",
    )
    .await;
    let kept = noflex_photos::Embedded::read(&avif);
    assert!(kept.icc.is_some(), "the copy keeps the Display P3 profile");
    let decoded = decode_with_ffmpeg(f.dir.path(), &avif);
    assert_upright(&decoded, "the copy");
    let [r, g, _] = square(&decoded);
    assert!(
        r.abs_diff(200) < 12 && g.abs_diff(60) < 12,
        "the copy's numbers are the original's, read through its profile: {:?}",
        [r, g]
    );
}

/// The copy's pixels as ffmpeg decodes them, profile unapplied.
fn decode_with_ffmpeg(dir: &std::path::Path, bytes: &[u8]) -> image::RgbImage {
    let input = dir.join("copy.avif");
    std::fs::write(&input, bytes).expect("write");
    let output = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&input)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=flags=accurate_rnd+full_chroma_int,format=rgb24",
            "-c:v",
            "ppm",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .output()
        .expect("ffmpeg");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    image::load_from_memory_with_format(&output.stdout, image::ImageFormat::Pnm)
        .expect("a frame")
        .to_rgb8()
}

/// A Live Photo's still and clip, sent apart, become one capture by their
/// ContentIdentifier, and the clip's HEVC, at a phone's bits a pixel, is
/// probed and kept as it is.
#[tokio::test]
async fn a_live_photo_s_heic_and_mov_pair_up() {
    if !ffmpeg_reads_heif() {
        return;
    }
    let f = fixture().await;
    let Some(clip) = super::photo_videos::phone_clip(
        f.dir.path(),
        &[
            "-movflags",
            "use_metadata_tags",
            "-metadata",
            "com.apple.quicktime.content.identifier=6F1C2E8A-4B3D-4E5F-9A7B-1C2D3E4F5A6B",
        ],
        "live.mov",
    ) else {
        return;
    };
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "IMG_4321.HEIC", &fixture_file("iphone-live.heic")).await;
    let (_, clip_work) = upload(&f, "IMG_4321.MOV", &clip).await;
    assert_eq!(clip_work, work, "the clip joins its still");
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_motion);
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    Optimizer::new(ingest.clone()).optimize_once().await;
    let files = f.store.photo_files(work).await.expect("files");
    assert!(
        files
            .iter()
            .all(|f| f.role != PhotoFileRole::Motion || f.origin == PhotoFileOrigin::Upload),
        "the clip has no copy: {files:?}"
    );
    let clip = files
        .iter()
        .find(|f| f.role == PhotoFileRole::Motion)
        .expect("the clip");
    let probed = f
        .store
        .media_file_by_id(clip.media_file_id)
        .await
        .expect("media")
        .expect("there");
    assert!(
        probed.probe.0["codecs"]
            .as_str()
            .is_some_and(|c| c.starts_with("hvc1."))
    );
}

/// An iPhone's burst groups by its BurstUUID; a Samsung's HEIC, one
/// picture with no grid, keeps its zone and place.
#[tokio::test]
async fn bursts_group_and_samsung_heic_reads() {
    let f = fixture().await;
    let mut bursts = Vec::new();
    for i in 1..=3 {
        let (_, work) = upload(
            &f,
            &format!("IMG_000{i}.HEIC"),
            &fixture_file(&format!("iphone-burst-{i}.heic")),
        )
        .await;
        bursts.push(work);
    }
    let mut ids = Vec::new();
    for work in &bursts {
        let asset: noflex_storage::PhotoAsset = f
            .store
            .get_photo_asset(*work)
            .await
            .expect("asset")
            .expect("there");
        ids.push(asset.burst_id);
    }
    assert!(
        ids.iter()
            .all(|id| id.as_deref() == Some("B1A2C3D4-0000-4000-8000-000000000001")),
        "{ids:?}"
    );

    let (_, work): (_, WorkId) =
        upload(&f, "20260705_091500.heic", &fixture_file("samsung.heic")).await;
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert_eq!((asset.width, asset.height), (Some(384), Some(512)));
    assert_eq!(asset.taken_offset_minutes, Some(-240));
    assert_eq!(
        asset.taken_at,
        time::macros::datetime!(2026-07-05 13:15:00 UTC)
    );
    assert!(asset.location.is_some_and(|p| p.longitude < -74.0));
}
