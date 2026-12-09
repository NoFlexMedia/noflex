// SPDX-License-Identifier: AGPL-3.0-only
//
// Music waveforms read by the real ffmpeg: what the sweep keeps of a track
// that plays then falls silent, of a file with no sound to read, and a read
// asked for on request.

use std::{sync::Arc, time::Duration};

use noflex_core::{EditionId, LibraryId, MediaFileId, MetadataStatus, WorkId, WorkKind};
use noflex_server::music_waveform::{MusicWaveforms, read_waveform};
use noflex_storage::{
    domain::{ChaptersSource, Edition, Library, LibraryKind, MediaFile, Work},
    music::MusicTrack,
    store::{Storage, atomic},
    waveform::{WAVEFORM_BINS, WaveformRequests},
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

fn ffmpeg(args: &[&str]) {
    let status = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-nostdin", "-v", "error", "-y"])
        .args(args)
        .status()
        .expect("run ffmpeg");
    assert!(status.success(), "ffmpeg {args:?} failed");
}

/// A track holding `path`, with its `music_tracks` row, as the scanner
/// leaves one.
async fn track<S: Storage + ?Sized>(
    store: &S,
    library: LibraryId,
    path: &std::path::Path,
) -> MediaFile {
    let now = OffsetDateTime::now_utc();
    let work = Work {
        id: WorkId::new(),
        kind: WorkKind::Track,
        parent_id: None,
        library_id: library,
        title: path.file_stem().unwrap().to_string_lossy().into_owned(),
        sort_title: String::new(),
        year: None,
        release_date: None,
        overview: None,
        external_ids: vec![],
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Unconfirmed,
        tagline: None,
        original_title: None,
        community_rating: None,
        locked_fields: vec![],
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    };
    store.upsert_work(&work).await.expect("work");
    let edition = Edition {
        id: EditionId::new(),
        work_id: work.id,
        name: "Default".into(),
        runtime_ms: None,
        chapters: vec![],
        chapters_source: ChaptersSource::File,
    };
    store.upsert_edition(&edition).await.expect("edition");
    let file = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition.id,
        path: path.to_string_lossy().into_owned(),
        part_index: 0,
        size_bytes: std::fs::metadata(path).expect("file").len(),
        mtime: now,
        container: None,
        probe: serde_json::json!({}).into(),
        subtitle_tracks: vec![],
    };
    store.upsert_media_file(&file).await.expect("file");
    let row = MusicTrack {
        work_id: work.id,
        artist_credit: "Artist".into(),
        ..Default::default()
    };
    atomic(store, |tx| {
        Box::pin(async move { tx.set_music_track(&row, &[]).await })
    })
    .await
    .expect("track row");
    file
}

#[tokio::test]
async fn the_sweep_and_a_request_read_what_each_track_sounds_like() {
    let dir = tempfile::tempdir().expect("temp dir");
    // Two seconds of tone, then two of silence.
    let tone = dir.path().join("tone then silence.flac");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=440:sample_rate=44100:duration=2",
        "-af",
        "apad=pad_dur=2",
        "-ac",
        "2",
        "-c:a",
        "flac",
        tone.to_str().unwrap(),
    ]);
    let mp3 = dir.path().join("asked.mp3");
    ffmpeg(&[
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=220:sample_rate=44100:duration=3",
        "-c:a",
        "libmp3lame",
        mp3.to_str().unwrap(),
    ]);
    let broken = dir.path().join("broken.flac");
    std::fs::write(&broken, b"not audio at all").unwrap();

    // Read directly: loud then silent, scaled to the tone's peak.
    let read = read_waveform("ffmpeg".as_ref(), &tone)
        .await
        .expect("ffmpeg runs")
        .expect("a waveform");
    assert!(
        (3_990..=4_010).contains(&read.duration_ms),
        "{}",
        read.duration_ms
    );
    assert_eq!(read.peaks.len(), WAVEFORM_BINS);
    let half = WAVEFORM_BINS / 2;
    assert!(
        read.peaks[2..half - 2].iter().all(|&p| p >= 245),
        "{:?}",
        read.peaks
    );
    assert!(
        read.peaks[half + 2..].iter().all(|&p| p == 0),
        "{:?}",
        read.peaks
    );
    assert!(
        read.rms[2..half - 2]
            .iter()
            .all(|&r| (170..=190).contains(&r)),
        "a sine's RMS is its peak over √2: {:?}",
        read.rms
    );

    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let library = Library {
        id: LibraryId::new(),
        name: "Music".into(),
        kind: LibraryKind::Music,
        paths: vec![dir.path().to_string_lossy().into_owned()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let tone_file = track(&store, library.id, &tone).await;
    let broken_file = track(&store, library.id, &broken).await;
    let store: Arc<dyn Storage> = Arc::new(store);
    let waveforms = Arc::new(MusicWaveforms::new(store.clone(), "ffmpeg".into()));

    waveforms.sweep().await;
    let kept = store.media_waveform(tone_file.id).await.unwrap().unwrap();
    assert_eq!(kept.value, Some(read));
    let nothing = store.media_waveform(broken_file.id).await.unwrap().unwrap();
    assert_eq!(nothing.value, None, "kept as unreadable, so not read again");
    assert!(
        store
            .music_files_missing_waveform(
                OffsetDateTime::now_utc() - time::Duration::days(1),
                None,
                10
            )
            .await
            .unwrap()
            .is_empty()
    );

    // Asked for, a file is read in the background.
    let asked = track(store.as_ref(), library.id, &mp3).await;
    waveforms.want(&asked);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let kept = loop {
        if let Some(kept) = store.media_waveform(asked.id).await.unwrap() {
            break kept;
        }
        assert!(tokio::time::Instant::now() < deadline, "never read");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    let value = kept.value.expect("an MP3 reads");
    // The encoder's delay and padding make an MP3 a little longer.
    assert!(
        (3_000..=3_100).contains(&value.duration_ms),
        "{}",
        value.duration_ms
    );
    assert!(value.peaks[5..195].iter().all(|&p| p >= 240));
}
