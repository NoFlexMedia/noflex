// SPDX-License-Identifier: AGPL-3.0-only
//
// The music library as plugins' `host-music` reads and writes it for a
// listener: what a protocol's star, rating, play, playlist and saved queue
// do to the listener's own state.

use std::sync::Arc;

use noflex_core::{
    EditionId, LibraryId, MediaFileId, MetadataStatus, PlayTarget, UserId, UserRole, WorkId,
    WorkKind,
};
use noflex_graphql::{MusicApi, PlayQueueHub};
use noflex_plugin_host::{
    PluginId,
    music::{Listener, MusicError, MusicService, PlaylistChange, QueueSave},
};
use noflex_storage::{
    Storage,
    domain::{ChaptersSource, Edition, Library, LibraryKind, MediaFile, User, Work},
};
use noflex_storage_turso::TursoStore;
use serde_json::json;
use time::OffsetDateTime;

fn work(library: LibraryId, kind: WorkKind, title: &str, parent: Option<WorkId>) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: parent,
        library_id: library,
        title: title.into(),
        sort_title: title.to_lowercase(),
        year: Some(2001),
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
        // Added well before anything is starred, so a star's time is its own.
        added_at: now - time::Duration::days(30),
        updated_at: now,
    }
}

struct Fixture {
    store: Arc<TursoStore>,
    api: MusicApi,
    listener: Listener,
    album: WorkId,
    artist: WorkId,
    tracks: Vec<WorkId>,
}

