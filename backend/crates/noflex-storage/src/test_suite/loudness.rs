// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{MediaFileId, WorkKind};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

use super::{Storage, make_edition, make_media, make_work_of_kind, test_library};
use crate::{
    canonical::media_source_fingerprint,
    domain::LibraryKind,
    loudness::{HISTOGRAM_BINS, MediaLoudness},
    plugin_analysis::{
        AnalysisInput, AnalysisJob, AnalysisJobId, AnalysisOwner, AnalysisRevision,
        AnalysisSourceKind, AnalysisState, AnalysisTarget, Loudness,
    },
};

/// A ten-second track whose every gating block measured `lufs`.
pub(super) fn measured(lufs: f32) -> Loudness {
    let mut histogram = vec![0; HISTOGRAM_BINS];
    histogram[((lufs + 70.0) * 10.0) as usize] = 97;
    Loudness {
        integrated_lufs: lufs,
        true_peak_dbtp: -1.0,
        sample_peak_dbfs: -1.2,
        range_lu: 2.5,
        duration_ms: 10_000,
        blocks: 97,
        histogram,
        lead_silence_ms: 120,
        trail_silence_ms: 900,
        intro: vec![-1_400; 100],
        outro: vec![-1_400; 100],
    }
}

/// Measurements count only for the bytes they were taken from; the sweep
/// finds what's left, and albums wait for every track.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    let now = OffsetDateTime::now_utc() - Duration::seconds(1);
    let mut library = test_library("Loudness conformance");
    library.kind = LibraryKind::Music;
    let mut films = test_library("Loudness films");
    films.paths = vec!["/srv/films".into()];
    let album = make_work_of_kind(library.id, WorkKind::Album, "Album", now);
    let mut tracks = Vec::new();
    let mut files = Vec::new();
    store.upsert_library(&library).await.unwrap();
    store.upsert_library(&films).await.unwrap();
    store.upsert_work(&album).await.unwrap();
    for n in 0..2 {
        let mut track = make_work_of_kind(library.id, WorkKind::Track, &format!("Track {n}"), now);
        track.parent_id = Some(album.id);
        let edition = make_edition(track.id, "Default");
        let file = make_media(edition.id, &format!("/srv/tx/loudness-{n}.flac"), now);
        store.upsert_work(&track).await.unwrap();
        store.upsert_edition(&edition).await.unwrap();
        store.upsert_media_file(&file).await.unwrap();
        tracks.push(track);
        files.push(file);
    }
    files.sort_by_key(|file| file.id.into_uuid());
    let film = make_work_of_kind(films.id, WorkKind::Movie, "Film", now);
    let film_edition = make_edition(film.id, "Default");
    let film_file = make_media(film_edition.id, "/srv/films/loudness.mkv", now);
    store.upsert_work(&film).await.unwrap();
    store.upsert_edition(&film_edition).await.unwrap();
    store.upsert_media_file(&film_file).await.unwrap();

    let libraries = [library.id, films.id];
    let missing = |model: &'static str, after: Option<MediaFileId>, limit: u32| async move {
        store
            .music_files_missing_loudness(&libraries, "levels", model, now, after, limit)
            .await
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.file.id)
            .collect::<Vec<_>>()
    };
    let ids: Vec<MediaFileId> = files.iter().map(|file| file.id).collect();
    assert_eq!(missing("v1", None, 10).await, ids, "tracks only, by id");
    assert_eq!(missing("v1", Some(ids[0]), 10).await, ids[1..]);
    assert_eq!(missing("v1", None, 1).await, ids[..1]);
    let candidate = store
        .music_files_missing_loudness(&[library.id], "levels", "v1", now, None, 1)
        .await
        .unwrap()
        .remove(0);
    assert_eq!(candidate.library, library.id);
    assert!(tracks.iter().any(|track| track.id == candidate.work));
    assert!(
        store
            .music_files_missing_loudness(&[films.id], "levels", "v1", now, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let album_of = |file: MediaFileId| async move { store.album_loudness(file).await.unwrap() };
    let waiting = album_of(ids[0]).await.expect("a track on an album");
    assert_eq!((waiting.pending, waiting.measured.len()), (2, 0));
    assert_eq!(album_of(film_file.id).await, None);

    // The job the measurement came from goes with keeping it.
    let first_work = store
        .work_for_edition(files[0].edition_id)
        .await
        .unwrap()
        .unwrap()
        .id;
    let job = AnalysisJob {
        id: AnalysisJobId(Uuid::now_v7()),
        revision: AnalysisRevision::default(),
        owner: AnalysisOwner {
            user: None,
            caller: String::new(),
        },
        target: AnalysisTarget {
            work: first_work,
            edition: files[0].edition_id,
            file: files[0].id,
            track: None,
            interval: None,
        },
        provider: "levels".into(),
        contract: "noflex/loudness".into(),
        version: 0,
        input: AnalysisInput {
            library: library.id,
            scan: media_source_fingerprint(&files[0].path, files[0].size_bytes, files[0].mtime),
            revision: String::new(),
            implementation: String::new(),
            model: "v1".into(),
            source: AnalysisSourceKind::Audio,
            track: Some(0),
            track_index: Some(0),
            interval: None,
        },
        state: AnalysisState::Queued {
            through_ms: 0,
            checkpoint: Vec::new(),
        },
        due_at: now,
        attempts: 0,
    };
    store.put_analysis_job(&job, None).await.unwrap().unwrap();
    let kept = |file: &crate::domain::MediaFile, value| MediaLoudness {
        file: file.id,
        size_bytes: file.size_bytes,
        mtime: file.mtime,
        provider: "levels".into(),
        model: "v1".into(),
        value,
        measured_at: now,
    };
    let first = kept(&files[0], Some(measured(-14.0)));
    assert!(
        store
            .keep_media_loudness(&first, Some(job.id))
            .await
            .unwrap()
    );
    assert_eq!(store.analysis_job(job.id).await.unwrap(), None);
    assert_eq!(
        store.media_loudness(files[0].id).await.unwrap(),
        Some(first.clone())
    );
    assert_eq!(missing("v1", None, 10).await, ids[1..]);
    assert_eq!(
        missing("v2", None, 10).await,
        ids,
        "another model's is stale"
    );
    let half = album_of(ids[0]).await.unwrap();
    assert_eq!((half.pending, half.measured), (1, vec![measured(-14.0)]));

    // A file nothing could measure isn't asked again, nor held for.
    assert!(
        store
            .keep_media_loudness(&kept(&files[1], None), None)
            .await
            .unwrap()
    );
    assert!(missing("v1", None, 10).await.is_empty());
    let retried = store
        .music_files_missing_loudness(
            &libraries,
            "levels",
            "v1",
            now + Duration::seconds(1),
            None,
            10,
        )
        .await
        .unwrap();
    assert_eq!(
        retried.iter().map(|c| c.file.id).collect::<Vec<_>>(),
        ids[1..],
        "an unmeasurable file is tried again once it's been long enough"
    );
    let whole = album_of(ids[1]).await.unwrap();
    assert_eq!((whole.pending, whole.measured.len()), (0, 1));

    // Bytes other than those measured are measured again.
    let mut stale = kept(&files[0], Some(measured(-9.0)));
    stale.size_bytes += 1;
    assert!(!store.keep_media_loudness(&stale, None).await.unwrap());
    assert_eq!(
        store.media_loudness(files[0].id).await.unwrap(),
        Some(first)
    );
    let mut rescanned = files[0].clone();
    rescanned.size_bytes += 1;
    store.upsert_media_file(&rescanned).await.unwrap();
    assert_eq!(store.media_loudness(files[0].id).await.unwrap(), None);
    assert_eq!(missing("v1", None, 10).await, ids[..1]);
    assert_eq!(album_of(ids[1]).await.unwrap().pending, 1);
}
