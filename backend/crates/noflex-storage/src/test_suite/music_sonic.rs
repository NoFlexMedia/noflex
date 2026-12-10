// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{LibraryId, TagId, TagTarget, WorkId, WorkKind};
use time::{Duration, OffsetDateTime};

use super::{Storage, make_edition, make_media, make_user, make_work_of_kind, test_library};
use crate::{
    domain::{LibraryKind, MediaFile, Tag},
    music::{CreditRole, MusicTrack, ReplayGainTags, TrackArtist},
    music_sonic::{SONIC_TAG_SOURCE, SonicRecord, SonicTag},
    store::atomic,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    let shelf = shelf(store).await;
    analysis_is_kept_for_the_bytes_and_model_it_heard(store, &shelf).await;
    tags_from_elsewhere_stay(store, &shelf).await;
    albums_and_artists_average_their_parts(store, &shelf).await;
    similar_works_leave_out_the_work_and_its_copies(store, &shelf).await;
    nothing_sounds_alike_to_who_cant_see_it(store, &shelf).await;
    tracks_tagged_under_other_captions_are_tagged_again(store, &shelf).await;
    gone_works_lose_their_vectors(store, &shelf).await;
    // Later checks count every work in the store.
    for work in shelf
        .tracks
        .iter()
        .chain(&shelf.albums)
        .chain([&shelf.artist])
    {
        store.delete_work(*work).await.ok();
    }
    store.delete_library(shelf.library).await.unwrap();
    // Three tracks heard, two albums and the artist.
    assert_eq!(store.prune_music_sonic().await.unwrap(), 6);
}

const MODEL: &str = "sound-v1";

/// An artist with two albums: `tracks[0..3]` on the first, `tracks[3..5]` on
/// the second, `tracks[3]` another copy of `tracks[0]` (the same ISRC).
struct Shelf {
    library: LibraryId,
    artist: WorkId,
    albums: [WorkId; 2],
    tracks: Vec<WorkId>,
    files: Vec<MediaFile>,
}

async fn shelf<S: Storage + ?Sized>(store: &S) -> Shelf {
    let now = OffsetDateTime::now_utc();
    let mut library = test_library("Sonic conformance");
    library.kind = LibraryKind::Music;
    store.upsert_library(&library).await.unwrap();
    let artist = make_work_of_kind(library.id, WorkKind::Artist, "Artist", now);
    store.upsert_work(&artist).await.unwrap();
    let mut albums = Vec::new();
    for title in ["First", "Second"] {
        let mut album = make_work_of_kind(library.id, WorkKind::Album, title, now);
        album.parent_id = Some(artist.id);
        store.upsert_work(&album).await.unwrap();
        albums.push(album.id);
    }
    let mut tracks = Vec::new();
    let mut files = Vec::new();
    for n in 0..5 {
        let title = if n == 3 {
            "Track 0".into()
        } else {
            format!("Track {n}")
        };
        let mut track = make_work_of_kind(library.id, WorkKind::Track, &title, now);
        track.parent_id = Some(albums[usize::from(n >= 3)]);
        store.upsert_work(&track).await.unwrap();
        let edition = make_edition(track.id, "Default");
        store.upsert_edition(&edition).await.unwrap();
        let file = make_media(edition.id, &format!("/srv/tx/sonic-{n}.flac"), now);
        store.upsert_media_file(&file).await.unwrap();
        let info = MusicTrack {
            work_id: track.id,
            artist_credit: if n == 3 {
                "Someone Else".into()
            } else {
                "Artist".into()
            },
            disc_total: None,
            track_total: None,
            composer: None,
            isrc: (n == 0 || n == 3).then(|| "USRC17607839".into()),
            bpm: None,
            musical_key: None,
            replay_gain: ReplayGainTags::default(),
            has_lyrics: false,
        };
        let credits = vec![TrackArtist {
            artist: artist.id,
            role: CreditRole::Main,
        }];
        atomic(store, |tx| {
            Box::pin(async move { tx.set_music_track(&info, &credits).await })
        })
        .await
        .unwrap();
        tracks.push(track.id);
        files.push(file);
    }
    // In id order, as the sweep lists them.
    let mut order: Vec<usize> = (0..tracks.len()).collect();
    order.sort_by_key(|&n| tracks[n].into_uuid());
    assert_eq!(order, (0..tracks.len()).collect::<Vec<_>>(), "v7 ids");
    Shelf {
        library: library.id,
        artist: artist.id,
        albums: [albums[0], albums[1]],
        tracks,
        files,
    }
}

