// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{WorkId, WorkKind};

use super::{Storage, make_edition, make_media, make_user, make_work_of_kind, test_library};
use crate::{
    domain::LibraryKind,
    music::{MusicTrack, ReplayGainTags},
    store::atomic,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    track_files_list_what_the_listener_can_see(store).await;
}

async fn track_files_list_what_the_listener_can_see<S: Storage + ?Sized>(store: &S) {
    let now = time::OffsetDateTime::now_utc();
    let mut shown = test_library("Track files");
    shown.kind = LibraryKind::Music;
    shown.paths = vec!["/srv/track-files".into()];
    let mut hidden = test_library("Track files elsewhere");
    hidden.kind = LibraryKind::Music;
    for library in [&shown, &hidden] {
        store.upsert_library(library).await.unwrap();
    }
    let user = make_user("track-files", false);
    store.upsert_user(&user).await.unwrap();
    store.grant_library_access(user.id, shown.id).await.unwrap();

    let album = make_work_of_kind(shown.id, WorkKind::Album, "Album", now);
    store.upsert_work(&album).await.unwrap();
    let mut track = make_work_of_kind(shown.id, WorkKind::Track, "Song", now);
    track.parent_id = Some(album.id);
    store.upsert_work(&track).await.unwrap();
    let mut edition = make_edition(track.id, "Default");
    edition.runtime_ms = Some(201_000);
    store.upsert_edition(&edition).await.unwrap();
    let file = make_media(
        edition.id,
        "/srv/track-files/Artist/Album/01 Song.flac",
        now,
    );
    store.upsert_media_file(&file).await.unwrap();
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

    // Neither the album nor a track out of the listener's reach lists.
    let mut elsewhere = make_work_of_kind(hidden.id, WorkKind::Track, "Elsewhere", now);
    elsewhere.parent_id = None;
    store.upsert_work(&elsewhere).await.unwrap();
    let other_edition = make_edition(elsewhere.id, "Default");
    store.upsert_edition(&other_edition).await.unwrap();
    store
        .upsert_media_file(&make_media(other_edition.id, "/srv/tx/elsewhere.flac", now))
        .await
        .unwrap();

    let all = store.track_files(user.id, None).await.unwrap();
    let mine: Vec<_> = all.iter().filter(|f| f.library == shown.id).collect();
    assert_eq!(mine.len(), 1, "{all:?}");
    assert!(all.iter().all(|f| f.track != elsewhere.id));
    let found = mine[0];
    assert_eq!(found.track, track.id);
    assert_eq!(found.path, "/srv/track-files/Artist/Album/01 Song.flac");
    assert_eq!(found.title, "Song");
    assert_eq!(found.artist_credit.as_deref(), Some("Artist"));
    assert_eq!(found.runtime_ms, Some(201_000));

    let asked = store
        .track_files(user.id, Some(&[track.id, elsewhere.id, WorkId::new()]))
        .await
        .unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].track, track.id);
    assert!(
        store
            .track_files(user.id, Some(&[]))
            .await
            .unwrap()
            .is_empty()
    );

    for library in [&shown, &hidden] {
        store.delete_library(library.id).await.ok();
    }
    store.delete_user(user.id).await.ok();
}
