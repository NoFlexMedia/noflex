// SPDX-License-Identifier: AGPL-3.0-only

use noflex_core::{WorkId, WorkKind};

use super::{Storage, make_edition, make_media, make_work_of_kind, test_library};
use crate::{
    music::{AlbumType, CreditRole, MusicAlbum, MusicTrack, ReplayGainTags, TrackArtist},
    store::atomic,
};

pub(super) async fn run<S: Storage + ?Sized>(store: &S) {
    online_lyrics_are_kept_and_count_as_lyrics(store).await;
    subtype_rows_round_trip(store).await;
    credited_only_artists_go_with_their_tracks(store).await;
    recrediting_prunes_the_artist_left_behind(store).await;
    prune_work_walks_up_an_emptied_album(store).await;
    album_tracks_list_by_disc_then_number(store).await;
    play_queues_round_trip_and_refuse_stale_writes(store).await;
    music_facets_filter_tracks(store).await;
    every_listen_counts(store).await;
    a_category_lists_the_kinds_asked_for_at_any_depth(store).await;
    music_facets_count_the_kinds_asked_for(store).await;
    played_music_stays_off_watch_again(store).await;
    leaving_kinds_out_of_a_listing(store).await;
    listening_tops_rank_what_was_heard_most(store).await;
    a_provider_s_album_type_fills_in_for_the_tags(store).await;
    analysis_counts_follow_what_s_current(store).await;
}

struct Catalog {
    library: noflex_core::LibraryId,
    artist: WorkId,
    album: WorkId,
    track: WorkId,
    file: noflex_core::MediaFileId,
}

/// Artist → album → track with one file, stored.
async fn catalog<S: Storage + ?Sized>(store: &S, name: &str) -> Catalog {
    let now = time::OffsetDateTime::now_utc();
    let mut library = test_library(name);
    library.kind = crate::domain::LibraryKind::Music;
    store.upsert_library(&library).await.unwrap();
    let artist = make_work_of_kind(library.id, WorkKind::Artist, "Artist", now);
    let mut album = make_work_of_kind(library.id, WorkKind::Album, "Album", now);
    album.parent_id = Some(artist.id);
    let mut track = make_work_of_kind(library.id, WorkKind::Track, "Track", now);
    track.parent_id = Some(album.id);
    for work in [&artist, &album, &track] {
        store.upsert_work(work).await.unwrap();
    }
    let edition = make_edition(track.id, "Default");
    store.upsert_edition(&edition).await.unwrap();
    let file = make_media(edition.id, &format!("/srv/tx/{name}.flac"), now);
    store.upsert_media_file(&file).await.unwrap();
    Catalog {
        library: library.id,
        artist: artist.id,
        album: album.id,
        track: track.id,
        file: file.id,
    }
}

async fn guest<S: Storage + ?Sized>(store: &S, of: WorkId, name: &str) -> WorkId {
    let library = store.get_work(of).await.unwrap().unwrap().library_id;
    let now = time::OffsetDateTime::now_utc();
    let artist = make_work_of_kind(library, WorkKind::Artist, name, now);
    store.upsert_work(&artist).await.unwrap();
    artist.id
}

async fn set_track<S: Storage + ?Sized>(
    store: &S,
    track: MusicTrack,
    artists: Vec<TrackArtist>,
) -> Vec<WorkId> {
    atomic(store, |tx| {
        Box::pin(async move { tx.set_music_track(&track, &artists).await })
    })
    .await
    .unwrap()
}