fn mood(slug: &str, weight: f32) -> SonicTag {
    SonicTag {
        namespace: "mood".into(),
        slug: slug.into(),
        display: slug.into(),
        weight,
    }
}

fn heard(shelf: &Shelf, n: usize, vector: Option<Vec<f32>>, tags: Vec<SonicTag>) -> SonicRecord {
    SonicRecord {
        work: shelf.tracks[n],
        file: shelf.files[n].id,
        size_bytes: shelf.files[n].size_bytes,
        mtime: shelf.files[n].mtime,
        model: MODEL.into(),
        vector,
        tags,
        tagged_with: "captions-1".into(),
        analysed_at: OffsetDateTime::now_utc(),
    }
}

/// The track's own unit vector along axis `n` of four, leaning towards `towards`.
fn axis(n: usize, towards: usize) -> Vec<f32> {
    let mut v = [0.0f32; 4];
    v[n] = 1.0;
    v[towards] += 0.5;
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    v.iter().map(|x| x / norm).collect()
}

/// What's missing among `shelf`'s tracks; other checks' tracks share the
/// store.
async fn missing<S: Storage + ?Sized>(
    store: &S,
    shelf: &Shelf,
    model: &str,
    failed_before: OffsetDateTime,
) -> Vec<WorkId> {
    store
        .music_tracks_missing_sonic(model, failed_before, None, 10_000)
        .await
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.work)
        .filter(|work| shelf.tracks.contains(work))
        .collect()
}

async fn analysis_is_kept_for_the_bytes_and_model_it_heard<S: Storage + ?Sized>(
    store: &S,
    shelf: &Shelf,
) {
    let long_ago = OffsetDateTime::now_utc() - Duration::days(7);
    assert_eq!(missing(store, shelf, MODEL, long_ago).await, shelf.tracks);
    let all: Vec<WorkId> = store
        .music_tracks_missing_sonic(MODEL, long_ago, None, 10_000)
        .await
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.work)
        .collect();
    let two: Vec<WorkId> = store
        .music_tracks_missing_sonic(MODEL, long_ago, None, 2)
        .await
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.work)
        .collect();
    assert_eq!(two, all[..2], "the first, by id");
    let after = store
        .music_tracks_missing_sonic(MODEL, long_ago, Some(shelf.tracks[1]), 10)
        .await
        .unwrap();
    assert_eq!(after[0].work, shelf.tracks[2]);
    assert_eq!(after[0].library, shelf.library);
    assert_eq!(after[0].file.id, shelf.files[2].id);

    // Bytes other than the file's now aren't recorded.
    let mut stale = heard(shelf, 0, Some(axis(0, 1)), vec![]);
    stale.size_bytes += 1;
    assert!(!store.record_music_sonic(&stale).await.unwrap());

    for n in 0..5 {
        let vector = match n {
            0 => Some(axis(0, 1)),
            1 => Some(axis(0, 2)),
            2 => Some(axis(1, 3)),
            3 => Some(axis(0, 1)),
            _ => None,
        };
        let tags = match n {
            0 | 1 => vec![mood("calm", 0.5)],
            2 => vec![mood("dark", 0.4)],
            _ => vec![],
        };
        assert!(
            store
                .record_music_sonic(&heard(shelf, n, vector, tags))
                .await
                .unwrap()
        );
    }
    assert!(missing(store, shelf, MODEL, long_ago).await.is_empty());
    // A track with nothing to hear is tried again once a week passes.
    let now = OffsetDateTime::now_utc() + Duration::seconds(1);
    assert_eq!(missing(store, shelf, MODEL, now).await, shelf.tracks[4..]);
    // Another model hears everything again.
    assert_eq!(
        missing(store, shelf, "sound-v2", long_ago).await,
        shelf.tracks
    );

    // New bytes are heard again.
    let mut changed = shelf.files[2].clone();
    changed.size_bytes += 10;
    store.upsert_media_file(&changed).await.unwrap();
    assert_eq!(
        missing(store, shelf, MODEL, long_ago).await,
        shelf.tracks[2..3]
    );
    let mut again = heard(shelf, 2, Some(axis(1, 3)), vec![mood("dark", 0.4)]);
    again.size_bytes = changed.size_bytes;
    assert!(store.record_music_sonic(&again).await.unwrap());
    assert!(missing(store, shelf, MODEL, long_ago).await.is_empty());
}