async fn fixture() -> Fixture {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let user = UserId::new();
    store
        .upsert_user(&User {
            id: user,
            username: "listener".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: true,
            role: UserRole::Admin,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        })
        .await
        .expect("user");
    let library = Library {
        id: LibraryId::new(),
        name: "Music".into(),
        kind: LibraryKind::Music,
        paths: vec!["/music".into()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let artist = work(library.id, WorkKind::Artist, "Band", None);
    let album = work(library.id, WorkKind::Album, "Album", Some(artist.id));
    store.upsert_work(&artist).await.expect("artist");
    store.upsert_work(&album).await.expect("album");
    let mut tracks = Vec::new();
    for (number, title) in [(1, "One"), (2, "Two"), (3, "Three")] {
        let mut track = work(library.id, WorkKind::Track, title, Some(album.id));
        track.index_number = Some(number);
        track.parent_index = Some(1);
        store.upsert_work(&track).await.expect("track");
        let edition = store
            .upsert_edition(&Edition {
                id: EditionId::new(),
                work_id: track.id,
                name: "Default".into(),
                runtime_ms: Some(180_000),
                chapters: vec![],
                chapters_source: ChaptersSource::File,
            })
            .await
            .expect("edition");
        store
            .upsert_media_file(&MediaFile {
                id: MediaFileId::new(),
                edition_id: edition,
                path: format!("/music/Band/Album/0{number} {title}.flac"),
                part_index: 0,
                size_bytes: 1_000,
                mtime: OffsetDateTime::now_utc(),
                container: Some("flac".into()),
                probe: json!({}).into(),
                subtitle_tracks: vec![],
            })
            .await
            .expect("file");
        tracks.push(track.id);
    }
    let api = MusicApi::new(store.clone(), None, Arc::new(PlayQueueHub::default()));
    Fixture {
        store,
        api,
        listener: Listener {
            user,
            plugin: PluginId("protocol".into()),
        },
        album: album.id,
        artist: artist.id,
        tracks,
    }
}

#[tokio::test]
async fn an_album_reads_as_its_tracks_in_order_and_ids_keep_their_kind() {
    let f = fixture().await;
    let folders = f.api.folders(&f.listener).await.unwrap();
    assert_eq!(folders.len(), 1);
    let album = f.api.album(&f.listener, f.album).await.unwrap();
    assert_eq!(album.album.track_count, 3);
    assert_eq!(album.album.duration_ms, 540_000);
    assert_eq!(album.album.artist_id, Some(f.artist.to_string()));
    let titles: Vec<&str> = album.tracks.iter().map(|t| t.title.as_str()).collect();
    assert_eq!(titles, ["One", "Two", "Three"]);
    let file = album.tracks[0].file.as_ref().expect("file");
    assert_eq!(file.suffix, "flac");
    assert_eq!(file.content_type, "audio/flac");
    assert_eq!(
        album.tracks[0]
            .album_artist
            .as_ref()
            .map(|a| a.name.as_str()),
        Some("Band")
    );
    assert_eq!(
        f.api.track(&f.listener, f.album).await.unwrap_err(),
        MusicError::NotFound,
        "an album's id isn't a track's"
    );
    assert_eq!(
        f.api
            .artist(&f.listener, f.artist)
            .await
            .unwrap()
            .albums
            .len(),
        1
    );
}

#[tokio::test]
async fn stars_ratings_and_plays_are_the_listeners_own() {
    let f = fixture().await;
    let track = f.tracks[1];
    let before = time::OffsetDateTime::now_utc().unix_timestamp() * 1000 - 1000;
    f.api
        .star(&f.listener, vec![track, f.album], true)
        .await
        .unwrap();
    f.api.set_rating(&f.listener, track, 4).await.unwrap();
    f.api
        .scrobble(&f.listener, track, None, true, "phone".into())
        .await
        .unwrap();
    let data = f
        .store
        .user_data(f.listener.user, PlayTarget::Work(track))
        .await
        .unwrap();
    assert!(data.favorite);
    assert_eq!(data.rating, Some(8.0), "four stars are 8 of 10");
    assert_eq!(data.play_count, 1);
    let read = f.api.track(&f.listener, track).await.unwrap();
    assert_eq!(read.state.rating, Some(4));
    assert!(
        read.state.starred_at.is_some_and(|at| at >= before),
        "starred when it was starred, not when it was added"
    );
    // Starring it again keeps when it was first starred.
    f.api.star(&f.listener, vec![track], true).await.unwrap();
    assert_eq!(
        f.api
            .track(&f.listener, track)
            .await
            .unwrap()
            .state
            .starred_at,
        read.state.starred_at
    );
    let starred = f.api.starred(&f.listener, None).await.unwrap();
    assert_eq!(starred.tracks.len(), 1);
    assert_eq!(starred.albums.len(), 1);

    f.api.set_rating(&f.listener, track, 0).await.unwrap();
    let data = f
        .store
        .user_data(f.listener.user, PlayTarget::Work(track))
        .await
        .unwrap();
    assert_eq!(data.rating, None, "no stars clears the rating");

    f.api
        .scrobble(&f.listener, f.tracks[0], None, false, "phone".into())
        .await
        .unwrap();
    let playing = f.api.playing_now(&f.listener).await.unwrap();
    assert_eq!(playing.len(), 1);
    assert_eq!(playing[0].track.id, f.tracks[0].to_string());
    assert_eq!(playing[0].player, "phone");
}

#[tokio::test]
async fn playlist_edits_count_the_tracks_as_listed() {
    let f = fixture().await;
    let created = f
        .api
        .create_playlist(&f.listener, "Mix".into(), f.tracks.clone())
        .await
        .unwrap();
    assert_eq!(created.playlist.track_count, 3);
    assert_eq!(created.playlist.owner, "listener");
    let id = noflex_core::PlaylistId::from_uuid(created.playlist.id.parse().unwrap());
    f.api
        .update_playlist(
            &f.listener,
            id,
            PlaylistChange {
                name: Some("Renamed".into()),
                remove_indexes: vec![0, 2],
                add: vec![f.tracks[0]],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let read = f.api.playlist(&f.listener, id).await.unwrap();
    assert_eq!(read.playlist.name, "Renamed");
    let order: Vec<String> = read.tracks.iter().map(|t| t.id.clone()).collect();
    assert_eq!(order, [f.tracks[1].to_string(), f.tracks[0].to_string()]);
    assert!(matches!(
        f.api
            .create_playlist(&f.listener, "Bad".into(), vec![f.album])
            .await,
        Err(MusicError::BadInput(_))
    ));
    let other = Listener {
        user: UserId::new(),
        plugin: f.listener.plugin.clone(),
    };
    assert_eq!(
        f.api.delete_playlist(&other, id).await.unwrap_err(),
        MusicError::NotFound,
        "someone else's playlist is no one's to them"
    );
    f.api.delete_playlist(&f.listener, id).await.unwrap();
    assert!(f.api.playlists(&f.listener).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_saved_queue_is_one_queue_kept_up_to_date() {
    let f = fixture().await;
    assert!(f.api.play_queue(&f.listener).await.unwrap().is_none());
    let save = |current, position_ms| QueueSave {
        tracks: f.tracks.clone(),
        current: Some(current),
        position_ms,
        player: "phone".into(),
    };
    f.api
        .save_play_queue(&f.listener, save(f.tracks[1], 12_000))
        .await
        .unwrap();
    f.api
        .save_play_queue(&f.listener, save(f.tracks[2], 3_000))
        .await
        .unwrap();
    let queues = f.store.list_play_queues(f.listener.user, 10).await.unwrap();
    assert_eq!(queues.len(), 1, "a later save updates the saved queue");
    let queue = f.api.play_queue(&f.listener).await.unwrap().unwrap();
    assert_eq!(queue.tracks.len(), 3);
    assert_eq!(queue.current, Some(f.tracks[2].to_string()));
    assert_eq!(queue.position_ms, 3_000);
    assert_eq!(queue.changed_by, "phone");
}

#[tokio::test]
async fn an_app_sees_when_music_changed_and_only_an_administrator_scans() {
    let f = fixture().await;
    let folders = f.api.folders(&f.listener).await.unwrap();
    assert!(folders[0].changed_at.is_some(), "its works say when");
    let status = f.api.scan_status(&f.listener).await.unwrap();
    assert!(!status.scanning);
    assert_eq!(status.tracks, f.tracks.len() as u64);
    // The listener here is an administrator, but no scanner was given.
    assert!(matches!(
        f.api.start_scan(&f.listener).await,
        Err(MusicError::Unavailable)
    ));

    let listener = UserId::new();
    f.store
        .upsert_user(&User {
            id: listener,
            username: "someone".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: false,
            role: UserRole::User,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
            browses_people: false,
        })
        .await
        .unwrap();
    let someone = Listener {
        user: listener,
        plugin: PluginId("protocol".into()),
    };
    assert!(matches!(
        f.api.start_scan(&someone).await,
        Err(MusicError::Denied)
    ));
    assert_eq!(
        f.api.scan_status(&someone).await.unwrap().tracks,
        0,
        "nothing they can see"
    );
}