async fn subtype_rows_round_trip<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-round-trip").await;
    let featured = guest(store, c.track, "Guest").await;
    let album = MusicAlbum {
        artist_credit: "Artist".into(),
        album_type: AlbumType::Live,
        album_type_tagged: true,
        compilation: false,
        original_year: Some(1969),
        label: Some("Label".into()),
        catalog_number: Some("CAT-1".into()),
        ..Default::default()
    };
    let stored_album = album.clone();
    atomic(store, |tx| {
        Box::pin(async move { tx.set_music_album(c.album, &stored_album).await })
    })
    .await
    .unwrap();
    let track = MusicTrack {
        work_id: c.track,
        artist_credit: "Artist feat. Guest".into(),
        disc_total: Some(2),
        track_total: Some(12),
        composer: Some("Composer".into()),
        isrc: Some("USRC17607839".into()),
        bpm: Some(120.5),
        musical_key: Some("Am".into()),
        replay_gain: ReplayGainTags {
            track_gain_db: Some(-6.5),
            track_peak: Some(0.98),
            album_gain_db: Some(-7.0),
            album_peak: None,
        },
        has_lyrics: true,
    };
    let credits = vec![
        TrackArtist {
            artist: c.artist,
            role: CreditRole::Main,
        },
        TrackArtist {
            artist: featured,
            role: CreditRole::Featured,
        },
    ];
    assert!(
        set_track(store, track.clone(), credits.clone())
            .await
            .is_empty()
    );

    assert_eq!(
        store.music_albums(&[c.album, c.track]).await.unwrap(),
        [(c.album, album)].into()
    );
    assert_eq!(
        store.music_tracks(&[c.track, c.album]).await.unwrap(),
        [(c.track, track)].into()
    );
    assert_eq!(
        store.track_artists(&[c.track]).await.unwrap(),
        [(c.track, credits)].into()
    );
    store.delete_library(c.library).await.unwrap();
}

async fn credited_only_artists_go_with_their_tracks<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-credit-prune").await;
    let featured = guest(store, c.track, "Only Here").await;
    let track = MusicTrack {
        work_id: c.track,
        artist_credit: "Artist feat. Only Here".into(),
        ..Default::default()
    };
    let credits = vec![
        TrackArtist {
            artist: c.artist,
            role: CreditRole::Main,
        },
        TrackArtist {
            artist: featured,
            role: CreditRole::Featured,
        },
    ];
    set_track(store, track, credits).await;

    let removal = store.remove_media_file_and_prune(c.file).await.unwrap();
    for gone in [c.track, c.album, c.artist, featured] {
        assert!(removal.removed_works.contains(&gone), "{gone} pruned");
        assert!(store.get_work(gone).await.unwrap().is_none());
    }
    store.delete_library(c.library).await.unwrap();
}

async fn recrediting_prunes_the_artist_left_behind<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-recredit").await;
    let before = guest(store, c.track, "Before").await;
    let after = guest(store, c.track, "After").await;
    let track = MusicTrack {
        work_id: c.track,
        artist_credit: "Before".into(),
        ..Default::default()
    };
    let credit = |artist| TrackArtist {
        artist,
        role: CreditRole::Main,
    };
    set_track(store, track.clone(), vec![credit(before)]).await;
    let removed = set_track(store, track, vec![credit(after), credit(after)]).await;

    assert_eq!(removed, vec![before]);
    assert!(store.get_work(before).await.unwrap().is_none());
    // The album artist holds an album, so it stays without a credit.
    assert!(store.get_work(c.artist).await.unwrap().is_some());
    assert_eq!(
        store.track_artists(&[c.track]).await.unwrap()[&c.track],
        vec![credit(after)],
        "a repeated credit is kept once"
    );
    store.delete_library(c.library).await.unwrap();
}

async fn prune_work_walks_up_an_emptied_album<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-prune-work").await;
    // The track moves to another album: its old one is left empty.
    let now = time::OffsetDateTime::now_utc();
    let library = store.get_work(c.track).await.unwrap().unwrap().library_id;
    let mut other = make_work_of_kind(library, WorkKind::Album, "Other", now);
    let new_artist = guest(store, c.track, "New Artist").await;
    other.parent_id = Some(new_artist);
    store.upsert_work(&other).await.unwrap();
    let mut track = store.get_work(c.track).await.unwrap().unwrap();
    track.parent_id = Some(other.id);
    store.upsert_work(&track).await.unwrap();

    let removal = atomic(store, |tx| {
        Box::pin(async move { tx.prune_work(c.album).await })
    })
    .await
    .unwrap();
    assert_eq!(removal.removed_works, vec![c.album, c.artist]);
    let kept = atomic(store, |tx| {
        Box::pin(async move { tx.prune_work(other.id).await })
    })
    .await
    .unwrap();
    assert!(kept.removed_works.is_empty(), "an album in use stays");
    store.delete_library(c.library).await.unwrap();
}

