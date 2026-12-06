// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use axum::{
    body::to_bytes,
    http::{StatusCode, header},
};
use noflex_core::{MediaFileId, WorkId};
use noflex_server::photos::{Deriver, Ingest, Optimizer, PhotoKeys};
use noflex_storage::{PhotoFileOrigin, PhotoUpload, UploadStart};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;

use crate::photos::{fixture, send};

/// A DNG as cameras write one, little-endian: IFD0 is a small uncompressed
/// thumbnail turned by `orientation`, and its SubIFDs hold the sensor data
/// as lossless JPEG and `preview` as a baseline JPEG strip.
pub(super) fn dng(preview: &[u8], orientation: u16) -> Vec<u8> {
    let entry = |tag: u16, kind: u16, count: u32, value: u32| {
        let mut out = tag.to_le_bytes().to_vec();
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
        out
    };
    let ifd = |entries: Vec<Vec<u8>>| {
        let mut out = (entries.len() as u16).to_le_bytes().to_vec();
        out.extend(entries.concat());
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    };
    let thumb = vec![0x80u8; 3 * 16 * 8];
    // Lossless JPEG (SOF3), which is no picture to show.
    let mut sensor = vec![0xFF, 0xD8, 0xFF, 0xC3, 0, 2];
    sensor.resize(5000, 0x42);
    let (ifd0_at, list_at) = (8u32, 8 + 2 + 7 * 12 + 4);
    let sensor_ifd_at = list_at + 8;
    let preview_ifd_at = sensor_ifd_at + 2 + 4 * 12 + 4;
    let thumb_at = preview_ifd_at + 2 + 4 * 12 + 4;
    let sensor_at = thumb_at + thumb.len() as u32;
    let preview_at = sensor_at + sensor.len() as u32;
    let mut out = b"II*\0".to_vec();
    out.extend_from_slice(&ifd0_at.to_le_bytes());
    out.extend(ifd(vec![
        entry(0x00FE, 4, 1, 1),
        entry(0x0100, 4, 1, 16),
        entry(0x0101, 4, 1, 8),
        entry(0x0103, 3, 1, 1),
        entry(0x0111, 4, 1, thumb_at),
        entry(0x0112, 3, 1, u32::from(orientation)),
        entry(0x014A, 4, 2, list_at),
    ]));
    out.extend_from_slice(&sensor_ifd_at.to_le_bytes());
    out.extend_from_slice(&preview_ifd_at.to_le_bytes());
    for (kind, at, length) in [(0, sensor_at, sensor.len()), (1, preview_at, preview.len())] {
        out.extend(ifd(vec![
            entry(0x00FE, 4, 1, kind),
            entry(0x0103, 3, 1, 7),
            entry(0x0111, 4, 1, at),
            entry(0x0117, 4, 1, length as u32),
        ]));
    }
    out.extend_from_slice(&thumb);
    out.extend_from_slice(&sensor);
    out.extend_from_slice(preview);
    out
}

/// A lone RAW is shown by the JPEG it carries, read in process and turned
/// as the RAW is: no ffmpeg is at hand here to read anything else.
#[tokio::test]
async fn a_lone_raw_is_shown_by_the_picture_it_carries() {
    let f = fixture().await;
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    let ingest = Arc::new(Ingest::new(
        f.store.clone(),
        keys,
        f.dir.path().join("photos"),
    ));
    let pixels = image::RgbImage::from_fn(1200, 800, |x, y| {
        image::Rgb([(x / 5) as u8, (y / 4) as u8, if x < 600 { 40 } else { 220 }])
    });
    let preview = noflex_core::jpeg::encode_rgb(pixels.as_raw(), 1200, 800, 85).expect("jpeg");
    // Turned a quarter clockwise, as a camera held upright records.
    let bytes = dng(&preview, 6);

    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: "IMG_0042.DNG".into(),
        size_bytes: bytes.len() as u64,
        checksum: hex::encode(Sha256::digest(&bytes)),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: Some(time::macros::datetime!(2026-08-01 12:00 UTC)),
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    let UploadStart::New(upload) = f
        .store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin")
    else {
        panic!("expected a new upload");
    };
    let landed = send(
        &f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", upload.id),
        None,
        bytes,
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(landed.into_body(), usize::MAX)
            .await
            .expect("body"),
    )
    .expect("json");
    let work = WorkId::from_uuid(
        uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"),
    );

    assert_eq!(
        Deriver::new(ingest.clone(), "/bin/false".into())
            .run_once()
            .await,
        1
    );
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.thumbhash.is_some(), "it has a ThumbHash");
    assert_eq!(
        (asset.width, asset.height, asset.orientation),
        (Some(1200), Some(800), 6),
        "the shape of what it carries, not of its thumbnail"
    );

    // The library keeps photos optimized, but a RAW stays as it was sent.
    Optimizer::new(ingest).optimize_once().await;
    let files = f.store.photo_files(work).await.expect("files");
    assert!(
        files.iter().all(|f| f.origin == PhotoFileOrigin::Upload),
        "{files:?}"
    );
    for (kind, size) in [("thumb", (427, 640)), ("preview", (800, 1200))] {
        let served = send(
            &f,
            &f.owner,
            "GET",
            &format!("/photos/assets/{work}/{kind}"),
            None,
            Vec::new(),
        )
        .await;
        assert_eq!(served.status(), StatusCode::OK, "{kind}");
        assert_eq!(served.headers()[header::CONTENT_TYPE], "image/jpeg");
        let jpeg = to_bytes(served.into_body(), usize::MAX)
            .await
            .expect("body");
        let shown = image::load_from_memory(&jpeg).expect("jpeg").to_rgb8();
        assert_eq!(shown.dimensions(), size, "{kind} is upright");
        // Turned clockwise, the preview's dark left half is now its top.
        let (top, bottom) = (
            shown.get_pixel(size.0 / 2, size.1 / 8)[2],
            shown.get_pixel(size.0 / 2, size.1 * 7 / 8)[2],
        );
        assert!(top < 100 && bottom > 160, "{kind}: {top} over {bottom}");
    }
}
