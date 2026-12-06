// SPDX-License-Identifier: AGPL-3.0-only

//! The storage saver end to end: optimized copies, discarding originals and
//! getting them back, the quota following, pictures in the format asked for,
//! and captures that arrive apart put together.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use noflex_core::{MediaFileId, WorkId};
use noflex_server::photos::{Deriver, Ingest, Optimizer, PhotoKeys};
use noflex_storage::{
    Derivation, Optimization, PhotoDerivativeKind, PhotoFidelity, PhotoFile, PhotoFileOrigin,
    PhotoFileRole, PhotoImageFormat, PhotoMedia, PhotoScope, PhotoUpload, UploadStart,
};
use sha2::{Digest as _, Sha256};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

use super::photos::{Fixture, fixture, noise_png, send};

/// Whether the ffmpeg on hand encodes AV1 with SVT-AV1, which the storage
/// saver needs.
pub(super) fn writes_avif() -> bool {
    let ok = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-h", "encoder=libsvtav1"])
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("SVT"));
    if !ok {
        eprintln!("skipped: no ffmpeg that writes AVIF with SVT-AV1");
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

/// Begin and send `bytes` as `name`, returning what the store answered and
/// the asset it landed as.
pub(super) async fn upload(f: &Fixture, name: &str, bytes: &[u8]) -> (PhotoUpload, WorkId) {
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: name.into(),
        size_bytes: bytes.len() as u64,
        checksum: hex::encode(Sha256::digest(bytes)),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: Some(time::macros::datetime!(2026-08-01 12:00 UTC)),
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    let started = match f
        .store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin")
    {
        UploadStart::New(started) => started,
        other => panic!("expected a new upload, got {other:?}"),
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
    let work = WorkId::from_uuid(
        uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"),
    );
    (started, work)
}

async fn get(f: &Fixture, uri: &str, accept: Option<&str>) -> axum::response::Response {
    let mut request = Request::builder()
        .uri(uri)
        .header(header::AUTHORIZATION, super::photos::bearer(&f.owner));
    if let Some(accept) = accept {
        request = request.header(header::ACCEPT, accept);
    }
    f.app
        .clone()
        .oneshot(request.body(Body::empty()).expect("request"))
        .await
        .expect("response")
}

const BROWSER_ACCEPT: &str = "image/avif,image/webp,image/apng,image/*,*/*;q=0.8";

#[tokio::test]
async fn an_optimized_photo_loses_its_original_after_the_grace_period_and_gets_it_back() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let png = noise_png();
    let (_, work) = upload(&f, "noise.png", &png).await;
    let usage = f.store.photo_usage(f.library).await.expect("usage");
    assert_eq!(
        (usage.stored_bytes, usage.original_bytes),
        (png.len() as u64, png.len() as u64)
    );

    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let files = f.store.photo_files(work).await.expect("files");
    let copy = files
        .iter()
        .find(|f| f.origin == PhotoFileOrigin::Optimized)
        .expect("an optimized copy")
        .clone();
    assert_eq!(copy.mime, "image/avif");
    assert_eq!((copy.width, copy.height), (Some(300), Some(300)));
    let usage = f.store.photo_usage(f.library).await.expect("usage");
    assert_eq!(
        usage.stored_bytes,
        png.len() as u64,
        "a copy doesn't count while the original is kept"
    );

    // The grace period runs 30 days from landing.
    assert_eq!(optimizer.discard_due(OffsetDateTime::now_utc()).await, 0);
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 1);
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(!asset.has_original);
    let originals = f
        .dir
        .path()
        .join("photos")
        .join(f.library.to_string())
        .join("2026");
    assert_eq!(
        std::fs::read_dir(originals)
            .map(Iterator::count)
            .unwrap_or(0),
        0,
        "the original's sealed file is gone"
    );
    assert_eq!(
        get(&f, &format!("/photos/assets/{work}/original"), None)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let preview = get(&f, &format!("/photos/assets/{work}/preview"), None).await;
    assert_eq!(
        preview.status(),
        StatusCode::OK,
        "still shown from its copy"
    );
    let usage = f.store.photo_usage(f.library).await.expect("usage");
    assert_eq!(
        (
            usage.stored_bytes,
            usage.original_bytes,
            usage.optimized_bytes
        ),
        (copy.size_bytes, 0, copy.size_bytes),
        "the copy counts in the original's place"
    );

    // Sending the original again brings it back, kept as original.
    let (restore, landed) = upload(&f, "noise.png", &png).await;
    assert_eq!(restore.restores, Some(work));
    assert_eq!(landed, work);
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_original);
    assert_eq!(asset.fidelity, PhotoFidelity::Original);
    let original = get(&f, &format!("/photos/assets/{work}/original"), None).await;
    assert_eq!(original.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(original.into_body(), usize::MAX)
            .await
            .expect("body"),
        png.as_slice()
    );
    let usage = f.store.photo_usage(f.library).await.expect("usage");
    assert_eq!(
        (usage.stored_bytes, usage.derived_bytes > copy.size_bytes),
        (png.len() as u64, true)
    );
    assert_eq!(
        optimizer.discard_due(later + Duration::days(365)).await,
        0,
        "an original kept as original stays"
    );
}