async fn sonic_tags<S: Storage + ?Sized>(store: &S, work: WorkId) -> Vec<(String, String)> {
    let mut tags: Vec<_> = store
        .tag_assignments_for_target(TagTarget::Work(work))
        .await
        .unwrap()
        .into_iter()
        .map(|a| (a.tag.slug, a.source))
        .collect();
    tags.sort();
    tags
}

async fn tags_from_elsewhere_stay<S: Storage + ?Sized>(store: &S, shelf: &Shelf) {
    let track = shelf.tracks[1];
    let tagged = Tag {
        id: TagId::new(),
        namespace: "mood".into(),
        slug: "happy".into(),
        display: "Happy".into(),
        parent_id: None,
        metadata: serde_json::json!({}).into(),
    };
    let tag = match store.tag_by_slug("mood", "happy").await.unwrap() {
        Some(tag) => tag.id,
        None => store.upsert_tag(&tagged).await.unwrap(),
    };
    store
        .assign_tag(tag, TagTarget::Work(track), 1.0, "provider:file")
        .await
        .unwrap();
    let record = heard(
        shelf,
        1,
        Some(axis(0, 2)),
        vec![mood("happy", 0.9), mood("calm", 0.5)],
    );
    assert!(store.record_music_sonic(&record).await.unwrap());
    assert_eq!(
        sonic_tags(store, track).await,
        [
            ("calm".to_string(), SONIC_TAG_SOURCE.to_string()),
            ("happy".to_string(), "provider:file".to_string()),
        ]
    );
    // Hearing it again replaces only what the analysis gave it.
    let record = heard(shelf, 1, Some(axis(0, 2)), vec![mood("calm", 0.5)]);
    assert!(store.record_music_sonic(&record).await.unwrap());
    assert_eq!(
        sonic_tags(store, track).await,
        [
            ("calm".to_string(), SONIC_TAG_SOURCE.to_string()),
            ("happy".to_string(), "provider:file".to_string()),
        ]
    );
}

async fn albums_and_artists_average_their_parts<S: Storage + ?Sized>(store: &S, shelf: &Shelf) {
    store
        .roll_up_music_sonic(MODEL, &shelf.tracks)
        .await
        .unwrap();
    // The first album's three tracks: two calm, one dark.
    assert_eq!(
        sonic_tags(store, shelf.albums[0]).await,
        [("calm".to_string(), SONIC_TAG_SOURCE.to_string())]
    );
    // The second album hears only its copy of track 0, untagged; its other
    // track had nothing to hear.
    assert!(sonic_tags(store, shelf.albums[1]).await.is_empty());
    // The artist: one of two albums calm, which is half.
    assert_eq!(
        sonic_tags(store, shelf.artist).await,
        [("calm".to_string(), SONIC_TAG_SOURCE.to_string())]
    );
    let user = make_user(&format!("sonic-admin-{}", WorkId::new()), true);
    store.upsert_user(&user).await.unwrap();
    // Each album's nearest album is the other one.
    let similar = store
        .sonically_similar(shelf.albums[0], user.id, 5)
        .await
        .unwrap();
    assert_eq!(
        similar.iter().map(|w| w.id).collect::<Vec<_>>(),
        [shelf.albums[1]]
    );
    assert!(
        store
            .sonically_similar(shelf.artist, user.id, 5)
            .await
            .unwrap()
            .is_empty(),
        "the only artist"
    );
}

