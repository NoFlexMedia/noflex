// SPDX-License-Identifier: AGPL-3.0-only

use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
};

use noflex_core::{
    EditionId, LibraryId, MediaFileId, MetadataStatus, Segment, SegmentKind, SegmentSource, WorkId,
    WorkKind,
};
use noflex_plugin_host::segment_providers::{LocalDetection, SegmentSettings};
use noflex_server::segments::SegmentWorker;
use noflex_storage::{
    Storage,
    domain::{Edition, Library, LibraryKind, MediaFile, SegmentFetch, SegmentFetchOutcome, Work},
};
use noflex_storage_turso::TursoStore;
use time::OffsetDateTime;

const RATE: f64 = 11_025.0;
const RUNTIME_MS: i64 = 300_000;

/// Music-like audio Chromaprint can tell apart: a note every 300 ms from a
/// seeded two-octave scale, with two harmonics.
fn melody(seed: u64, secs: f64) -> Vec<i16> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let per_note = (RATE * 0.3) as usize;
    let mut out = Vec::new();
    while (out.len() as f64) < secs * RATE {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let freq = 220.0 * 2f64.powf((state % 24) as f64 / 12.0);
        for k in 0..per_note {
            let t = (out.len() + k) as f64 / RATE;
            let wave = (1..=3)
                .map(|h| (2.0 * std::f64::consts::PI * freq * h as f64 * t).sin() / h as f64)
                .sum::<f64>();
            out.push((wave * 6_000.0) as i16);
        }
    }
    out.truncate((secs * RATE) as usize);
    out
}

fn pcm(samples: &[Vec<i16>]) -> Vec<u8> {
    samples
        .iter()
        .flatten()
        .flat_map(|s| s.to_le_bytes())
        .collect()
}

/// Stands in for ffmpeg's decode. Audio: the head window is asked for from
/// 0, the tail from anywhere else, and each is the file beside the input.
/// Keyframes are the frames and showinfo log beside it, if any; dense frames
/// are none.
fn fake_ffmpeg(dir: &Path) -> PathBuf {
    let path = dir.join("ffmpeg");
    std::fs::write(
        &path,
        "#!/bin/sh\nwhile [ $# -gt 0 ]; do case \"$1\" in -ss) ss=$2; shift;; -i) in=$2; shift;; \
         -skip_frame) key=1;; -vf) vf=$2; shift;; esac; shift; done\n\
         if [ -n \"$key\" ]; then cat \"$in.keyframes\" 2>/dev/null; cat \"$in.log\" >&2 2>/dev/null; exit 0; fi\n\
         case \"$vf\" in fps=*) exit 0;; esac\n\
         if [ \"$ss\" = 0.000 ]; then cat \"$in.head\"; else cat \"$in.tail\"; fi\n",
    )
    .expect("write ffmpeg");
    let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).expect("chmod");
    path
}

fn work(library: LibraryId, kind: WorkKind, parent: Option<WorkId>, number: Option<i32>) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: parent,
        library_id: library,
        title: format!("{kind:?} {number:?}"),
        sort_title: format!("{kind:?} {number:?}").to_lowercase(),
        year: None,
        release_date: None,
        overview: None,
        tagline: None,
        original_title: None,
        community_rating: None,
        external_ids: Vec::new(),
        index_number: number,
        index_end: None,
        parent_index: number.map(|_| 1),
        metadata_status: MetadataStatus::Unconfirmed,
        locked_fields: Vec::new(),
        metadata_provider: None,
        scan_key: None,
        added_at: now,
        updated_at: now,
    }
}