/// Four 300×300 frames of noise as an animated GIF, written by hand: the
/// image crate here reads and writes no GIF.
fn animated_gif() -> Vec<u8> {
    let side: u16 = 300;
    let mut out = b"GIF89a".to_vec();
    out.extend_from_slice(&side.to_le_bytes());
    out.extend_from_slice(&side.to_le_bytes());
    // A global table of 256 colours.
    out.extend_from_slice(&[0xF7, 0, 0]);
    for i in 0..=255u8 {
        out.extend_from_slice(&[i, i.wrapping_mul(7), i.wrapping_mul(13)]);
    }
    out.extend_from_slice(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0");
    let mut seed = 0x9E37_79B9_u32;
    for _ in 0..4 {
        out.extend_from_slice(&[0x21, 0xF9, 4, 0, 10, 0, 0, 0]);
        out.push(0x2C);
        out.extend_from_slice(&[0, 0, 0, 0]);
        out.extend_from_slice(&side.to_le_bytes());
        out.extend_from_slice(&side.to_le_bytes());
        out.push(0);
        out.push(8);
        // Nine-bit literals only, with a clear code before the table would
        // need a tenth bit.
        let (mut bits, mut held, mut data) = (0u32, 0u32, Vec::new());
        let mut emit = |code: u32, data: &mut Vec<u8>| {
            bits |= code << held;
            held += 9;
            while held >= 8 {
                data.push(bits as u8);
                bits >>= 8;
                held -= 8;
            }
        };
        for i in 0..u32::from(side) * u32::from(side) {
            if i % 250 == 0 {
                emit(256, &mut data);
            }
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            emit(seed & 0xFF, &mut data);
        }
        emit(257, &mut data);
        if held > 0 {
            data.push(bits as u8);
        }
        for block in data.chunks(255) {
            out.push(u8::try_from(block.len()).expect("a block"));
            out.extend_from_slice(block);
        }
        out.push(0);
    }
    out.push(0x3B);
    out
}

/// An optimized animation keeps its original: a still copy would be its
/// first frame alone.
#[tokio::test]
async fn an_animation_keeps_its_original() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let gif = animated_gif();
    let (_, work) = upload(&f, "loop.gif", &gif).await;
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.is_animated);
    assert_eq!(asset.fidelity, PhotoFidelity::Optimized);

    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest);
    optimizer.optimize_once().await;
    assert!(
        f.store
            .photo_files(work)
            .await
            .expect("files")
            .iter()
            .all(|file| file.origin != PhotoFileOrigin::Optimized),
        "no copy of one frame"
    );
    assert_eq!(
        optimizer
            .discard_due(OffsetDateTime::now_utc() + Duration::days(31))
            .await,
        0
    );
    let original = get(&f, &format!("/photos/assets/{work}/original"), None).await;
    assert_eq!(original.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(original.into_body(), usize::MAX)
            .await
            .expect("body"),
        gif.as_slice()
    );
}