async fn album_tracks_list_by_disc_then_number<S: Storage + ?Sized>(store: &S) {
    use crate::query::{ListWorksQuery, SortOrder};

    let c = catalog(store, "music-index-order").await;
    let library = store.get_work(c.track).await.unwrap().unwrap().library_id;
    let now = time::OffsetDateTime::now_utc();
    // Added out of order: disc 2 track 1, then disc 1 track 2; the
    // catalog's own track has no numbers and so leads.
    let mut placed = Vec::new();
    for (disc, number) in [(2, 1), (1, 2), (1, 10)] {
        let mut track = make_work_of_kind(library, WorkKind::Track, "T", now);
        track.parent_id = Some(c.album);
        track.parent_index = Some(disc);
        track.index_number = Some(number);
        store.upsert_work(&track).await.unwrap();
        placed.push(track.id);
    }
    let page = |cursor| ListWorksQuery {
        parent: Some(c.album),
        sort: SortOrder::IndexAsc,
        limit: 2,
        cursor,
        ..Default::default()
    };
    let first = store.list_works(&page(None)).await.unwrap();
    let second = store
        .list_works(&page(first.end_cursor.clone()))
        .await
        .unwrap();
    let order: Vec<_> = first
        .items
        .iter()
        .chain(&second.items)
        .map(|w| w.id)
        .collect();
    assert_eq!(order, vec![c.track, placed[1], placed[2], placed[0]]);
    assert!(!second.has_next);
    store.delete_library(c.library).await.unwrap();
}

