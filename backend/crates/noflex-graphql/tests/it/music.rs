// SPDX-License-Identifier: AGPL-3.0-only
//
// An album, its tracks and their performers, and an artist's page, as
// clients read them.

use std::sync::Arc;

use async_graphql::Request;
use noflex_auth::JwtConfig;
use noflex_core::{
    EditionId, LibraryId, MediaFileId, MetadataStatus, UserId, UserRole, WorkId, WorkKind,
};
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_storage::{
    RequestUser, Storage,
    domain::{ChaptersSource, Edition, Library, LibraryKind, MediaFile, User, Work},
    music::{AlbumType, CreditRole, MusicAlbum, MusicTrack, TrackArtist},
    store::atomic,
};
use noflex_storage_turso::TursoStore;
use serde_json::{Value, json};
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
    }
}

struct Fixture {
    schema: NoflexSchema,
    admin: UserId,
    album: WorkId,
    guest: WorkId,
    hit: WorkId,
}

async fn track(
    store: &TursoStore,
    library: LibraryId,
    album: WorkId,
    (disc, number, title): (i32, i32, &str),
    credits: Vec<TrackArtist>,
) -> WorkId {
    let mut track = work(library, WorkKind::Track, title, Some(album));
    track.parent_index = Some(disc);
    track.index_number = Some(number);
    store.upsert_work(&track).await.expect("track");
    let edition = store
        .upsert_edition(&Edition {
            id: EditionId::new(),
            work_id: track.id,
            name: "Default".into(),
            runtime_ms: Some(200_000),
            chapters: vec![],
            chapters_source: ChaptersSource::File,
        })
        .await
        .expect("edition");
    store
        .upsert_media_file(&MediaFile {
            id: MediaFileId::new(),
            edition_id: edition,
            path: format!("/music/{title}.flac"),
            part_index: 0,
            size_bytes: 5,
            mtime: OffsetDateTime::now_utc(),
            container: Some("flac".into()),
            probe: json!({}).into(),
            subtitle_tracks: vec![],
        })
        .await
        .expect("file");
    let row = MusicTrack {
        work_id: track.id,
        artist_credit: title.into(),
        ..Default::default()
    };
    atomic(store, |tx| {
        Box::pin(async move { tx.set_music_track(&row, &credits).await })
    })
    .await
    .expect("track row");
    track.id
}

async fn fixture() -> Fixture {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let admin = UserId::new();
    store
        .upsert_user(&User {
            id: admin,
            username: "admin".into(),
            display_name: None,
            password_hash: String::new(),
            is_admin: true,
            role: UserRole::Admin,
            created_at: OffsetDateTime::now_utc(),
            avatar_updated_at: None,
            has_pin: false,
        })
        .await
        .expect("admin");
    let library = Library {
        id: LibraryId::new(),
        name: "Music".into(),
        kind: LibraryKind::Music,
        paths: vec!["/music".into()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let lib = library.id;

    let band = work(lib, WorkKind::Artist, "Band", None);
    let guest = work(lib, WorkKind::Artist, "Guest", None);
    let other = work(lib, WorkKind::Artist, "Other Band", None);
    let album = work(lib, WorkKind::Album, "Album", Some(band.id));
    let mut split = work(lib, WorkKind::Album, "Split", Some(other.id));
    split.year = Some(2020);
    for w in [&band, &guest, &other, &album, &split] {
        store.upsert_work(w).await.expect("work");
    }
    let info = MusicAlbum {
        artist_credit: "Band".into(),
        album_type: AlbumType::Ep,
        ..Default::default()
    };
    let album_id = album.id;
    atomic(store.as_ref(), |tx| {
        Box::pin(async move { tx.set_music_album(album_id, &info).await })
    })
    .await
    .expect("album row");

    let main = |artist| TrackArtist {
        artist,
        role: CreditRole::Main,
    };
    let featuring = TrackArtist {
        artist: guest.id,
        role: CreditRole::Featured,
    };
    track(&store, lib, album.id, (2, 1, "Closer"), vec![main(band.id)]).await;
    let hit = track(
        &store,
        lib,
        album.id,
        (1, 2, "Hit"),
        vec![main(band.id), featuring],
    )
    .await;
    track(&store, lib, album.id, (1, 1, "Opener"), vec![main(band.id)]).await;
    track(
        &store,
        lib,
        split.id,
        (1, 1, "Guest Spot"),
        vec![main(guest.id)],
    )
    .await;
    store
        .mark_played(admin, noflex_core::PlayTarget::Work(hit), true)
        .await
        .expect("plays");

    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        jwt: Some(Arc::new(
            JwtConfig::dev(b"music-secret-32-bytes-for-tests!!").expect("jwt"),
        )),
        ..Default::default()
    });
    Fixture {
        schema,
        admin,
        album: album.id,
        guest: guest.id,
        hit,
    }
}

async fn run(f: &Fixture, query: &str, variables: Value) -> Value {
    let request = Request::new(query)
        .variables(async_graphql::Variables::from_json(variables))
        .data(RequestUser {
            user_id: f.admin,
            is_admin: true,
        });
    let response = f.schema.execute(request).await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().expect("json")
}

#[tokio::test]
async fn an_album_lists_its_tracks_by_disc_with_their_performers() {
    let f = fixture().await;
    let data = run(
        &f,
        "query($album: ID!) {
            work(id: $album) { musicAlbum { albumType artistCredit } }
            works(filter: { parentId: $album }, sort: INDEX_ASC) {
                edges { node {
                    title parentIndex indexNumber
                    musicTrack { artists { role artist { title } } }
                } }
            }
        }",
        json!({ "album": f.album.to_string() }),
    )
    .await;
    assert_eq!(
        data["work"]["musicAlbum"],
        json!({ "albumType": "EP", "artistCredit": "Band" })
    );
    let tracks = data["works"]["edges"].as_array().unwrap();
    let titles: Vec<_> = tracks.iter().map(|e| &e["node"]["title"]).collect();
    assert_eq!(titles, ["Opener", "Hit", "Closer"]);
    assert_eq!(
        tracks[1]["node"]["musicTrack"]["artists"],
        json!([
            { "role": "MAIN", "artist": { "title": "Band" } },
            { "role": "FEATURED", "artist": { "title": "Guest" } },
        ])
    );
}

#[tokio::test]
async fn an_artist_page_has_appearances_and_top_tracks() {
    let f = fixture().await;
    let data = run(
        &f,
        "query($guest: ID!) {
            work(id: $guest) {
                appearsOn { title }
                topTracks(first: 1) { id }
            }
            works(filter: { kinds: [ARTIST], hasChildren: true }, sort: TITLE_ASC) {
                edges { node { title } }
            }
        }",
        json!({ "guest": f.guest.to_string() }),
    )
    .await;
    // The guest's own split is filed under another artist, and so is Band's
    // album they feature on.
    let appears: Vec<_> = data["work"]["appearsOn"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["title"].as_str().unwrap())
        .collect();
    assert_eq!(appears, ["Split", "Album"]);
    assert_eq!(
        data["work"]["topTracks"],
        json!([{ "id": f.hit.to_string() }])
    );
    let album_artists: Vec<_> = data["works"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["node"]["title"].as_str().unwrap())
        .collect();
    assert_eq!(
        album_artists,
        ["Band", "Other Band"],
        "Guest holds no album"
    );
}
