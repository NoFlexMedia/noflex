// SPDX-License-Identifier: AGPL-3.0-only

//! Phones' videos, end to end: what they're probed as, the frame standing
//! for them, which get an AV1 copy, what the copy keeps, and when it stands
//! in for the original.
//!
//! The clips are made here with the ffmpeg on hand, as phones write them:
//! an iPhone's portrait 10-bit HLG HEVC in QuickTime, stored landscape and
//! turned by its matrix, with AAC and Apple's keys; and H.264 and AV1 for
//! what browsers already play. A test without an ffmpeg that writes them
//! is skipped.

use std::sync::Arc;

use axum::{
    body::{Body, to_bytes},
    http::{Request, header},
};
use noflex_core::WorkId;
use noflex_server::photos::{Deriver, Ingest, Optimizer, PhotoKeys};
use noflex_storage::{PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoMedia};
use time::{Duration, OffsetDateTime};
use tower::ServiceExt as _;

use super::{
    photo_saver::upload,
    photos::{Fixture, bearer, fixture},
};

/// What's shown: a test pattern with a red bar along its top.
const SHOWN: &str = "testsrc2=s=180x320:r=30:d=1,drawbox=x=0:y=0:w=iw:h=24:color=red:t=fill";

fn ffmpeg(args: &[&str]) -> bool {
    std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-y"])
        .args(args)
        .status()
        .is_ok_and(|s| s.success())
}

/// Whether the ffmpeg on hand writes HEVC with x265 and AV1 with SVT-AV1.
fn encoders() -> bool {
    let has = |encoder: &str, says: &str| {
        std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-h", &format!("encoder={encoder}")])
            .output()
            .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains(says))
    };
    let ok = has("libx265", "x265") && has("libsvtav1", "SVT") && cfg!(target_os = "linux");
    if !ok {
        eprintln!("skipped: no ffmpeg with x265 and SVT-AV1");
    }
    ok
}

/// An iPhone's portrait clip: one second of 10-bit HLG HEVC stored
/// landscape and turned a quarter clockwise by its matrix, mono AAC, when
/// and where it was taken in Apple's keys, and `extra` options; `None`
/// without the encoders.
pub(crate) fn phone_clip(dir: &std::path::Path, extra: &[&str], name: &str) -> Option<Vec<u8>> {
    if !encoders() {
        return None;
    }
    let stored = dir.join(format!("stored-{name}"));
    let out = dir.join(name);
    let stored_s = stored.to_string_lossy();
    let out_s = out.to_string_lossy();
    let made = ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        &format!("{SHOWN},transpose=cclock"),
        "-f",
        "lavfi",
        "-i",
        "sine=f=440:d=1:sample_rate=48000",
        "-vf",
        "zscale=tin=bt709:t=arib-std-b67:pin=bt709:p=bt2020:min=bt709:m=bt2020nc:r=tv:npl=203,\
         format=yuv420p10le",
        "-c:v",
        "libx265",
        "-x265-params",
        "log-level=error:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc",
        "-color_primaries",
        "bt2020",
        "-color_trc",
        "arib-std-b67",
        "-colorspace",
        "bt2020nc",
        "-tag:v",
        "hvc1",
        "-c:a",
        "aac",
        "-ac",
        "1",
        "-shortest",
        &stored_s,
    ]) && {
        let mut args = vec![
            "-display_rotation",
            "-90",
            "-i",
            &stored_s,
            "-c",
            "copy",
            "-movflags",
            "use_metadata_tags",
            "-metadata",
            "com.apple.quicktime.creationdate=2026-07-04T18:30:12+0200",
            "-metadata",
            "com.apple.quicktime.location.ISO6709=+48.8584+002.2945+035.000/",
        ];
        args.extend_from_slice(extra);
        args.push(&out_s);
        ffmpeg(&args)
    };
    made.then(|| std::fs::read(&out).expect("clip"))
}

/// A landscape clip in `codec`'s options, as a browser plays it already.
fn plain_clip(dir: &std::path::Path, codec: &[&str], name: &str) -> Option<Vec<u8>> {
    if !encoders() {
        return None;
    }
    let out = dir.join(name);
    let mut args = vec!["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=1"];
    args.extend_from_slice(codec);
    let out_s = out.to_string_lossy();
    args.extend(["-pix_fmt", "yuv420p", &out_s]);
    ffmpeg(&args).then(|| std::fs::read(&out).expect("clip"))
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

/// What ffprobe says of `bytes`.
fn ffprobe(dir: &std::path::Path, bytes: &[u8]) -> serde_json::Value {
    let path = dir.join("probed.mp4");
    std::fs::write(&path, bytes).expect("write");
    let output = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_streams",
            "-show_format",
            "-of",
            "json",
        ])
        .arg(&path)
        .output()
        .expect("ffprobe");
    serde_json::from_slice(&output.stdout).expect("json")
}

async fn files(f: &Fixture, work: WorkId) -> Vec<PhotoFile> {
    f.store.photo_files(work).await.expect("files")
}

fn primary(files: &[PhotoFile], origin: PhotoFileOrigin) -> Option<&PhotoFile> {
    files
        .iter()
        .find(|f| f.role == PhotoFileRole::Primary && f.origin == origin)
}

async fn stored_codecs(f: &Fixture, file: &PhotoFile) -> Option<String> {
    let media = f
        .store
        .media_file_by_id(file.media_file_id)
        .await
        .expect("media")
        .expect("there");
    media.probe.0["codecs"].as_str().map(str::to_string)
}