#[tokio::test]
async fn pictures_come_as_avif_when_asked_for_and_previews_when_first_wanted() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let mut photos = f
        .store
        .get_photo_library(f.library)
        .await
        .expect("library")
        .expect("there");
    photos.pregenerate_previews = false;
    f.store.update_photo_library(&photos).await.expect("update");
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "noise.png", &noise_png()).await;
    Deriver::new(ingest, "ffmpeg".into()).run_once().await;

    let thumb = format!("/photos/assets/{work}/thumb");
    let avif = get(&f, &thumb, Some(BROWSER_ACCEPT)).await;
    assert_eq!(avif.status(), StatusCode::OK);
    assert_eq!(avif.headers()[header::CONTENT_TYPE], "image/avif");
    assert_eq!(avif.headers()[header::VARY], "Accept");
    let bytes = to_bytes(avif.into_body(), usize::MAX).await.expect("body");
    assert_eq!(&bytes[4..12], b"ftypavif");
    for accept in [
        None,
        Some("image/webp,*/*"),
        Some("image/avif;q=0, image/jpeg"),
    ] {
        let jpeg = get(&f, &thumb, accept).await;
        assert_eq!(
            jpeg.headers()[header::CONTENT_TYPE],
            "image/jpeg",
            "{accept:?}"
        );
        assert_eq!(jpeg.headers()[header::VARY], "Accept");
    }

    // This library makes previews when they're first wanted.
    for format in [PhotoImageFormat::Avif, PhotoImageFormat::Jpeg] {
        assert!(
            f.store
                .photo_derivative(work, PhotoDerivativeKind::Preview, format)
                .await
                .expect("preview")
                .is_none()
        );
    }
    let preview = get(
        &f,
        &format!("/photos/assets/{work}/preview"),
        Some(BROWSER_ACCEPT),
    )
    .await;
    assert_eq!(preview.status(), StatusCode::OK);
    assert_eq!(preview.headers()[header::CONTENT_TYPE], "image/avif");
    assert!(
        f.store
            .photo_derivative(work, PhotoDerivativeKind::Preview, PhotoImageFormat::Avif)
            .await
            .expect("preview")
            .is_some(),
        "kept, sealed, for next time"
    );
}

fn atom(kind: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len() + 8)
        .expect("small")
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

/// A Live Photo's clip as an iPhone writes it: QuickTime with keyed
/// metadata naming its ContentIdentifier.
pub(super) fn live_clip(content_id: &str) -> Vec<u8> {
    let key = "com.apple.quicktime.content.identifier";
    let mut keys = vec![0u8; 4];
    keys.extend_from_slice(&1u32.to_be_bytes());
    keys.extend_from_slice(&u32::try_from(key.len() + 8).expect("small").to_be_bytes());
    keys.extend_from_slice(b"mdta");
    keys.extend_from_slice(key.as_bytes());
    let mut data = 1u32.to_be_bytes().to_vec();
    data.extend_from_slice(&[0; 4]);
    data.extend_from_slice(content_id.as_bytes());
    let ilst = atom(&1u32.to_be_bytes(), &atom(b"data", &data));
    let mut meta = atom(b"hdlr", &[0; 25]);
    meta.extend(atom(b"keys", &keys));
    meta.extend(atom(b"ilst", &ilst));
    let mut file = atom(b"ftyp", b"qt  \0\0\0\0qt  ");
    file.extend(atom(b"mdat", content_id.as_bytes()));
    file.extend(atom(b"moov", &atom(b"meta", &meta)));
    file
}