async fn similar_works_leave_out_the_work_and_its_copies<S: Storage + ?Sized>(
    store: &S,
    shelf: &Shelf,
) {
    let admin = make_user(&format!("sonic-similar-{}", WorkId::new()), true);
    store.upsert_user(&admin).await.unwrap();
    // The works index moving to another model leaves sound alone.
    store
        .prune_embeddings("sonic-conformance-text")
        .await
        .unwrap();
    let similar = store
        .sonically_similar(shelf.tracks[0], admin.id, 10)
        .await
        .unwrap();
    // Track 3 is its copy, track 4 has no vector.
    assert_eq!(
        similar.iter().map(|w| w.id).collect::<Vec<_>>(),
        [shelf.tracks[1], shelf.tracks[2]],
        "nearest first"
    );
    assert!(similar.iter().all(|w| w.kind == WorkKind::Track));
    let first = store
        .sonically_similar(shelf.tracks[0], admin.id, 1)
        .await
        .unwrap();
    assert_eq!(first.len(), 1);
    assert!(
        store
            .sonically_similar(shelf.tracks[4], admin.id, 10)
            .await
            .unwrap()
            .is_empty(),
        "nothing heard, nothing alike"
    );

    let found = store
        .sonic_search(&[shelf.library], MODEL, &axis(1, 3), admin.id, 2)
        .await
        .unwrap();
    assert_eq!(found[0].0.id, shelf.tracks[2]);
    assert!((found[0].1 - 1.0).abs() < 1e-4);
    assert_eq!(found.len(), 2);
    assert!(found[0].1 >= found[1].1);
    assert!(
        store
            .sonic_search(&[shelf.library], "sound-v2", &axis(1, 3), admin.id, 2)
            .await
            .unwrap()
            .is_empty(),
        "another model's space"
    );
}

async fn nothing_sounds_alike_to_who_cant_see_it<S: Storage + ?Sized>(store: &S, shelf: &Shelf) {
    let viewer = make_user(&format!("sonic-viewer-{}", WorkId::new()), false);
    store.upsert_user(&viewer).await.unwrap();
    assert!(
        store
            .sonically_similar(shelf.tracks[0], viewer.id, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .sonic_search(&[shelf.library], MODEL, &axis(0, 1), viewer.id, 10)
            .await
            .unwrap()
            .is_empty()
    );
    store
        .grant_library_access(viewer.id, shelf.library)
        .await
        .unwrap();
    assert_eq!(
        store
            .sonically_similar(shelf.tracks[0], viewer.id, 10)
            .await
            .unwrap()
            .len(),
        2
    );
}

async fn gone_works_lose_their_vectors<S: Storage + ?Sized>(store: &S, shelf: &Shelf) {
    let admin = make_user(&format!("sonic-gone-{}", WorkId::new()), true);
    store.upsert_user(&admin).await.unwrap();
    store.delete_work(shelf.tracks[2]).await.unwrap();
    assert!(store.prune_music_sonic().await.unwrap() >= 1);
    let similar = store
        .sonically_similar(shelf.tracks[0], admin.id, 10)
        .await
        .unwrap();
    assert_eq!(
        similar.iter().map(|w| w.id).collect::<Vec<_>>(),
        [shelf.tracks[1]]
    );
}

/// A change of captions lists every heard track, with its vector, until
/// it's tagged under the new ones; a track heard as nothing never is.
async fn tracks_tagged_under_other_captions_are_tagged_again<S: Storage + ?Sized>(
    store: &S,
    shelf: &Shelf,
) {
    let stale = store
        .music_sonic_to_retag(MODEL, "captions-2", None, 100)
        .await
        .unwrap();
    assert!(!stale.is_empty());
    assert!(stale.iter().all(|t| !t.vector.is_empty()));
    let first = stale[0].work;
    store
        .retag_music_sonic(first, &[mood("retagged", 0.9)], "captions-2")
        .await
        .unwrap();
    let left = store
        .music_sonic_to_retag(MODEL, "captions-2", None, 100)
        .await
        .unwrap();
    assert_eq!(left.len(), stale.len() - 1);
    assert!(left.iter().all(|t| t.work != first));
    assert!(
        store
            .music_sonic_to_retag(MODEL, "captions-2", Some(first), 100)
            .await
            .unwrap()
            .iter()
            .all(|t| t.work.into_uuid() > first.into_uuid()),
        "paged after"
    );
    let tags = store
        .tag_assignments_for_target(noflex_core::TagTarget::Work(first))
        .await
        .unwrap();
    assert!(tags.iter().any(|a| a.tag.slug == "retagged"));
    assert!(
        store
            .music_sonic_to_retag("another-model", "captions-2", None, 100)
            .await
            .unwrap()
            .is_empty(),
        "only what the current model heard"
    );
    let _ = shelf;
}