async fn play_queues_round_trip_and_refuse_stale_writes<S: Storage + ?Sized>(store: &S) {
    use crate::play_queue::{KEPT_QUEUES, PlayQueue, QueueItems, RepeatMode};

    let c = catalog(store, "music-queue").await;
    let owner = super::make_user("queue-owner", false);
    store.upsert_user(&owner).await.unwrap();
    let now = time::OffsetDateTime::now_utc();
    let library = store.get_work(c.track).await.unwrap().unwrap().library_id;
    let mut tracks = vec![c.track];
    for title in ["Two", "Three"] {
        let mut t = make_work_of_kind(library, WorkKind::Track, title, now);
        t.parent_id = Some(c.album);
        store.upsert_work(&t).await.unwrap();
        tracks.push(t.id);
    }
    let items = QueueItems::build(&tracks, 1, false, 0);
    let queue = PlayQueue {
        id: noflex_core::PlayQueueId::new(),
        owner: owner.id,
        source: serde_json::json!({ "album": c.album.to_string() }),
        title: "Album".into(),
        shuffle: false,
        repeat: RepeatMode::All,
        autoplay: false,
        dj: None,
        current: None,
        position_ms: 0,
        version: 0,
        next_item_id: 0,
        length: 0,
        created_at: now,
        updated_at: now,
    };
    let saved = store
        .save_play_queue(&queue, Some(&items), None)
        .await
        .unwrap()
        .expect("new queue");
    assert_eq!(
        (saved.version, saved.length, saved.current),
        (1, 3, Some(1))
    );
    assert_eq!(saved.repeat, RepeatMode::All);
    assert_eq!(saved.next_item_id, 3);
    let read: Vec<_> = store
        .play_queue_items(queue.id, 1, 10)
        .await
        .unwrap()
        .iter()
        .map(|i| i.track)
        .collect();
    assert_eq!(read, tracks[1..]);

    // A write against an old version is refused.
    let mut shuffled = saved.clone();
    shuffled.shuffle = true;
    assert!(
        store
            .save_play_queue(&shuffled, None, Some(0))
            .await
            .unwrap()
            .is_none()
    );
    let saved = store
        .save_play_queue(&shuffled, None, Some(saved.version))
        .await
        .unwrap()
        .expect("current version");
    assert!(saved.shuffle);
    assert_eq!(saved.version, 2);

    // Moving within a track isn't a change; moving to another is.
    let same = store
        .set_play_queue_position(queue.id, owner.id, 1, 30_000)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((same.version, same.position_ms), (2, 30_000));
    let moved = store
        .set_play_queue_position(queue.id, owner.id, 2, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((moved.version, moved.current), (3, Some(2)));
    assert!(
        store
            .set_play_queue_position(queue.id, owner.id, 99, 0)
            .await
            .unwrap()
            .is_none(),
        "no such item"
    );

    // Someone else's queue is no one's to them.
    let stranger = noflex_core::UserId::new();
    assert!(
        store
            .play_queue(queue.id, stranger)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .delete_play_queue(queue.id, stranger)
            .await
            .unwrap()
            .is_none()
    );

    // Only the newest few are kept.
    for _ in 0..KEPT_QUEUES {
        let mut extra = queue.clone();
        extra.id = noflex_core::PlayQueueId::new();
        store.save_play_queue(&extra, None, None).await.unwrap();
    }
    assert_eq!(
        store.list_play_queues(owner.id, 100).await.unwrap().len(),
        KEPT_QUEUES as usize
    );
    assert!(
        store
            .play_queue(queue.id, owner.id)
            .await
            .unwrap()
            .is_none()
    );

    store.delete_library(c.library).await.unwrap();
    store.delete_user(owner.id).await.unwrap();
}

async fn music_facets_filter_tracks<S: Storage + ?Sized>(store: &S) {
    use crate::query::{ListWorksQuery, MatchMode, WorkFacet, WorkRule, WorkRules};

    let c = catalog(store, "music-facets").await;
    let featured = guest(store, c.track, "Featured Singer").await;
    let album = MusicAlbum {
        album_type: AlbumType::Live,
        label: Some("Warp Records".into()),
        ..Default::default()
    };
    let credits = vec![
        TrackArtist {
            artist: c.artist,
            role: CreditRole::Main,
        },
        TrackArtist {
            artist: featured,
            role: CreditRole::Featured,
        },
    ];
    let track = MusicTrack {
        work_id: c.track,
        ..Default::default()
    };
    atomic(store, |tx| {
        Box::pin(async move {
            tx.set_music_album(c.album, &album).await?;
            tx.set_music_track(&track, &credits).await
        })
    })
    .await
    .unwrap();
    // A hi-res file: lossless past 48 kHz.
    let edition = store.editions_for_work(c.track).await.unwrap()[0].id;
    let mut file = store.media_files_for_edition(edition).await.unwrap()[0].clone();
    file.probe = serde_json::json!({ "audio": [{
        "codec": "flac", "channels": 2, "sample_rate": 96000, "bit_depth": 24
    }] })
    .into();
    store.upsert_media_file(&file).await.unwrap();
    let viewer = super::make_user("facet-viewer", false);
    store.upsert_user(&viewer).await.unwrap();
    store
        .mark_played(viewer.id, noflex_core::PlayTarget::Work(c.track), true)
        .await
        .unwrap();

    let library = store.get_work(c.track).await.unwrap().unwrap().library_id;
    let tracks = |facet, value: &str| ListWorksQuery {
        library: Some(library),
        kinds: vec![WorkKind::Track],
        rules: Some(WorkRules {
            mode: MatchMode::All,
            rules: vec![WorkRule {
                facet,
                values: vec![value.to_string()],
                mode: MatchMode::Any,
            }],
            groups: vec![],
        }),
        viewer: Some(viewer.id),
        recursive: true,
        limit: 10,
        ..Default::default()
    };
    for (facet, hit, miss) in [
        (WorkFacet::Artist, "featured singer", "nobody"),
        (WorkFacet::AlbumType, "live", "single"),
        (WorkFacet::Label, "warp records", "ninja tune"),
        (WorkFacet::AudioQuality, "hires", "lossy"),
        (WorkFacet::MinPlays, "1", "2"),
        (WorkFacet::PlayedWithinDays, "1", "-1"),
    ] {
        let found = store.list_works(&tracks(facet, hit)).await.unwrap().items;
        assert_eq!(found.len(), 1, "{facet:?} {hit}");
        let none = store.list_works(&tracks(facet, miss)).await.unwrap().items;
        assert!(none.is_empty(), "{facet:?} {miss}");
    }
    // A label lists as the tags write it most, its albums and tracks counted
    // whatever the case.
    let mut other = make_work_of_kind(
        library,
        WorkKind::Album,
        "Other",
        time::OffsetDateTime::now_utc(),
    );
    other.parent_id = Some(c.artist);
    store.upsert_work(&other).await.unwrap();
    let other_id = other.id;
    atomic(store, |tx| {
        Box::pin(async move {
            tx.set_music_album(
                other_id,
                &MusicAlbum {
                    label: Some("WARP RECORDS".into()),
                    ..Default::default()
                },
            )
            .await
        })
    })
    .await
    .unwrap();
    for kind in [WorkKind::Album, WorkKind::Track] {
        let facets = store
            .work_facets(&crate::query::WorkFacetsQuery {
                library: Some(library),
                category: Some(crate::domain::ContentCategory::Music),
                kinds: vec![kind],
                ..Default::default()
            })
            .await
            .unwrap();
        let labels = facets
            .iter()
            .find(|f| f.facet == WorkFacet::Label)
            .map(|f| f.values.clone())
            .unwrap_or_default();
        assert_eq!(
            labels
                .iter()
                .map(|v| (v.value.as_str(), v.work_count))
                .collect::<Vec<_>>(),
            [("Warp Records", if kind == WorkKind::Album { 2 } else { 1 })],
            "{kind:?}"
        );
    }
    store.delete_library(c.library).await.unwrap();
    store.delete_user(viewer.id).await.unwrap();
}

async fn every_listen_counts<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-listens").await;
    let listener = super::make_user("listener", false);
    store.upsert_user(&listener).await.unwrap();
    let target = noflex_core::PlayTarget::Work(c.track);
    store
        .record_playback_progress(listener.id, target, 60_000)
        .await
        .unwrap();
    let now = time::OffsetDateTime::now_utc();
    let day = time::Duration::days(1);
    for (ago, ms) in [(3, 180_000), (1, 200_000), (0, 190_000)] {
        store
            .record_listen(listener.id, target, now - day * ago, ms)
            .await
            .unwrap();
    }
    let data = store.user_data(listener.id, target).await.unwrap();
    assert_eq!(data.play_count, 3);
    // Each listen is logged, and a window keeps to its own.
    let logged = store
        .music_listens(listener.id, Some(now - day * 2), now + day)
        .await
        .unwrap();
    assert_eq!(
        logged.iter().map(|l| l.listened_ms).collect::<Vec<_>>(),
        [200_000, 190_000]
    );
    assert_eq!(
        store
            .music_listens(listener.id, None, now + day)
            .await
            .unwrap()
            .len(),
        3
    );
    // An album's listen isn't a track's: it's counted, never logged.
    store
        .record_listen(listener.id, noflex_core::PlayTarget::Work(c.album), now, 1)
        .await
        .unwrap();
    assert_eq!(
        store
            .music_listens(listener.id, None, now + day)
            .await
            .unwrap()
            .len(),
        3
    );
    assert!(data.played);
    assert_eq!(data.position_ms, None, "a song starts over");
    // Marking played still counts the first play once only.
    store.mark_played(listener.id, target, true).await.unwrap();
    assert_eq!(
        store
            .user_data(listener.id, target)
            .await
            .unwrap()
            .play_count,
        3
    );
    store.delete_library(c.library).await.unwrap();
    store.delete_user(listener.id).await.unwrap();
}

