// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::EditionId;
use noflex_plugin_host::media::{ChannelLayout, SampleFormat};

use super::*;

fn wave_source(path: &Path) -> Source {
    let stat = std::fs::metadata(path).unwrap();
    Source {
        work: WorkId::new(),
        library: Library {
            paths: vec![path.parent().unwrap().to_str().unwrap().into()],
            ..Default::default()
        },
        media: MediaFile {
            id: MediaFileId::new(),
            edition_id: EditionId::new(),
            path: path.to_str().unwrap().into(),
            part_index: 0,
            size_bytes: stat.len(),
            mtime: stat.modified().unwrap().into(),
            container: Some("wav".into()),
            probe: serde_json::json!({}).into(),
            subtitle_tracks: Vec::new(),
        },
    }
}

#[tokio::test]
async fn scoped_media_windows_revision_detects_same_scanner_stat_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.wav");
    std::fs::write(&path, b"abcd").unwrap();
    let source = wave_source(&path);
    let opened = source.open(None).await.unwrap();
    let (start, end) = tokio::join!(opened.read(0, 2), opened.read(2, 2));
    assert_eq!(start.unwrap(), b"ab");
    assert_eq!(end.unwrap(), b"cd");
    assert_eq!(source.open(None).await.unwrap().revision, opened.revision);
    let original = opened.revision;
    drop(opened);

    tokio::time::sleep(Duration::from_millis(30)).await;
    std::fs::write(&path, b"efgh").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(source.media.mtime.into())
        .unwrap();
    assert!(matches!(
        source.open(Some(original)).await,
        Err(MediaError::Stale)
    ));
    let opened = source.open(None).await.unwrap();

    let replacement = dir.path().join("replacement.wav");
    std::fs::write(&replacement, b"ijkl").unwrap();
    std::fs::OpenOptions::new()
        .write(true)
        .open(&replacement)
        .unwrap()
        .set_modified(source.media.mtime.into())
        .unwrap();
    std::fs::rename(&path, dir.path().join("old.wav")).unwrap();
    std::fs::rename(replacement, &path).unwrap();
    assert_eq!(
        opened.check_path(&source.library.paths, &path).await,
        Err(MediaError::Stale)
    );
    assert_ne!(source.open(None).await.unwrap().revision, opened.revision);
}

#[tokio::test]
async fn scoped_media_windows_decode_seeks_via_the_open_handle() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.wav");
    let ffmpeg = noflex_core::bundle::ffmpeg_tool("ffmpeg", "FFMPEG_BIN");
    let output = std::process::Command::new(&ffmpeg)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=16000:duration=1",
        ])
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut source = wave_source(&path);
    let opened = source.open(None).await.unwrap();
    source.media.path = dir
        .path()
        .join("does-not-exist.wav")
        .to_str()
        .unwrap()
        .into();
    let decoder = decode::Decoder::new(ffmpeg);
    let request = Transform::Audio {
        start_ms: 125,
        duration_ms: 123,
        track: 0,
        sample_rate: 8000,
        layout: ChannelLayout::Stereo,
        format: SampleFormat::F32Le,
    };
    let limit = request.output_limit().unwrap();
    let pressure = PressureHandle::unmonitored();
    let cancel = CancellationToken::new();
    let pcm = decoder
        .run(&source.media, &opened, request, limit, &pressure, &cancel)
        .await
        .unwrap();
    assert_eq!(pcm.len(), 984 * 2 * 4);
    assert!(pcm.iter().any(|&byte| byte != 0));
    cancel.cancel();
    assert_eq!(
        decoder
            .run(&source.media, &opened, request, limit, &pressure, &cancel)
            .await,
        Err(MediaError::Unavailable)
    );
}
