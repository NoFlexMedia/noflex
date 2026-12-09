// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{MediaFileId, WorkId, WorkKind};
use time::{Duration, OffsetDateTime};

use super::{Storage, make_edition, make_media, make_work_of_kind, test_library};
use crate::{
    domain::{LibraryKind, MediaFile},
    music::{MusicTrack, ReplayGainTags},
    store::atomic,
    waveform::{MediaWaveform, WAVEFORM_BINS, Waveform},
};

fn read(file: &MediaFile, value: Option<Waveform>, at: OffsetDateTime) -> MediaWaveform {
    MediaWaveform {
        file: file.id,
        size_bytes: file.size_bytes,
        mtime: file.mtime,
        value,
        measured_at: at,
    }
}

fn ramp() -> Waveform {
    Waveform {
        peaks: (0..WAVEFORM_BINS).map(|n| n as u8).collect(),
        rms: (0..WAVEFORM_BINS).map(|n| (n / 2) as u8).collect(),
        duration_ms: 183_000,
    }
}

/// Waveforms count only for the bytes they were read from; the sweep finds
/// every file still to read, a track's files together, and comes back to an
/// unreadable one after a while.
pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    let now = OffsetDateTime::now_utc() - Duration::seconds(1);
    let mut library = test_library("Waveform conformance");
    library.kind = LibraryKind::Music;
    store.upsert_library(&library).await.unwrap();
    // Track 0 has two files, a FLAC and an MP3 of it; track 1 one.
    let mut tracks: Vec<WorkId> = Vec::new();
    let mut files: Vec<MediaFile> = Vec::new();
    for n in 0..2 {
        let track = make_work_of_kind(library.id, WorkKind::Track, &format!("Track {n}"), now);
        store.upsert_work(&track).await.unwrap();
        let edition = make_edition(track.id, "Default");
        store.upsert_edition(&edition).await.unwrap();
        let copies: &[&str] = if n == 0 { &["flac", "mp3"] } else { &["flac"] };
        for ext in copies {
            let file = make_media(edition.id, &format!("/srv/tx/waveform-{n}.{ext}"), now);
            store.upsert_media_file(&file).await.unwrap();
            files.push(file);
        }
        let info = MusicTrack {
            work_id: track.id,
            artist_credit: "Artist".into(),
            disc_total: None,
            track_total: None,
            composer: None,
            isrc: None,
            bpm: None,
            musical_key: None,
            replay_gain: ReplayGainTags::default(),
            has_lyrics: false,
        };
        atomic(store, |tx| {
            Box::pin(async move { tx.set_music_track(&info, &[]).await })
        })
        .await
        .unwrap();
        tracks.push(track.id);
    }
    // A film's file is never a candidate, nor a track not in `music_tracks`.
    let film = make_work_of_kind(library.id, WorkKind::Movie, "Film", now);
    store.upsert_work(&film).await.unwrap();
    let film_edition = make_edition(film.id, "Default");
    store.upsert_edition(&film_edition).await.unwrap();
    let film_file = make_media(film_edition.id, "/srv/tx/waveform-film.mkv", now);
    store.upsert_media_file(&film_file).await.unwrap();

    let mine: Vec<MediaFileId> = files.iter().map(|file| file.id).collect();
    // Other checks' tracks sort before these, which were made last.
    let listed = |after: Option<WorkId>, limit: u32| async move {
        store
            .music_files_missing_waveform(now, after, limit)
            .await
            .unwrap()
    };
    let everything = listed(None, 100_000).await;
    let first = everything
        .iter()
        .position(|candidate| candidate.work == tracks[0])
        .expect("track 0 listed");
    let before = first.checked_sub(1).map(|n| everything[n].work);
    let ids = |page: &[crate::waveform::WaveformCandidate]| {
        page.iter()
            .map(|candidate| candidate.file.id)
            .filter(|id| mine.contains(id))
            .collect::<Vec<_>>()
    };
    let mut in_track_order = mine.clone();
    in_track_order[..2].sort_by_key(|id| id.into_uuid());
    assert_eq!(ids(&everything), in_track_order, "tracks' files only");
    assert!(everything.iter().all(|c| c.file.id != film_file.id));
    let page = listed(before, 1).await;
    assert_eq!(
        page.iter().map(|c| c.file.id).collect::<Vec<_>>(),
        in_track_order[..2],
        "a track's files come together, past the limit"
    );
    assert!(page.iter().all(|c| c.work == tracks[0]));
    assert_eq!(ids(&listed(Some(tracks[0]), 10).await), [files[2].id]);

    // Nothing kept yet.
    assert_eq!(store.media_waveform(files[0].id).await.unwrap(), None);
    // Kept, it reads back whole and the file leaves the list.
    assert!(
        store
            .keep_media_waveform(&read(&files[0], Some(ramp()), now))
            .await
            .unwrap()
    );
    let kept = store.media_waveform(files[0].id).await.unwrap().unwrap();
    assert_eq!(kept.value, Some(ramp()));
    assert_eq!(kept.size_bytes, files[0].size_bytes);
    assert!(!ids(&listed(before, 100).await).contains(&files[0].id));
    // An unreadable file waits until `unreadable_since` passes it.
    assert!(
        store
            .keep_media_waveform(&read(&files[1], None, now))
            .await
            .unwrap()
    );
    let unreadable = store.media_waveform(files[1].id).await.unwrap().unwrap();
    assert_eq!(unreadable.value, None);
    assert!(!ids(&listed(before, 100).await).contains(&files[1].id));
    let later = store
        .music_files_missing_waveform(now + Duration::days(8), before, 100)
        .await
        .unwrap();
    assert!(ids(&later).contains(&files[1].id));
    assert!(!ids(&later).contains(&files[0].id), "a waveform kept stays");
    // Read again, the waveform replaces the unreadable mark.
    assert!(
        store
            .keep_media_waveform(&read(&files[1], Some(ramp()), now))
            .await
            .unwrap()
    );
    assert_eq!(
        store
            .media_waveform(files[1].id)
            .await
            .unwrap()
            .unwrap()
            .value,
        Some(ramp())
    );

    // A changed file's waveform no longer counts, and one read from bytes
    // the file no longer has isn't kept.
    let mut changed = files[0].clone();
    changed.size_bytes += 1;
    store.upsert_media_file(&changed).await.unwrap();
    assert_eq!(store.media_waveform(files[0].id).await.unwrap(), None);
    assert!(ids(&listed(before, 100).await).contains(&files[0].id));
    assert!(
        !store
            .keep_media_waveform(&read(&files[0], Some(ramp()), now))
            .await
            .unwrap(),
        "read from bytes the file no longer has"
    );
    assert!(
        store
            .keep_media_waveform(&read(&changed, Some(ramp()), now))
            .await
            .unwrap()
    );
    assert!(store.media_waveform(files[0].id).await.unwrap().is_some());

    // A file's waveform goes with it.
    store.delete_work(tracks[0]).await.unwrap();
    assert_eq!(store.media_waveform(files[0].id).await.unwrap(), None);
    store.delete_work(tracks[1]).await.unwrap();
    store.delete_work(film.id).await.unwrap();
    store.delete_library(library.id).await.unwrap();
}