async fn a_category_lists_the_kinds_asked_for_at_any_depth<S: Storage + ?Sized>(store: &S) {
    use crate::{domain::ContentCategory, query::ListWorksQuery};

    let c = catalog(store, "music-category").await;
    let listed = |kinds: Vec<WorkKind>| ListWorksQuery {
        category: Some(ContentCategory::Music),
        kinds,
        recursive: true,
        limit: 50,
        ..Default::default()
    };
    let ids = |page: crate::query::ItemPage<crate::Work>| {
        page.items.into_iter().map(|w| w.id).collect::<Vec<_>>()
    };
    let albums = ids(store
        .list_works(&listed(vec![WorkKind::Album]))
        .await
        .unwrap());
    assert!(
        albums.contains(&c.album),
        "an album under its artist is listed"
    );
    let tracks = ids(store
        .list_works(&listed(vec![WorkKind::Track]))
        .await
        .unwrap());
    assert!(tracks.contains(&c.track));
    // Without kinds, a category is its top level: the artists.
    let top = ids(store.list_works(&listed(vec![])).await.unwrap());
    assert!(top.contains(&c.artist) && !top.contains(&c.album));
    store.delete_library(c.library).await.unwrap();
}

async fn music_facets_count_the_kinds_asked_for<S: Storage + ?Sized>(store: &S) {
    use crate::{
        domain::{ContentCategory, Tag},
        query::{WorkFacet, WorkFacetsQuery},
    };

    let c = catalog(store, "music-category-facets").await;
    let genre = store
        .upsert_tag(&Tag {
            id: noflex_core::TagId::new(),
            namespace: "genre".into(),
            parent_id: None,
            slug: "category-facets-shoegaze".into(),
            display: "Shoegaze".into(),
            metadata: async_graphql::Json(serde_json::json!({})),
        })
        .await
        .unwrap();
    store
        .assign_tag(genre, noflex_core::TagTarget::Work(c.track), 1.0, "test")
        .await
        .unwrap();
    let edition = store.editions_for_work(c.track).await.unwrap()[0].id;
    let mut file = store.media_files_for_edition(edition).await.unwrap()[0].clone();
    file.probe = serde_json::json!({ "audio": [{ "codec": "flac", "channels": 2 }] }).into();
    store.upsert_media_file(&file).await.unwrap();

    let facets = |kinds: Vec<WorkKind>| WorkFacetsQuery {
        category: Some(ContentCategory::Music),
        kinds,
        ..Default::default()
    };
    let count = |all: &[crate::query::WorkFacetValues], facet: WorkFacet, value: &str| {
        all.iter()
            .find(|f| f.facet == facet)
            .and_then(|f| f.values.iter().find(|v| v.value == value))
            .map(|v| v.work_count)
    };
    let tracks = store
        .work_facets(&facets(vec![WorkKind::Track]))
        .await
        .unwrap();
    assert_eq!(
        count(&tracks, WorkFacet::Genre, "category-facets-shoegaze"),
        Some(1),
        "a track's genre counts among Music's tracks"
    );
    assert!(
        count(&tracks, WorkFacet::AudioCodec, "flac").is_some_and(|n| n >= 1),
        "a track's own file counts for it"
    );
    // The top level is the artists, which carry no genre of their own.
    let artists = store.work_facets(&facets(vec![])).await.unwrap();
    assert_eq!(
        count(&artists, WorkFacet::Genre, "category-facets-shoegaze"),
        None
    );

    store.delete_library(c.library).await.unwrap();
}

