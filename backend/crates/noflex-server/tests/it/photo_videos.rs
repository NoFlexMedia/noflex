// SPDX-License-Identifier: AGPL-3.0-only

//! Phones' videos, end to end: what they're probed as, the frame standing
//! for them, which get a copy, what the copy keeps, and that it's kept only
//! to stand in for the original.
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
use noflex_storage::{PhotoFile, PhotoFileOrigin, PhotoFileRole, PhotoMedia, PhotoVideoEncoding};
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
    phone_clip_as(dir, extra, name, "")
}

/// [`phone_clip`], encoded with `x265` parameters too (`lossless=1`, as
/// one recorded generously).
fn phone_clip_as(dir: &std::path::Path, extra: &[&str], name: &str, x265: &str) -> Option<Vec<u8>> {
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
        &format!(
            "log-level=error:colorprim=bt2020:transfer=arib-std-b67:colormatrix=bt2020nc{x265}"
        ),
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
/// way up and tone-mapped, and codecs browsers are asked about. In a
/// library that keeps videos' originals it gets no copy: a browser that
/// can't play HEVC has it transcoded live.
#[tokio::test]
async fn an_iphone_hlg_clip_is_probed_pictured_and_kept() {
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
    let media = f
        .store
        .media_file_by_id(original.media_file_id)
        .await
        .expect("media")
        .expect("there");
    assert_eq!(
        (
            media.probe.0["video"]["width"].as_u64(),
            media.probe.0["video"]["height"].as_u64()
        ),
        (Some(180), Some(320)),
        "probed as shown, which a transcode sizes it by"
    );

    choose(&f, work, PhotoVideoEncoding::Original).await;
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let all = files(&f, work).await;
    assert!(
        primary(&all, PhotoFileOrigin::Optimized).is_none(),
        "{all:?}"
    );
    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 0);
    assert!(primary(&files(&f, work).await, PhotoFileOrigin::Upload).is_some());
}

/// HEVC gets a copy that keeps its HDR, its upright picture, frame rate,
/// audio and Apple's keys, and that copy stands in for the original once the
/// grace period is over.
#[tokio::test]
async fn generous_hevc_is_copied_keeping_its_hdr() {
    let f = fixture().await;
    let Some(clip) = phone_clip_as(f.dir.path(), &[], "IMG_0002.MOV", ":lossless=1") else {
        return;
    };
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "IMG_0002.MOV", &clip).await;
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = Optimizer::new(ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let all = files(&f, work).await;
    let original = primary(&all, PhotoFileOrigin::Upload).expect("the original");
    let copy = primary(&all, PhotoFileOrigin::Optimized).expect("a copy");
    assert!(
        copy.size_bytes < original.size_bytes,
        "kept only to stand in"
    );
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

    let later = OffsetDateTime::now_utc() + Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 1);
    assert!(primary(&files(&f, work).await, PhotoFileOrigin::Upload).is_none());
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

/// A library that chose x264 copies generous H.264 as H.264.
#[tokio::test]
async fn a_library_choosing_x264_gets_h264_copies() {
    let f = fixture().await;
    let Some(dense) = plain_clip(f.dir.path(), &["-c:v", "libx264", "-crf", "0"], "dense.mp4")
    else {
        return;
    };
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "dense.mp4", &dense).await;
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    choose(&f, work, PhotoVideoEncoding::H264Software).await;
    assert_eq!(Optimizer::new(ingest.clone()).optimize_once().await, 1);
    let all = files(&f, work).await;
    let copy = primary(&all, PhotoFileOrigin::Optimized).expect("a copy");
    assert!(
        stored_codecs(&f, copy)
            .await
            .is_some_and(|c| c.starts_with("avc1.64")),
        "H.264 High: {:?}",
        stored_codecs(&f, copy).await
    );
}

/// Set how the library holding `work` makes its video copies.
async fn choose(f: &Fixture, work: WorkId, encoding: PhotoVideoEncoding) {
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    let mut library = f
        .store
        .get_photo_library(asset.library_id)
        .await
        .expect("library")
        .expect("there");
    library.video_encoding = Some(encoding);
    f.store
        .update_photo_library(&library)
        .await
        .expect("update");
}

/// Each frame's time in the video `bytes`, in seconds, in order.
fn frame_times(dir: &std::path::Path, bytes: &[u8]) -> Vec<f64> {
    let path = dir.join("timed.mp4");
    std::fs::write(&path, bytes).expect("write");
    let output = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            "-of",
            "csv=p=0",
        ])
        .arg(&path)
        .output()
        .expect("ffprobe");
    let mut times: Vec<f64> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|l| l.trim().trim_end_matches(',').parse().ok())
        .collect();
    times.sort_by(f64::total_cmp);
    times
}

/// A phone's frames come when they're ready, not on a grid: an Android
/// clip in 90 kHz ticks with two late frames keeps each frame's time in
/// its copy, so the picture never drifts from its sound.
#[tokio::test]
async fn a_copy_keeps_a_phones_uneven_frame_times() {
    let f = fixture().await;
    let dir = f.dir.path();
    let Some(clip) = plain_clip(
        dir,
        &[
            "-vf",
            "settb=1/90000,setpts=PTS+if(gte(N\\,10)\\,720\\,0)+if(gte(N\\,20)\\,270\\,0)",
            "-fps_mode",
            "passthrough",
            "-enc_time_base:v",
            "1/90000",
            "-video_track_timescale",
            "90000",
            "-c:v",
            "libx264",
            "-crf",
            "0",
        ],
        "PXL_20261206_101500000.mp4",
    ) else {
        return;
    };
    let original = frame_times(dir, &clip);
    assert!(
        original
            .windows(2)
            .any(|w| ((w[1] - w[0]) * 1000.0 - 41.3).abs() < 0.5),
        "the clip has a late frame: {original:?}"
    );
    let ingest = ingest(&f).await;
    let (_, work) = upload(&f, "PXL_20261206_101500000.mp4", &clip).await;
    Deriver::new(ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    assert_eq!(Optimizer::new(ingest).optimize_once().await, 1);
    let all = files(&f, work).await;
    let copy = primary(&all, PhotoFileOrigin::Optimized).expect("a copy");
    let bytes = get(
        &f,
        &format!("/photos/assets/{work}/files/{}", copy.media_file_id),
        "*/*",
    )
    .await;
    let copied = frame_times(dir, &bytes);
    assert_eq!(copied.len(), original.len());
    for (a, b) in original.iter().zip(&copied) {
        assert!((a - b).abs() < 0.0005, "{original:?} became {copied:?}");
    }
}
