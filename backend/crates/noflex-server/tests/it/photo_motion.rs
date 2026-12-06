// SPDX-License-Identifier: AGPL-3.0-only

//! What a motion photo carries, end to end: its clip cut out and copied to
//! AV1 for browsers.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use noflex_core::{MediaFileId, WorkId};
use noflex_server::photos::{Deriver, Ingest, Optimizer, PhotoKeys};
use noflex_storage::{PhotoFidelity, PhotoFileOrigin, PhotoFileRole, PhotoUpload, UploadStart};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use tower::ServiceExt as _;

use super::photos::{Fixture, bearer, fixture, send};

/// A one-second clip as a phone's motion photo carries one, HEVC where the
/// ffmpeg on hand writes it; `None` without an ffmpeg that also writes AV1.
fn phone_clip(dir: &std::path::Path) -> Option<Vec<u8>> {
    let av1 = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "encoder=libsvtav1"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("SVT"));
    if !av1 || !cfg!(target_os = "linux") {
        eprintln!("skipped: no ffmpeg that writes AV1 with SVT-AV1");
        return None;
    }
    let out = dir.join("clip.mp4");
    let made = |codec: &[&str]| {
        std::process::Command::new("ffmpeg")
            .args(["-nostdin", "-loglevel", "error", "-y", "-f", "lavfi", "-i"])
            .arg("testsrc=size=320x240:rate=15")
            .args(["-t", "1", "-pix_fmt", "yuv420p"])
            .args(codec)
            .arg(&out)
            .status()
            .is_ok_and(|s| s.success())
    };
    (made(&["-c:v", "libx265", "-tag:v", "hvc1"]) || made(&["-c:v", "libx264"]))
        .then(|| std::fs::read(&out).expect("clip"))
}

/// A JPEG as a Pixel writes a motion photo: XMP listing its parts, and the
/// clip after the end of the picture.
fn motion_photo(clip: &[u8]) -> Vec<u8> {
    let xmp = format!(
        r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
        <rdf:Description xmlns:Camera="http://ns.google.com/photos/1.0/camera/" xmlns:Container="http://ns.google.com/photos/1.0/container/" xmlns:Item="http://ns.google.com/photos/1.0/container/item/" Camera:MotionPhoto="1">
        <Container:Directory><rdf:Seq>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="image/jpeg" Item:Semantic="Primary"/></rdf:li>
        <rdf:li rdf:parseType="Resource"><Container:Item Item:Mime="video/mp4" Item:Semantic="MotionPhoto" Item:Length="{}"/></rdf:li>
        </rdf:Seq></Container:Directory></rdf:Description></rdf:RDF></x:xmpmeta>"#,
        clip.len()
    );
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_fn(320, 240, |x, y| image::Rgb([x as u8, y as u8, 90]))
        .write_to(&mut picture, image::ImageFormat::Jpeg)
        .expect("jpeg");
    let picture = picture.into_inner();
    let payload = [b"http://ns.adobe.com/xap/1.0/\0".as_slice(), xmp.as_bytes()].concat();
    let mut out = picture[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(
        &u16::try_from(payload.len() + 2)
            .expect("small")
            .to_be_bytes(),
    );
    out.extend_from_slice(&payload);
    out.extend_from_slice(&picture[2..]);
    out.extend_from_slice(clip);
    out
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

/// Send `bytes` as `name`, kept as `fidelity`, returning the asset it
/// landed as.
pub(crate) async fn upload(
    f: &Fixture,
    name: &str,
    bytes: &[u8],
    fidelity: Option<PhotoFidelity>,
) -> WorkId {
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: name.into(),
        size_bytes: bytes.len() as u64,
        checksum: hex::encode(Sha256::digest(bytes)),
        device_asset_id: None,
        fidelity,
        taken_at_hint: Some(time::macros::datetime!(2026-08-01 12:00 UTC)),
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    let UploadStart::New(started) = f
        .store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin")
    else {
        panic!("expected a new upload");
    };
    let landed = send(
        f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", started.id),
        None,
        bytes.to_vec(),
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(landed.into_body(), usize::MAX)
            .await
            .expect("body"),
    )
    .expect("json");
    WorkId::from_uuid(uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"))
}

/// A motion photo's clip is cut out as it is, and copied to AV1 for
/// browsers even when the photo is kept as its original.
#[tokio::test]
async fn a_motion_photos_clip_is_copied_for_browsers() {
    let f = fixture().await;
    let Some(clip) = phone_clip(f.dir.path()) else {
        return;
    };
    let ingest = ingest(&f).await;
    let work = upload(
        &f,
        "PXL_20260801_120000000.MP.jpg",
        &motion_photo(&clip),
        Some(PhotoFidelity::Original),
    )
    .await;
    let optimizer = Optimizer::new(ingest.clone());
    // Its copies come before its clip is cut out: there are none to make.
    optimizer.optimize_once().await;
    assert_eq!(
        Deriver::new(ingest.clone(), "ffmpeg".into())
            .run_once()
            .await,
        1
    );
    let files = f.store.photo_files(work).await.expect("files");
    let cut = files
        .iter()
        .find(|f| f.role == PhotoFileRole::Motion && f.origin == PhotoFileOrigin::Extracted)
        .expect("the clip is cut out")
        .clone();
    assert_eq!(cut.size_bytes, clip.len() as u64);

    assert_eq!(optimizer.optimize_once().await, 1);
    let files = f.store.photo_files(work).await.expect("files");
    let copy = files
        .iter()
        .find(|f| f.role == PhotoFileRole::Motion && f.origin == PhotoFileOrigin::Optimized)
        .expect("the clip is copied");
    assert_eq!(copy.source_id, Some(cut.media_file_id));
    assert_eq!(copy.mime, "video/mp4");
    assert!(
        files.iter().any(|f| f.media_file_id == cut.media_file_id),
        "the clip as cut is kept"
    );
    assert!(
        files
            .iter()
            .all(|f| f.role != PhotoFileRole::Primary || f.origin == PhotoFileOrigin::Upload),
        "a photo kept as its original gets no copy of itself"
    );

    let motion = f
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/photos/assets/{work}/motion"))
                .header(header::AUTHORIZATION, bearer(&f.owner))
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("response");
    assert_eq!(motion.status(), StatusCode::OK);
    assert_eq!(motion.headers()[header::CONTENT_TYPE], "video/mp4");
    let played = to_bytes(motion.into_body(), usize::MAX)
        .await
        .expect("body");
    assert!(
        played.windows(4).any(|w| w == b"av01"),
        "the clip played is the AV1 copy"
    );
}