/// A season of four five-minute episodes. All but the first open on the
/// same theme after a 20 s cold open and end on the same 38 s outro, 2 s
/// before the end.
async fn season(dir: &Path) -> (Arc<dyn Storage>, Vec<EditionId>) {
    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let library = Library {
        id: LibraryId::new(),
        name: "Shows".to_string(),
        kind: LibraryKind::Shows,
        paths: vec![dir.to_string_lossy().into_owned()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let series = work(library.id, WorkKind::Series, None, None);
    store.upsert_work(&series).await.expect("series");
    let season = work(library.id, WorkKind::Season, Some(series.id), None);
    store.upsert_work(&season).await.expect("season");

    let (theme, outro) = (melody(1, 40.0), melody(2, 38.0));
    let mut editions = Vec::new();
    for number in 1..=4_u64 {
        let episode = work(
            library.id,
            WorkKind::Episode,
            Some(season.id),
            Some(number as i32),
        );
        store.upsert_work(&episode).await.expect("episode");
        let edition = Edition {
            chapters_source: Default::default(),
            id: EditionId::new(),
            work_id: episode.id,
            name: "Default".to_string(),
            runtime_ms: Some(RUNTIME_MS),
            chapters: Vec::new(),
        };
        store.upsert_edition(&edition).await.expect("edition");
        let path = dir.join(format!("e{number}.mkv"));
        std::fs::write(&path, b"video").expect("media");
        // Windows are 40% of the runtime: 0–120 s and 180–300 s.
        let own = |k: u64, secs: f64| melody(number * 100 + k, secs);
        let (head, tail) = if number == 1 {
            (vec![own(1, 120.0)], vec![own(2, 120.0)])
        } else {
            (
                vec![own(1, 20.0), theme.clone(), own(2, 60.0)],
                vec![own(3, 80.0), outro.clone(), vec![0; (RATE * 2.0) as usize]],
            )
        };
        std::fs::write(format!("{}.head", path.display()), pcm(&head)).expect("head");
        std::fs::write(format!("{}.tail", path.display()), pcm(&tail)).expect("tail");
        let media = MediaFile {
            id: MediaFileId::new(),
            edition_id: edition.id,
            path: path.to_string_lossy().into_owned(),
            part_index: 0,
            size_bytes: 5,
            mtime: OffsetDateTime::now_utc(),
            container: Some("matroska".to_string()),
            probe: serde_json::json!({}).into(),
            subtitle_tracks: Vec::new(),
        };
        store.upsert_media_file(&media).await.expect("media");
        editions.push(edition.id);
    }
    (Arc::new(store), editions)
}

/// Asserts `edition` has the intro and credits [`season`]'s episodes share,
/// found from their audio.
async fn assert_shared_found(storage: &dyn Storage, edition: EditionId) {
    let near = |ms: i64, want: i64| (ms - want).abs() <= 1_000;
    let segments: Vec<Segment> = storage
        .edition_segments(edition)
        .await
        .expect("segments")
        .into_iter()
        .filter(|s| s.source == SegmentSource::Audio)
        .collect();
    let kinds: Vec<_> = segments.iter().map(|s| s.kind).collect();
    assert_eq!(
        kinds,
        [SegmentKind::Intro, SegmentKind::Credits],
        "{segments:?}"
    );
    let (intro, credits) = (segments[0], segments[1]);
    assert!(
        near(intro.start_ms, 20_000) && near(intro.end_ms, 60_000),
        "{intro:?}"
    );
    // Credits end 2 s short of the end, so they run to it.
    assert!(near(credits.start_ms, 260_000), "{credits:?}");
    assert_eq!(credits.end_ms, RUNTIME_MS);
}

/// Detection set up as the fallback to marker providers.
async fn fall_back(storage: &dyn Storage) {
    SegmentSettings {
        local_detection: LocalDetection::Fallback,
        ..SegmentSettings::default()
    }
    .save(storage)
    .await
    .expect("settings");
}

/// Records a marker provider's answer for `edition`: `remote` as its
/// segments, found or, when empty, unknown.
async fn answer(storage: &dyn Storage, edition: EditionId, remote: &[(SegmentKind, i64, i64)]) {
    let now = OffsetDateTime::now_utc();
    let segments: Vec<Segment> = remote
        .iter()
        .map(|&(kind, start_ms, end_ms)| Segment {
            kind,
            source: SegmentSource::Remote,
            start_ms,
            end_ms,
        })
        .collect();
    let fetch = SegmentFetch {
        edition_id: edition,
        provider: (!segments.is_empty()).then(|| "markers".to_string()),
        provider_name: None,
        provider_url: None,
        fetched_at: now,
        next_fetch_at: now + time::Duration::days(30),
        outcome: if segments.is_empty() {
            SegmentFetchOutcome::Unknown
        } else {
            SegmentFetchOutcome::Found
        },
        failures: 0,
        message: None,
    };
    storage
        .record_segment_fetch(&fetch, Some(&segments))
        .await
        .expect("answer");
}

#[tokio::test]
async fn a_sweep_marks_the_intro_and_credits_episodes_share() {
    let temp = tempfile::tempdir().expect("temp");
    let (storage, editions) = season(temp.path()).await;
    let worker = SegmentWorker::new(storage.clone(), fake_ffmpeg(temp.path()));
    worker.sweep().await;

    for &edition in &editions[1..] {
        assert_shared_found(storage.as_ref(), edition).await;
    }
    assert!(
        storage
            .edition_segments(editions[0])
            .await
            .expect("pilot")
            .is_empty(),
        "the pilot shares nothing"
    );
    assert!(
        storage
            .editions_missing_audio_prints(10, None)
            .await
            .expect("missing")
            .items
            .is_empty(),
        "every episode is printed once"
    );
}

const FRAME: (usize, usize) = (480, 270);

/// A ten-minute film whose last 40 s are credits on black: keyframes every
/// 10 s from where the search starts, at 450 s.
async fn film(dir: &Path) -> (Arc<dyn Storage>, EditionId) {
    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let library = Library {
        id: LibraryId::new(),
        name: "Films".to_string(),
        kind: LibraryKind::Movies,
        paths: vec![dir.to_string_lossy().into_owned()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let movie = work(library.id, WorkKind::Movie, None, None);
    store.upsert_work(&movie).await.expect("movie");
    let edition = Edition {
        chapters_source: Default::default(),
        id: EditionId::new(),
        work_id: movie.id,
        name: "Default".to_string(),
        runtime_ms: Some(600_000),
        chapters: Vec::new(),
    };
    store.upsert_edition(&edition).await.expect("edition");
    let path = dir.join("film.mkv");
    std::fs::write(&path, b"video").expect("media");

    let (width, height) = FRAME;
    let scene = vec![120_u8; width * height];
    // Lines of glyph-like strokes: two-pixel white bars on black.
    let mut card = vec![16_u8; width * height];
    for line in 0..4 {
        for y in 100 + 20 * line..104 + 20 * line {
            for x in 120..360 {
                card[y * width + x] = if (x / 2) % 2 == 0 { 235 } else { 16 };
            }
        }
    }
    let (mut frames, mut log) = (Vec::new(), String::new());
    for (i, secs) in (450..600).step_by(10).enumerate() {
        frames.extend(if secs < 560 { &scene } else { &card });
        log.push_str(&format!(
            "[Parsed_showinfo_2 @ 0x0] n:{i} pts:{i} pts_time:{} type:I\n",
            secs - 450
        ));
    }
    std::fs::write(format!("{}.keyframes", path.display()), frames).expect("keyframes");
    std::fs::write(format!("{}.log", path.display()), log).expect("log");
    let media = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition.id,
        path: path.to_string_lossy().into_owned(),
        part_index: 0,
        size_bytes: 5,
        mtime: OffsetDateTime::now_utc(),
        container: Some("matroska".to_string()),
        probe: serde_json::json!({}).into(),
        subtitle_tracks: Vec::new(),
    };
    store.upsert_media_file(&media).await.expect("media");
    (Arc::new(store), edition.id)
}

#[tokio::test]
async fn a_sweep_finds_a_films_credits_in_its_picture() {
    let temp = tempfile::tempdir().expect("temp");
    let (storage, edition) = film(temp.path()).await;
    let worker = SegmentWorker::new(storage.clone(), fake_ffmpeg(temp.path()));
    worker.sweep().await;

    let segments = storage.edition_segments(edition).await.expect("segments");
    assert_eq!(segments.len(), 1, "{segments:?}");
    let credits = segments[0];
    assert_eq!(
        (credits.kind, credits.source),
        (SegmentKind::Credits, SegmentSource::Video)
    );
    assert_eq!((credits.start_ms, credits.end_ms), (560_000, 600_000));
    assert!(
        storage
            .editions_missing_video_scans(10, None)
            .await
            .expect("missing")
            .items
            .is_empty(),
        "the film is searched once"
    );
}

#[tokio::test]
async fn fallback_prints_an_uncovered_episodes_neighbours_to_find_its_intro() {
    let temp = tempfile::tempdir().expect("temp");
    let (storage, editions) = season(temp.path()).await;
    fall_back(storage.as_ref()).await;
    let timed = [
        (SegmentKind::Intro, 20_000, 60_000),
        (SegmentKind::Credits, 260_000, RUNTIME_MS),
    ];
    for &edition in &editions[..3] {
        answer(storage.as_ref(), edition, &timed).await;
    }
    answer(storage.as_ref(), editions[3], &[]).await;
    let worker = SegmentWorker::new(storage.clone(), fake_ffmpeg(temp.path()))
        .with_marker_providers(|| true);
    worker.sweep().await;

    assert_shared_found(storage.as_ref(), editions[3]).await;
}

#[tokio::test]
async fn fallback_without_a_marker_provider_detects_everything() {
    let temp = tempfile::tempdir().expect("temp");
    let (storage, editions) = season(temp.path()).await;
    fall_back(storage.as_ref()).await;
    let worker = SegmentWorker::new(storage.clone(), fake_ffmpeg(temp.path()));
    worker.sweep().await;

    for &edition in &editions[1..] {
        assert_shared_found(storage.as_ref(), edition).await;
    }
}

#[tokio::test]
async fn fallback_searches_a_picture_only_for_credits_providers_lack() {
    let temp = tempfile::tempdir().expect("temp");
    let (storage, edition) = film(temp.path()).await;
    fall_back(storage.as_ref()).await;
    let worker = SegmentWorker::new(storage.clone(), fake_ffmpeg(temp.path()))
        .with_marker_providers(|| true);
    let video = || async {
        storage
            .edition_segments(edition)
            .await
            .expect("segments")
            .into_iter()
            .filter(|s| s.source == SegmentSource::Video)
            .map(|s| (s.start_ms, s.end_ms))
            .collect::<Vec<_>>()
    };
    let unscanned = || async {
        storage
            .editions_missing_video_scans(10, None)
            .await
            .expect("missing")
            .items
            .iter()
            .any(|e| e.id == edition)
    };

    // Unanswered, it waits for the providers.
    worker.sweep().await;
    assert!(unscanned().await);

    // A provider says there are no credits, which is an answer.
    answer(
        storage.as_ref(),
        edition,
        &[
            (SegmentKind::Intro, 0, 30_000),
            (SegmentKind::Credits, 0, 0),
        ],
    )
    .await;
    worker.sweep().await;
    assert!(unscanned().await);

    answer(
        storage.as_ref(),
        edition,
        &[(SegmentKind::Intro, 0, 30_000)],
    )
    .await;
    worker.sweep().await;
    assert!(!unscanned().await);
    assert_eq!(video().await, [(560_000, 600_000)]);
}
