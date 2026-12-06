// SPDX-License-Identifier: AGPL-3.0-only

//! What an upload's bytes may make ffmpeg do: read them as the photo or
//! video they are, and nothing else.

use std::sync::Arc;

use axum::http::StatusCode;
use noflex_core::MediaFileId;
use noflex_server::photos::{Deriver, Ingest, PhotoKeys};
use noflex_storage::{PhotoDerivativeKind, PhotoImageFormat, PhotoUpload};
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;

use super::photos::{Fixture, fixture, noise_png, send};

/// `bytes` sent as `name`, answering with the status it got.
async fn upload(f: &Fixture, name: &str, bytes: Vec<u8>) -> (MediaFileId, StatusCode) {
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: name.into(),
        size_bytes: bytes.len() as u64,
        checksum: hex::encode(Sha256::digest(&bytes)),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: None,
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    f.store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let uri = format!("/photos/uploads/{}", upload.id);
    let status = send(f, &f.owner, "PUT", &uri, None, bytes).await.status();
    (upload.id, status)
}

async fn deriver(f: &Fixture) -> Deriver {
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
    Deriver::new(ingest, "ffmpeg".into())
}

/// The file ffmpeg makes from the noise PNG with `args`, or `None` without
/// an ffmpeg that can.
fn made_by_ffmpeg(dir: &std::path::Path, name: &str, args: &[&str]) -> Option<Vec<u8>> {
    let png = dir.join("in.png");
    std::fs::write(&png, noise_png()).expect("png");
    let out = dir.join(name);
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y"])
        .args(args.iter().take_while(|a| **a != "-i"))
        .arg("-i")
        .arg(&png)
        .args(args.iter().skip_while(|a| **a != "-i").skip(1))
        .arg(&out)
        .status();
    made.is_ok_and(|s| s.success())
        .then(|| std::fs::read(&out).expect("made"))
}

#[tokio::test]
async fn an_upload_whose_bytes_arent_its_kind_is_refused() {
    let f = fixture().await;
    // A concat script would have ffmpeg read whatever it names: another
    // user's photo in a memory file of this process, for one.
    let script = b"ffconcat version 1.0\nfile 12\n".to_vec();
    let (id, status) = upload(&f, "x.heic", script).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    assert_eq!(f.store.get_photo_upload(id).await.expect("get"), None);
    assert_eq!(
        f.store.work_for_media_file(id).await.expect("work"),
        None,
        "nothing landed"
    );
    // A still under a video's name, and a playlist, go the same way.
    let (_, status) = upload(&f, "clip.mp4", noise_png()).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let (_, status) = upload(&f, "clip.mov", b"#EXTM3U\n#EXTINF:1,\n12\n".to_vec()).await;
    assert_eq!(status, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    // A still mislabeled as another kind of still is still a still.
    let (_, status) = upload(&f, "noise.jpg", noise_png()).await;
    assert_eq!(status, StatusCode::CREATED);
}

/// Every kind ffmpeg reads still has its pictures made with its demuxer
/// named: HEIF-family stills, TIFF, and videos lent over the loopback.
/// Skipped without an ffmpeg that writes the fixtures.
#[tokio::test]
async fn stills_and_videos_ffmpeg_reads_still_get_pictures() {
    let dir = tempfile::tempdir().expect("tempdir");
    let fixtures = [
        (
            "noise.avif",
            made_by_ffmpeg(
                dir.path(),
                "out.avif",
                &["-i", "-c:v", "libsvtav1", "-frames:v", "1"],
            ),
        ),
        (
            "noise.tif",
            made_by_ffmpeg(dir.path(), "out.tif", &["-i", "-frames:v", "1"]),
        ),
        (
            "clip.mp4",
            made_by_ffmpeg(
                dir.path(),
                "out.mp4",
                &["-loop", "1", "-i", "-t", "1", "-pix_fmt", "yuv420p"],
            ),
        ),
    ];
    if fixtures.iter().any(|(_, bytes)| bytes.is_none()) {
        eprintln!("skipped: no ffmpeg that writes AVIF, TIFF and MP4");
        return;
    }
    let f = fixture().await;
    let deriver = deriver(&f).await;
    for (name, bytes) in fixtures {
        let (id, status) = upload(&f, name, bytes.expect("made")).await;
        assert_eq!(status, StatusCode::CREATED, "{name}");
        assert_eq!(deriver.run_once().await, 1, "{name}");
        let work = f
            .store
            .work_for_media_file(id)
            .await
            .expect("work")
            .expect("there");
        let thumb = f
            .store
            .photo_derivative(work.id, PhotoDerivativeKind::Thumb, PhotoImageFormat::Jpeg)
            .await
            .expect("thumb")
            .unwrap_or_else(|| panic!("{name} has a thumbnail"));
        assert_eq!((thumb.width, thumb.height), (300, 300), "{name}");
    }
}