/// A JPEG whose EXIF maker note is Apple's, naming its ContentIdentifier.
pub(super) fn live_still(content_id: &str) -> Vec<u8> {
    let mut note = b"Apple iOS\0\0\x01MM".to_vec();
    note.extend_from_slice(&1u16.to_be_bytes());
    let value = [content_id.as_bytes(), b"\0"].concat();
    note.extend_from_slice(&0x0011u16.to_be_bytes());
    note.extend_from_slice(&2u16.to_be_bytes());
    note.extend_from_slice(&u32::try_from(value.len()).expect("small").to_be_bytes());
    note.extend_from_slice(&(16u32 + 12 + 4).to_be_bytes());
    note.extend_from_slice(&[0; 4]);
    note.extend_from_slice(&value);
    // IFD0 points at the Exif IFD, whose MakerNote follows it.
    let mut tiff = b"MM\0\x2A\0\0\0\x08".to_vec();
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&[0x87, 0x69, 0, 4, 0, 0, 0, 1]);
    tiff.extend_from_slice(&26u32.to_be_bytes());
    tiff.extend_from_slice(&[0; 4]);
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&[0x92, 0x7C, 0, 7]);
    tiff.extend_from_slice(&u32::try_from(note.len()).expect("small").to_be_bytes());
    tiff.extend_from_slice(&44u32.to_be_bytes());
    tiff.extend_from_slice(&[0; 4]);
    tiff.extend_from_slice(&note);
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(64, 48, image::Rgb([200, 120, 40]))
        .write_to(&mut picture, image::ImageFormat::Jpeg)
        .expect("jpeg");
    let picture = picture.into_inner();
    let mut out = picture[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&u16::try_from(tiff.len() + 8).expect("small").to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&picture[2..]);
    out
}

#[tokio::test]
async fn a_live_photos_still_and_clip_pair_whichever_comes_first() {
    let f = fixture().await;

    let clip = live_clip("AAAA-0001");
    let (_, still) = upload(&f, "IMG_0001.JPG", &live_still("AAAA-0001")).await;
    let (_, joined) = upload(&f, "IMG_0001.MOV", &clip).await;
    assert_eq!(joined, still, "the clip joins its still");
    let motion = get(&f, &format!("/photos/assets/{still}/motion"), None).await;
    assert_eq!(motion.status(), StatusCode::OK);
    assert_eq!(motion.headers()[header::CONTENT_TYPE], "video/quicktime");
    assert_eq!(
        to_bytes(motion.into_body(), usize::MAX)
            .await
            .expect("body"),
        clip.as_slice()
    );

    let clip = live_clip("BBBB-0002");
    let (_, first) = upload(&f, "IMG_0002.MOV", &clip).await;
    assert_eq!(
        f.store
            .get_photo_asset(first)
            .await
            .expect("asset")
            .expect("alone, for now")
            .media,
        PhotoMedia::Video
    );
    let (_, still) = upload(&f, "IMG_0002.JPG", &live_still("BBBB-0002")).await;
    assert!(
        f.store
            .get_photo_asset(first)
            .await
            .expect("asset")
            .is_none(),
        "the clip that came first is taken in"
    );
    let asset = f
        .store
        .get_photo_asset(still)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_motion);
    let files = f.store.photo_files(still).await.expect("files");
    assert!(
        files
            .iter()
            .any(|f| f.role == PhotoFileRole::Motion && f.origin == PhotoFileOrigin::Upload)
    );
    let month = f
        .store
        .photo_month_assets(f.owner.id, PhotoScope::Timeline, &asset.taken_month)
        .await
        .expect("month");
    assert_eq!(month.len(), 2, "two Live Photos, no clips of their own");

    // A Pixel burst shows as its cover, with a count.
    let png = noise_png();
    let mut other = png.clone();
    other.extend_from_slice(b"another frame");
    upload(&f, "00001IMG_00001_BURST20260801120000000.png", &png).await;
    let (_, cover) = upload(
        &f,
        "00000IMG_00000_BURST20260801120000000_COVER.png",
        &other,
    )
    .await;
    let month = f
        .store
        .photo_month_assets(f.owner.id, PhotoScope::Timeline, &asset.taken_month)
        .await
        .expect("month");
    assert_eq!(month.len(), 3);
    let shown = month.iter().find(|a| a.work_id == cover).expect("cover");
    assert_eq!(shown.burst_count, 2);
}