/// Home's Watch again leaves music to Music, which asks for its tracks.
async fn played_music_stays_off_watch_again<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-watch-again").await;
    let listener = super::make_user("watch-again-listener", false);
    store.upsert_user(&listener).await.unwrap();
    store
        .record_listen(
            listener.id,
            noflex_core::PlayTarget::Work(c.track),
            time::OffsetDateTime::now_utc(),
            200_000,
        )
        .await
        .unwrap();
    let home = store
        .recently_played_for_user(listener.id, 10, &[])
        .await
        .unwrap();
    assert!(home.is_empty(), "a song isn't something to watch again");
    let music = store
        .recently_played_for_user(listener.id, 10, &[WorkKind::Track])
        .await
        .unwrap();
    assert_eq!(music.iter().map(|w| w.id).collect::<Vec<_>>(), [c.track]);
    store.delete_library(c.library).await.unwrap();
    store.delete_user(listener.id).await.unwrap();
}

/// Home's Recently Added leaves music's artists to Music by excluding kinds,
/// and a mix narrowed to a genre asks which of its picks are in it.
async fn leaving_kinds_out_of_a_listing<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-recently-added").await;
    let listed = |exclude_kinds: Vec<WorkKind>| crate::query::ListWorksQuery {
        library: Some(c.library),
        exclude_kinds,
        recursive: true,
        limit: 10,
        ..Default::default()
    };
    let all = store.list_works(&listed(Vec::new())).await.unwrap();
    assert_eq!(all.items.len(), 3);
    let rest = store
        .list_works(&listed(vec![WorkKind::Artist, WorkKind::Album]))
        .await
        .unwrap();
    assert_eq!(
        rest.items.iter().map(|w| w.id).collect::<Vec<_>>(),
        [c.track]
    );
    let within = store
        .list_works(&crate::query::ListWorksQuery {
            within: Some(vec![c.album, c.artist]),
            ..listed(vec![WorkKind::Artist])
        })
        .await
        .unwrap();
    assert_eq!(
        within.items.iter().map(|w| w.id).collect::<Vec<_>>(),
        [c.album],
        "only the works named, less the kinds left out"
    );
    store.delete_library(c.library).await.unwrap();
}