/// An iPhone's HLG HEVC: its true size upright, a poster frame the right
/// way up and tone-mapped, codecs browsers are asked about, and a copy for
/// the browsers that can't play HEVC that keeps its HDR, its upright
/// picture, frame rate, audio and Apple's keys. It stands in for the
/// original only if it's much smaller.
#[tokio::test]
async fn an_iphone_hlg_clip_is_probed_pictured_and_copied() {
    let f = fixture().await;
    let Some(clip) = phone_clip(f.dir.path(), &[], "IMG_0001.MOV") else {
        return;
    };
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "IMG_0001.MOV", &clip).await;
    assert_eq!(
        Deriver::new(ingest.clone(), "ffmpeg".into())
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
    assert_eq!(asset.media, PhotoMedia::Video);
    assert_eq!((asset.width, asset.height), (Some(180), Some(320)));
    assert_eq!(asset.taken_offset_minutes, Some(120));
    assert!(asset.location.is_some());

    let poster = image::load_from_memory(
        &get(&f, &format!("/photos/assets/{work}/preview"), "image/jpeg").await,
    )
    .expect("a JPEG")
    .to_rgb8();
    assert_eq!(poster.dimensions(), (180, 320));
    let top = poster.get_pixel(90, 6).0;
    assert!(top[0] > 150 && top[1] < 80, "red along the top: {top:?}");

    let all = files(&f, work).await;
    let original = primary(&all, PhotoFileOrigin::Upload).expect("the original");
    assert_eq!(
        stored_codecs(&f, original).await.as_deref(),
        Some("hvc1.2.4.L60.B0,mp4a.40.2")
    );

    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let all = files(&f, work).await;
    let copy = primary(&all, PhotoFileOrigin::Optimized).expect("a copy for browsers");
    assert_eq!((copy.width, copy.height), (Some(180), Some(320)));
    assert!(
        stored_codecs(&f, copy)
            .await
            .is_some_and(|c| c.starts_with("av01.0.") && c.ends_with(".10,mp4a.40.2")),
        "{:?}",
        stored_codecs(&f, copy).await
    );
    let bytes = get(
        &f,
        &format!("/photos/assets/{work}/files/{}", copy.media_file_id),
        "*/*",
    )
    .await;
    let probe = ffprobe(f.dir.path(), &bytes);
    let video = &probe["streams"][0];
    assert_eq!(video["codec_name"], "av1");
    assert_eq!(video["pix_fmt"], "yuv420p10le");
    assert_eq!(video["color_transfer"], "arib-std-b67");
    assert_eq!(video["color_primaries"], "bt2020");
    assert_eq!(
        (video["width"].as_u64(), video["height"].as_u64()),
        (Some(180), Some(320))
    );
    assert!(
        video["side_data_list"].is_null(),
        "turned upright, no matrix left"
    );
    assert_eq!(video["r_frame_rate"], "30/1");
    assert_eq!(probe["streams"][1]["codec_name"], "aac");
    assert_eq!(
        probe["format"]["tags"]["com.apple.quicktime.creationdate"],
        "2026-07-04T18:30:12+0200"
    );

    // The grace period over, the original goes only for a copy at most two
    // thirds of its size.
    let stands_in = copy.size_bytes * 3 <= original.size_bytes * 2;
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, usize::from(stands_in));
    let all = files(&f, work).await;
    assert_eq!(primary(&all, PhotoFileOrigin::Upload).is_none(), stands_in);
}

/// Video every browser plays gets a copy only when it would save space:
/// AV1 never, H.264 at a phone's bits a pixel not, H.264 near lossless yes,
/// and that copy stands in for its original once the grace period is over.
#[tokio::test]
async fn video_browsers_play_is_copied_only_to_save_space() {
    let f = fixture().await;
    let dir = f.dir.path();
    let (Some(av1), Some(sparse), Some(dense)) = (
        plain_clip(dir, &["-c:v", "libsvtav1", "-crf", "40"], "av1.mp4"),
        plain_clip(dir, &["-c:v", "libx264", "-crf", "35"], "sparse.mp4"),
        plain_clip(dir, &["-c:v", "libx264", "-crf", "0"], "dense.mp4"),
    ) else {
        return;
    };
    let ingest = ingest(&f).await;
    let mut works = Vec::new();
    for (name, bytes) in [
        ("av1.mp4", &av1),
        ("sparse.mp4", &sparse),
        ("dense.mp4", &dense),
    ] {
        works.push(upload(&f, name, bytes).await.1);
    }
    // An original goes only once its pictures are made.
    assert_eq!(
        Deriver::new(ingest.clone(), "ffmpeg".into())
            .run_once()
            .await,
        3
    );
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 3);
    let copied = |all: &[PhotoFile]| primary(all, PhotoFileOrigin::Optimized).is_some();
    assert!(!copied(&files(&f, works[0]).await), "AV1 is kept as it is");
    assert!(
        !copied(&files(&f, works[1]).await),
        "few bits a pixel: kept"
    );
    assert!(copied(&files(&f, works[2]).await), "near lossless: copied");

    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 1);
    let dense_files = files(&f, works[2]).await;
    assert!(primary(&dense_files, PhotoFileOrigin::Upload).is_none());
    assert!(primary(&files(&f, works[1]).await, PhotoFileOrigin::Upload).is_some());
}