/// A Live Photo's clip that came first and lost its original to the
/// storage saver joins its still as its optimized copy, which is all there
/// is of it now.
#[tokio::test]
async fn a_clip_kept_only_as_its_copy_joins_its_still() {
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let (_, clip) = upload(&f, "IMG_0003.MOV", &live_clip("CCCC-0003")).await;
    let original = f.store.photo_files(clip).await.expect("files")[0].clone();

    // In the optimizer's place, as its fake clip isn't one ffmpeg reads.
    let id = MediaFileId::new();
    let key = ingest.library_key(f.library).await.expect("key");
    let path = ingest.made_path(f.library, clip, &format!("optimized-{id}"), key.writes());
    let made = b"an AV1 copy of the clip".to_vec();
    ingest
        .store(
            &key,
            path.clone(),
            id.into_uuid().as_bytes().to_vec(),
            made.clone(),
        )
        .await
        .expect("seal");
    let copy = PhotoFile {
        media_file_id: id,
        origin: PhotoFileOrigin::Optimized,
        source_id: Some(original.media_file_id),
        mime: "video/mp4".into(),
        size_bytes: made.len() as u64,
        path: path.to_string_lossy().into_owned(),
        checksum: None,
        verified: true,
        ..original.clone()
    };
    f.store
        .record_photo_optimization(clip, key.sealed_under(), &Optimization::Made(vec![copy]))
        .await
        .expect("record");
    f.store
        .record_photo_derivation(
            clip,
            key.sealed_under(),
            &Derivation::Made {
                thumbhash: vec![1],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derive");
    let later = OffsetDateTime::now_utc() + Duration::days(60);
    assert_eq!(
        f.store
            .discard_photo_originals(clip, later)
            .await
            .expect("discard")
            .len(),
        1
    );

    let (_, still) = upload(&f, "IMG_0003.JPG", &live_still("CCCC-0003")).await;
    assert!(
        f.store
            .get_photo_asset(clip)
            .await
            .expect("asset")
            .is_none()
    );
    assert!(
        f.store
            .photo_files(still)
            .await
            .expect("files")
            .iter()
            .any(|file| file.media_file_id == id && file.role == PhotoFileRole::Motion),
        "the copy is the still's clip now"
    );
    assert!(path.exists(), "and its file stays where it was");
    let motion = get(&f, &format!("/photos/assets/{still}/motion"), None).await;
    assert_eq!(motion.status(), StatusCode::OK);
    assert_eq!(
        to_bytes(motion.into_body(), usize::MAX)
            .await
            .expect("body"),
        made.as_slice()
    );
}

/// Stand in for the optimizer, whose ffmpeg can't read the fake clip: seal
/// a verified copy of each of `work`'s uploads and record its pictures made.
async fn copy_every_upload(f: &Fixture, ingest: &Ingest, work: WorkId) {
    let key = ingest.library_key(f.library).await.expect("key");
    let mut copies = Vec::new();
    for upload in f.store.photo_files(work).await.expect("files") {
        let id = MediaFileId::new();
        let path = ingest.made_path(f.library, work, &format!("optimized-{id}"), key.writes());
        let made = format!("a copy of {}", upload.media_file_id).into_bytes();
        ingest
            .store(
                &key,
                path.clone(),
                id.into_uuid().as_bytes().to_vec(),
                made.clone(),
            )
            .await
            .expect("seal");
        copies.push(PhotoFile {
            media_file_id: id,
            origin: PhotoFileOrigin::Optimized,
            source_id: Some(upload.media_file_id),
            size_bytes: made.len() as u64,
            path: path.to_string_lossy().into_owned(),
            checksum: None,
            verified: true,
            ..upload
        });
    }
    f.store
        .record_photo_optimization(work, key.sealed_under(), &Optimization::Made(copies))
        .await
        .expect("record");
    f.store
        .record_photo_derivation(
            work,
            key.sealed_under(),
            &Derivation::Made {
                thumbhash: vec![1],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derive");
}

/// Once the storage saver discards a Live Photo's clip, a phone backing up
/// its roll still finds it had, and sending it anyway finds its still
/// rather than landing it again beside its copy.
#[tokio::test]
async fn a_discarded_clip_is_had_when_backed_up_again() {
    let f = fixture().await;
    let ingest = ingest(&f).await;
    let clip = live_clip("EEEE-0005");
    let (_, still) = upload(&f, "IMG_0005.JPG", &live_still("EEEE-0005")).await;
    let (_, joined) = upload(&f, "IMG_0005.MOV", &clip).await;
    assert_eq!(joined, still);
    copy_every_upload(&f, &ingest, still).await;
    let later = OffsetDateTime::now_utc() + Duration::days(60);
    assert_eq!(Optimizer::new(ingest.clone()).discard_due(later).await, 2);
    let files = f.store.photo_files(still).await.expect("files");
    assert!(
        files.iter().all(|f| f.origin == PhotoFileOrigin::Optimized),
        "both originals went: {files:?}"
    );

    let sum = hex::encode(Sha256::digest(&clip));
    assert_eq!(
        f.store
            .photo_checksums_present(f.library, std::slice::from_ref(&sum), false, false)
            .await
            .expect("present"),
        vec![sum.clone()],
        "backup doesn't send the clip again"
    );
    let again = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: "IMG_0005.MOV".into(),
        size_bytes: clip.len() as u64,
        checksum: sum,
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: None,
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    assert_eq!(
        f.store
            .begin_photo_upload(&again, None)
            .await
            .expect("begin"),
        UploadStart::Existing(still),
        "sent anyway, it finds its still"
    );
    assert_eq!(f.store.photo_files(still).await.expect("files"), files);
}

/// `jpeg` with `tiff` as its EXIF.
fn with_exif(jpeg: &[u8], tiff: &[u8]) -> Vec<u8> {
    let mut out = jpeg[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&u16::try_from(tiff.len() + 8).expect("small").to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(tiff);
    out.extend_from_slice(&jpeg[2..]);
    out
}

/// EXIF placing a photo at 37°N 122°W.
fn exif_with_a_place() -> Vec<u8> {
    let mut tiff = b"MM\0\x2A\0\0\0\x08".to_vec();
    // IFD0: just the GPS IFD's pointer.
    tiff.extend_from_slice(&1u16.to_be_bytes());
    tiff.extend_from_slice(&[0x88, 0x25, 0, 4, 0, 0, 0, 1]);
    tiff.extend_from_slice(&26u32.to_be_bytes());
    tiff.extend_from_slice(&[0; 4]);
    // GPS IFD: latitude and longitude, whole degrees.
    tiff.extend_from_slice(&4u16.to_be_bytes());
    let data = 26 + 2 + 4 * 12 + 4;
    tiff.extend_from_slice(&[0, 1, 0, 2, 0, 0, 0, 2, b'N', 0, 0, 0]);
    tiff.extend_from_slice(&[0, 2, 0, 5, 0, 0, 0, 3]);
    tiff.extend_from_slice(&u32::try_from(data).expect("small").to_be_bytes());
    tiff.extend_from_slice(&[0, 3, 0, 2, 0, 0, 0, 2, b'W', 0, 0, 0]);
    tiff.extend_from_slice(&[0, 4, 0, 5, 0, 0, 0, 3]);
    tiff.extend_from_slice(&u32::try_from(data + 24).expect("small").to_be_bytes());
    tiff.extend_from_slice(&[0; 4]);
    for degrees in [37u32, 122] {
        for (num, den) in [(degrees, 1u32), (0, 1), (0, 1)] {
            tiff.extend_from_slice(&num.to_be_bytes());
            tiff.extend_from_slice(&den.to_be_bytes());
        }
    }
    tiff
}

/// A public link's pictures come in the format asked for and carry none of
/// the photo's metadata, even made from an optimized copy that keeps it.
#[tokio::test]
async fn a_public_link_shows_pictures_without_their_place_from_a_copy_too() {
    if !writes_avif() {
        return;
    }
    let f = fixture().await;
    let mut photos = f
        .store
        .get_photo_library(f.library)
        .await
        .expect("library")
        .expect("there");
    photos.pregenerate_previews = false;
    // Past the cap, so it's copied however compact it is.
    photos.saver_max_megapixels = Some(1);
    f.store.update_photo_library(&photos).await.expect("update");
    let image = image::RgbImage::from_fn(1280, 960, |x, y| {
        image::Rgb([(x / 6) as u8, (y / 4) as u8, ((x + y) / 10) as u8])
    });
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 98)
        .encode_image(&image)
        .expect("jpeg");
    let original = with_exif(&jpeg.into_inner(), &exif_with_a_place());
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "place.jpg", &original).await;
    assert!(
        f.store
            .get_photo_asset(work)
            .await
            .expect("asset")
            .expect("there")
            .location
            .is_some()
    );
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest);
    assert_eq!(optimizer.optimize_once().await, 1);
    assert_eq!(
        optimizer
            .discard_due(OffsetDateTime::now_utc() + Duration::days(31))
            .await,
        1
    );
    let copy = f
        .store
        .photo_files(work)
        .await
        .expect("files")
        .into_iter()
        .find(|file| file.origin == PhotoFileOrigin::Optimized)
        .expect("the copy");
    let response = get(
        &f,
        &format!("/photos/assets/{work}/files/{}", copy.media_file_id),
        None,
    )
    .await;
    let kept = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("copy");
    assert!(
        kept.windows(4).any(|w| w == b"Exif"),
        "the copy kept in the original's place keeps its EXIF"
    );

    let now = OffsetDateTime::now_utc();
    let link = noflex_storage::ShareLink {
        id: noflex_core::ShareLinkId::new(),
        owner_id: f.owner.id,
        album_id: None,
        title: None,
        created_at: now,
        expires_at: None,
        password_hash: None,
        allow_download: false,
        item_count: 0,
    };
    f.store
        .create_share_link(&link, &[work])
        .await
        .expect("link");
    let token = noflex_auth::issue_bucketed_media_token(
        &super::photos::jwt(),
        noflex_core::UserId::from_uuid(uuid::Uuid::nil()),
        None,
        &noflex_graphql::shared_photo_token_target(link.id),
        now,
    )
    .expect("token");
    for (accept, mime) in [(Some(BROWSER_ACCEPT), "image/avif"), (None, "image/jpeg")] {
        for file in ["thumb", "preview"] {
            let uri = format!("/photos/shared/{}/{work}/{file}?token={token}", link.id);
            let mut request = Request::builder().uri(uri);
            if let Some(accept) = accept {
                request = request.header(header::ACCEPT, accept);
            }
            let served = f
                .app
                .clone()
                .oneshot(request.body(Body::empty()).expect("request"))
                .await
                .expect("response");
            assert_eq!(served.status(), StatusCode::OK, "{file} {accept:?}");
            assert_eq!(served.headers()[header::CONTENT_TYPE], mime);
            assert_eq!(served.headers()[header::VARY], "Accept");
            let body = to_bytes(served.into_body(), usize::MAX)
                .await
                .expect("body");
            assert!(
                !body.windows(4).any(|w| w == b"Exif"),
                "a shared {file} carries no EXIF, so no place"
            );
        }
    }
}