/// A listener's tops count their own listens in the window, a genre once
/// per listen whether the track or its album carries it.
async fn listening_tops_rank_what_was_heard_most<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-tops").await;
    let library = store.get_work(c.album).await.unwrap().unwrap().library_id;
    let now = time::OffsetDateTime::now_utc();
    let mut other = make_work_of_kind(library, WorkKind::Track, "Other", now);
    other.parent_id = Some(c.album);
    store.upsert_work(&other).await.unwrap();
    set_track(
        store,
        MusicTrack {
            work_id: c.track,
            artist_credit: "Artist".into(),
            ..Default::default()
        },
        vec![TrackArtist {
            artist: c.artist,
            role: CreditRole::Main,
        }],
    )
    .await;
    let genre = |slug: &str| crate::domain::ProviderTag {
        namespace: "genre".into(),
        slug: slug.into(),
        display: slug.into(),
        metadata: serde_json::json!({}),
        assignment: serde_json::json!({}),
    };
    for (work, tags) in [
        (c.track, vec![genre("rock")]),
        (c.album, vec![genre("rock"), genre("pop")]),
    ] {
        store
            .replace_provider_tags(
                noflex_core::TagTarget::Work(work),
                "provider:file",
                &tags,
                |_, _| None,
            )
            .await
            .unwrap();
    }
    let listener = super::make_user("tops-listener", false);
    let stranger = super::make_user("tops-stranger", false);
    store.upsert_user(&listener).await.unwrap();
    store.upsert_user(&stranger).await.unwrap();
    let listen =
        |user, track, ms| store.record_listen(user, noflex_core::PlayTarget::Work(track), now, ms);
    for _ in 0..3 {
        listen(listener.id, c.track, 100).await.unwrap();
    }
    listen(listener.id, other.id, 50).await.unwrap();
    for _ in 0..5 {
        listen(stranger.id, other.id, 10).await.unwrap();
    }
    let tops = store
        .listening_tops(listener.id, None, now + time::Duration::seconds(1), 10)
        .await
        .unwrap();
    let keys = |counts: &[crate::music::ListenCount<WorkId>]| {
        counts
            .iter()
            .map(|c| (c.key, c.listens, c.listened_ms))
            .collect::<Vec<_>>()
    };
    assert_eq!(keys(&tops.tracks), [(c.track, 3, 300), (other.id, 1, 50)]);
    assert_eq!(keys(&tops.albums), [(c.album, 4, 350)]);
    assert_eq!(
        keys(&tops.artists),
        [(c.artist, 3, 300)],
        "credited tracks only"
    );
    let rock = store
        .tag_by_slug("genre", "rock")
        .await
        .unwrap()
        .unwrap()
        .id;
    let pop = store.tag_by_slug("genre", "pop").await.unwrap().unwrap().id;
    assert_eq!(
        tops.genres
            .iter()
            .map(|g| (g.key, g.listens))
            .collect::<Vec<_>>(),
        [(rock, 4), (pop, 4)]
    );
    store.delete_library(c.library).await.unwrap();
    store.delete_user(listener.id).await.unwrap();
    store.delete_user(stranger.id).await.unwrap();
}

/// A provider's album type stands only where the tags say none, and a
/// rescan of untagged files keeps it.
async fn a_provider_s_album_type_fills_in_for_the_tags<S: Storage + ?Sized>(store: &S) {
    let c = catalog(store, "music-album-type").await;
    let write = |info: MusicAlbum| {
        atomic(store, move |tx| {
            let info = info.clone();
            Box::pin(async move { tx.set_music_album(c.album, &info).await })
        })
    };
    let read = || async { store.music_albums(&[c.album]).await.unwrap()[&c.album].album_type };
    write(MusicAlbum::default()).await.unwrap();
    assert!(
        store
            .set_provider_album_type(c.album, AlbumType::Ep)
            .await
            .unwrap()
    );
    assert_eq!(read().await, AlbumType::Ep);
    write(MusicAlbum::default()).await.unwrap();
    assert_eq!(read().await, AlbumType::Ep, "a rescan keeps the provider's");
    write(MusicAlbum {
        album_type: AlbumType::Live,
        album_type_tagged: true,
        ..Default::default()
    })
    .await
    .unwrap();
    assert_eq!(read().await, AlbumType::Live, "the tags win");
    assert!(
        !store
            .set_provider_album_type(c.album, AlbumType::Ep)
            .await
            .unwrap()
    );
    assert_eq!(read().await, AlbumType::Live);
    store.delete_library(c.library).await.unwrap();
}

/// Music's sweeps count only results of the bytes a file has now.
async fn analysis_counts_follow_what_s_current<S: Storage + ?Sized>(store: &S) {
    let before = store.music_analysis_counts().await.unwrap();
    let c = catalog(store, "music-analysis-counts").await;
    set_track(
        store,
        MusicTrack {
            work_id: c.track,
            artist_credit: "Artist".into(),
            ..Default::default()
        },
        vec![],
    )
    .await;
    let file = store.media_file_by_id(c.file).await.unwrap().unwrap();
    let waveform = |size_bytes: u64| crate::waveform::MediaWaveform {
        file: c.file,
        size_bytes,
        mtime: file.mtime,
        value: Some(crate::waveform::Waveform {
            peaks: vec![1; crate::waveform::WAVEFORM_BINS],
            rms: vec![1; crate::waveform::WAVEFORM_BINS],
            duration_ms: 1_000,
        }),
        measured_at: time::OffsetDateTime::now_utc(),
    };
    store
        .keep_media_waveform(&waveform(file.size_bytes))
        .await
        .unwrap();
    let after = store.music_analysis_counts().await.unwrap();
    assert_eq!(after.tracks, before.tracks + 1);
    assert_eq!(after.track_files, before.track_files + 1);
    assert_eq!(after.waveforms_read, before.waveforms_read + 1);
    assert_eq!(after.loudness_measured, before.loudness_measured);
    assert_eq!(after.sonic_analysed, before.sonic_analysed);
    let contents = store.library_contents(&[c.library]).await.unwrap();
    assert_eq!(contents.len(), 1);
    assert_eq!(contents[0].tracks, 1);
    assert!(contents[0].changed_at.is_some());
    assert!(
        store
            .library_contents(&[noflex_core::LibraryId::new()])
            .await
            .unwrap()
            .is_empty()
    );
    store.delete_library(c.library).await.unwrap();
}

async fn has_lyrics<S: Storage + ?Sized>(store: &S, track: WorkId) -> bool {
    store.music_tracks(&[track]).await.unwrap()[&track].has_lyrics
}

async fn online_lyrics_are_kept_and_count_as_lyrics<S: Storage + ?Sized>(store: &S) {
    use crate::music::OnlineLyrics;

    let c = catalog(store, "music-online-lyrics").await;
    let track = MusicTrack {
        work_id: c.track,
        artist_credit: "Artist".into(),
        ..Default::default()
    };
    set_track(store, track, Vec::new()).await;
    assert_eq!(store.online_lyrics(c.track).await.unwrap(), None);
    assert!(!has_lyrics(store, c.track).await);

    let now = time::OffsetDateTime::now_utc();
    let miss = OnlineLyrics {
        work_id: c.track,
        provider: None,
        text: None,
        synced: false,
        instrumental: false,
        source: None,
        fetched_at: now,
        retry_at: Some(now + time::Duration::days(7)),
    };
    store.record_online_lyrics(&miss).await.unwrap();
    assert_eq!(store.online_lyrics(c.track).await.unwrap(), Some(miss));
    assert!(!has_lyrics(store, c.track).await, "a miss is no lyrics");

    let found = OnlineLyrics {
        work_id: c.track,
        provider: Some("lyrics-provider".into()),
        text: Some("[00:01.00] A line".into()),
        synced: true,
        instrumental: false,
        source: Some(noflex_core::providers::TextSource {
            name: "Lyrics Provider".into(),
            url: Some("https://lyrics.example".into()),
            license: None,
            license_url: None,
        }),
        fetched_at: now,
        retry_at: None,
    };
    store.record_online_lyrics(&found).await.unwrap();
    assert_eq!(
        store.online_lyrics(c.track).await.unwrap(),
        Some(found.clone())
    );
    assert!(
        has_lyrics(store, c.track).await,
        "found online, it has lyrics"
    );

    assert!(matches!(
        store
            .record_online_lyrics(&OnlineLyrics {
                work_id: WorkId::new(),
                ..found
            })
            .await,
        Err(crate::StorageError::NotFound)
    ));
    store.delete_library(c.library).await.unwrap();
}
