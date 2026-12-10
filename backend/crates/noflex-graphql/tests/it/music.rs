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
    store: Arc<TursoStore>,
    schema: NoflexSchema,
    admin: UserId,
    album: WorkId,
    guest: WorkId,
    hit: WorkId,
    opener: WorkId,
    closer: WorkId,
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
            browses_people: false,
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
        label: Some("Warp Records".into()),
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
    let closer = track(&store, lib, album.id, (2, 1, "Closer"), vec![main(band.id)]).await;
    let hit = track(
        &store,
        lib,
        album.id,
        (1, 2, "Hit"),
        vec![main(band.id), featuring],
    )
    .await;
    let opener = track(&store, lib, album.id, (1, 1, "Opener"), vec![main(band.id)]).await;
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
    for (track, genre) in [(opener, "Rock"), (hit, "Rock"), (closer, "Rock")] {
        store
            .replace_provider_tags(
                noflex_core::TagTarget::Work(track),
                "provider:file",
                &[noflex_storage::domain::ProviderTag {
                    namespace: "genre".into(),
                    slug: genre.to_lowercase(),
                    display: genre.into(),
                    metadata: json!({}),
                    assignment: json!({}),
                }],
                |_, _| None,
            )
            .await
            .expect("genre");
    }

    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        jwt: Some(Arc::new(
            JwtConfig::dev(b"music-secret-32-bytes-for-tests!!").expect("jwt"),
        )),
        ..Default::default()
    });
    Fixture {
        store,
        schema,
        admin,
        album: album.id,
        guest: guest.id,
        hit,
        opener,
        closer,
    }
}

fn request(f: &Fixture, user: UserId, query: &str, variables: Value) -> Request {
    Request::new(query)
        .variables(async_graphql::Variables::from_json(variables))
        .data(RequestUser {
            user_id: user,
            is_admin: user == f.admin,
        })
        .data(noflex_auth::Principal {
            user_id: user,
            is_admin: user == f.admin,
            session_id: None,
        })
}

async fn run(f: &Fixture, query: &str, variables: Value) -> Value {
    let response = f
        .schema
        .execute(request(f, f.admin, query, variables))
        .await;
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().expect("json")
}

/// The error code `query` fails with.
async fn fails(f: &Fixture, user: UserId, query: &str, variables: Value) -> String {
    let response = f.schema.execute(request(f, user, query, variables)).await;
    let error = response.errors.first().expect("an error");
    error
        .extensions
        .as_ref()
        .and_then(|e| e.get("code"))
        .map(|c| c.to_string())
        .unwrap_or_else(|| error.message.clone())
}

#[tokio::test]
async fn recently_added_leaves_music_to_its_own_shelf() {
    let f = fixture().await;
    let data = run(
        &f,
        "{ home: recentlyAdded { nodes { id } }
           albums: recentlyAdded(category: MUSIC, kinds: [ALBUM]) { nodes { id } } }",
        json!({}),
    )
    .await;
    assert_eq!(data["home"]["nodes"], json!([]));
    let albums = data["albums"]["nodes"].as_array().unwrap();
    assert_eq!(albums.len(), 2);
    assert!(
        albums
            .iter()
            .any(|album| album["id"] == f.album.to_string())
    );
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

const QUEUE: &str = "id version currentItemId shuffle length
    items(offset: 0) { itemId origin track { id } }";

fn tracks_of(queue: &Value) -> Vec<String> {
    queue["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["track"]["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_queue_plays_an_album_and_takes_changes_from_any_device() {
    use futures::StreamExt;

    let f = fixture().await;
    let created = run(
        &f,
        &format!(
            "mutation($album: ID!, $start: ID!) {{
                createPlayQueue(source: {{ album: $album }}, startWorkId: $start) {{ {QUEUE} }}
            }}"
        ),
        json!({ "album": f.album.to_string(), "start": f.hit.to_string() }),
    )
    .await["createPlayQueue"]
        .clone();
    let id = created["id"].as_str().unwrap().to_string();
    let ids = |w: &[WorkId]| w.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(tracks_of(&created), ids(&[f.opener, f.hit, f.closer]));
    assert_eq!(
        created["currentItemId"],
        json!(1),
        "starts at the chosen track"
    );

    // A controller follows the queue while the player changes it.
    let mut live = f.schema.execute_stream(request(
        &f,
        f.admin,
        "subscription($id: ID!) { playQueue(id: $id) { version currentItemId } }",
        json!({ "id": id }),
    ));
    let first = live.next().await.unwrap();
    assert_eq!(
        first.data.into_json().unwrap()["playQueue"]["version"],
        json!(1)
    );

    let added = run(
        &f,
        &format!(
            "mutation($id: ID!, $guest: ID!) {{
                playQueueAdd(id: $id, source: {{ works: [$guest] }}, placement: NEXT, version: 1) {{ {QUEUE} }}
            }}"
        ),
        json!({ "id": id, "guest": f.album.to_string() }),
    )
    .await["playQueueAdd"]
        .clone();
    assert_eq!(added["length"], json!(6));
    assert_eq!(
        tracks_of(&added),
        ids(&[f.opener, f.hit, f.opener, f.hit, f.closer, f.closer]),
        "the album plays next, after the current track"
    );
    let pushed = live.next().await.unwrap().data.into_json().unwrap();
    assert_eq!(pushed["playQueue"]["version"], json!(2));

    // A change made against the version before it is refused.
    let stale = fails(
        &f,
        f.admin,
        "mutation($id: ID!) { playQueueSetShuffle(id: $id, shuffle: true, version: 1) { id } }",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(stale, "\"CONFLICT\"");

    // Progress within a track isn't a change; skipping is.
    let same = run(
        &f,
        "mutation($id: ID!) { playQueuePosition(id: $id, itemId: 1, positionMs: 5000) { version positionMs } }",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(
        same["playQueuePosition"],
        json!({ "version": 2, "positionMs": 5000 })
    );
    let skipped = run(
        &f,
        "mutation($id: ID!) { playQueuePosition(id: $id, itemId: 2, positionMs: 0) { version currentItemId } }",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(
        skipped["playQueuePosition"],
        json!({ "version": 3, "currentItemId": 2 })
    );
    let pushed = live.next().await.unwrap().data.into_json().unwrap();
    assert_eq!(
        pushed["playQueue"],
        json!({ "version": 3, "currentItemId": 2 })
    );

    // Another listener can't see or change it.
    let stranger = UserId::new();
    let read = f
        .schema
        .execute(request(
            &f,
            stranger,
            "query($id: ID!) { playQueue(id: $id) { id } }",
            json!({ "id": id }),
        ))
        .await;
    assert_eq!(read.data.into_json().unwrap()["playQueue"], Value::Null);
    let code = fails(
        &f,
        stranger,
        "mutation($id: ID!) { playQueueClearUpcoming(id: $id) { id } }",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(code, "\"NOT_FOUND\"");
}

#[tokio::test]
async fn a_queue_saves_as_a_playlist_in_the_order_it_plays() {
    let f = fixture().await;
    let queue = run(
        &f,
        "mutation($album: ID!, $hit: ID!) {
            createPlayQueue(source: { works: [$album, $hit] }) { id }
        }",
        json!({ "album": f.album.to_string(), "hit": f.hit.to_string() }),
    )
    .await["createPlayQueue"]["id"]
        .clone();
    let saved = run(
        &f,
        "mutation($id: ID!) { savePlayQueueAsPlaylist(id: $id, title: \"Kept\") {
            title items(first: 10) { nodes { work { title } } }
        } }",
        json!({ "id": queue }),
    )
    .await["savePlayQueueAsPlaylist"]
        .clone();
    assert_eq!(
        saved,
        json!({ "title": "Kept", "items": { "nodes": [
            { "work": { "title": "Opener" } },
            { "work": { "title": "Hit" } },
            { "work": { "title": "Closer" } },
        ] } }),
        "in play order, each once"
    );

    // Its cover is its albums': none yet, then the one album's.
    let cover = "{ playlists { nodes { id coverUrl } } }";
    let listed = run(&f, cover, json!({})).await["playlists"]["nodes"][0].clone();
    assert_eq!(listed["coverUrl"], json!(null));
    f.store
        .upsert_image(&noflex_storage::domain::Image {
            target: noflex_storage::domain::ImageTarget::Work(f.album),
            kind: noflex_core::ImageKind::Primary,
            source: noflex_storage::domain::ImageSource::Local,
            path: "/music/cover.jpg".into(),
            width: Some(10),
            height: Some(10),
            language: None,
            provider: None,
        })
        .await
        .unwrap();
    let listed = run(&f, cover, json!({})).await["playlists"]["nodes"][0].clone();
    assert!(
        listed["coverUrl"].as_str().unwrap().starts_with(&format!(
            "/images/playlist/{}/primary?v=",
            listed["id"].as_str().unwrap()
        )),
        "{listed}"
    );

    let stranger = UserId::new();
    assert!(
        fails(
            &f,
            stranger,
            "mutation($id: ID!) { savePlayQueueAsPlaylist(id: $id, title: \"Mine\") { id } }",
            json!({ "id": queue }),
        )
        .await
        .contains("not found"),
        "another listener's queue isn't theirs to save"
    );
}

#[tokio::test]
async fn a_playlist_file_imports_and_exports_by_path() {
    use base64::Engine as _;
    let f = fixture().await;
    let encode = |text: &str| base64::engine::general_purpose::STANDARD.encode(text);
    // A Windows path the library doesn't share falls back to its #EXTINF; a
    // bare file name matches ignoring case; a file elsewhere matches nothing.
    let file = "#EXTM3U\r\n#EXTINF:201,Hit - Hit\r\nC:\\Music\\Hit.flac\r\n\
                opener.FLAC\r\n#EXTINF:-1,Nobody - Nothing\r\n/elsewhere/nothing.mp3\r\n";
    let import = "mutation($file: String!, $title: String) {
        importPlaylist(file: $file, title: $title) {
            playlist { id title items(first: 10) { nodes { work { title } } } }
            matched unmatched unmatchedEntries
        }
    }";
    let imported = run(
        &f,
        import,
        json!({ "file": encode(file), "title": "Mixed" }),
    )
    .await["importPlaylist"]
        .clone();
    assert_eq!(imported["matched"], json!(2));
    assert_eq!(imported["unmatched"], json!(1));
    assert_eq!(
        imported["unmatchedEntries"],
        json!(["/elsewhere/nothing.mp3"])
    );
    assert_eq!(imported["playlist"]["title"], json!("Mixed"));
    assert_eq!(
        imported["playlist"]["items"]["nodes"],
        json!([{ "work": { "title": "Hit" } }, { "work": { "title": "Opener" } }])
    );

    let id = imported["playlist"]["id"].clone();
    let export = "query($id: ID!) { playlistM3u(id: $id) }";
    let exported = run(&f, export, json!({ "id": id })).await["playlistM3u"].clone();
    let exported = exported.as_str().unwrap();
    assert_eq!(
        exported,
        "#EXTM3U\n#PLAYLIST:Mixed\n#EXTINF:200,Hit - Hit\nHit.flac\n\
         #EXTINF:200,Opener - Opener\nOpener.flac\n",
        "paths relative to the library's root"
    );
    assert!(
        fails(&f, UserId::new(), export, json!({ "id": id }))
            .await
            .contains("not found"),
        "someone it isn't shared with can't export it"
    );

    // Nothing matched makes nothing.
    let none =
        run(&f, import, json!({ "file": encode("/elsewhere/a.mp3\n") })).await["importPlaylist"]
            .clone();
    assert_eq!(
        none,
        json!({ "playlist": null, "matched": 0, "unmatched": 1, "unmatchedEntries": ["/elsewhere/a.mp3"] })
    );
}

#[tokio::test]
async fn a_smart_playlist_holds_the_tracks_its_rules_match() {
    let f = fixture().await;
    let created = run(
        &f,
        r#"mutation {
            createSmartPlaylist(
                title: "Guest spots",
                rules: { rules: [{ facet: ARTIST, values: ["guest"] }] },
                sort: TITLE_ASC
            ) { id smart smartRules items { edges { node { work { title } } } } }
        }"#,
        json!({}),
    )
    .await["createSmartPlaylist"]
        .clone();
    assert_eq!(created["smart"], json!(true));
    let titles: Vec<_> = created["items"]["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["node"]["work"]["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Guest Spot", "Hit"]);
    let id = created["id"].as_str().unwrap().to_string();

    let queue = run(
        &f,
        "mutation($id: ID!) { createPlayQueue(source: { playlist: $id }) { title length } }",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(
        queue["createPlayQueue"],
        json!({ "title": "Guest spots", "length": 2 })
    );

    let limited = run(
        &f,
        "mutation($id: ID!) { updateSmartPlaylist(id: $id, limit: 1) { items { edges { node { work { title } } } pageInfo { hasNextPage } } } }",
        json!({ "id": id }),
    )
    .await;
    assert_eq!(
        limited["updateSmartPlaylist"]["items"],
        json!({
            "edges": [{ "node": { "work": { "title": "Guest Spot" } } }],
            "pageInfo": { "hasNextPage": false },
        })
    );

    let refused = fails(
        &f,
        f.admin,
        "mutation($id: ID!, $w: ID!) { addPlaylistItems(id: $id, items: [{ kind: WORK, id: $w }]) { id } }",
        json!({ "id": id, "w": f.hit.to_string() }),
    )
    .await;
    assert!(refused.contains("rules"), "{refused}");
}

#[tokio::test]
async fn a_radio_and_autoplay_keep_the_music_going() {
    let f = fixture().await;
    let radio = run(
        &f,
        r#"mutation {
            createPlayQueue(source: { radio: { kind: GENRE, value: "rock" } }) {
                title radio length items(offset: 0) { track { title } }
            }
        }"#,
        json!({}),
    )
    .await["createPlayQueue"]
        .clone();
    assert_eq!(radio["title"], json!("Rock radio"), "named as the tag is");
    let (untagged, _) = station_titles(&f, json!({ "kind": "MOOD", "value": "late-night" })).await;
    assert_eq!(
        untagged, "Late night radio",
        "a slug with no tag reads as a name"
    );
    assert_eq!(radio["radio"], json!(true));
    let mut titles: Vec<_> = radio["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["track"]["title"].as_str().unwrap().to_string())
        .collect();
    titles.sort();
    assert_eq!(
        titles,
        ["Closer", "Hit", "Opener"],
        "every rock track, once"
    );

    // One track, autoplay on: reaching it brings similar tracks after it.
    let queue = run(
        &f,
        "mutation($hit: ID!) { createPlayQueue(source: { works: [$hit] }, autoplay: true) { id length } }",
        json!({ "hit": f.hit.to_string() }),
    )
    .await["createPlayQueue"]
        .clone();
    assert_eq!(queue["length"], json!(1));
    let refilled = run(
        &f,
        "mutation($id: ID!) { playQueuePosition(id: $id, itemId: 0, positionMs: 0) {
            length items(offset: 1) { origin track { title } }
        } }",
        json!({ "id": queue["id"] }),
    )
    .await["playQueuePosition"]
        .clone();
    assert_eq!(refilled["length"], json!(3));
    for item in refilled["items"].as_array().unwrap() {
        assert_eq!(item["origin"], json!("AUTOPLAY"));
        assert_ne!(item["track"]["title"], json!("Hit"), "nothing repeats");
    }
}

/// The titles of a fresh queue playing `radio`, sorted.
async fn station_titles(f: &Fixture, radio: Value) -> (String, Vec<String>) {
    let made = run(
        f,
        "mutation($radio: RadioInput!) { createPlayQueue(source: { radio: $radio }) {
            title items(offset: 0) { track { title } }
        } }",
        json!({ "radio": radio }),
    )
    .await["createPlayQueue"]
        .clone();
    let mut titles: Vec<String> = made["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["track"]["title"].as_str().unwrap().to_string())
        .collect();
    titles.sort();
    titles.dedup();
    (made["title"].as_str().unwrap().to_string(), titles)
}

#[tokio::test]
async fn an_albums_other_editions_share_its_title_or_release_group() {
    let f = fixture().await;
    let album = f.store.get_work(f.album).await.unwrap().unwrap();
    let artist = album.parent_id;
    let make = |title: &str, year, group: Option<&str>, parent| {
        let mut w = work(album.library_id, WorkKind::Album, title, parent);
        w.year = Some(year);
        w.external_ids = group
            .map(|g| noflex_core::ExternalId::new("musicbrainz-release-group", g))
            .into_iter()
            .collect();
        w
    };
    let deluxe = make("Album (Deluxe Edition)", 2015, None, artist);
    let remaster = make("Album - 2011 Remaster", 2011, Some("rg-1"), artist);
    // Filed under another artist, found by its release group alone.
    let elsewhere = make("Album: Live in Tokyo", 2012, Some("rg-1"), None);
    let different = make("Album Two", 2001, None, artist);
    let mut original = album.clone();
    original.external_ids = vec![noflex_core::ExternalId::new(
        "musicbrainz-release-group",
        "rg-1",
    )];
    for w in [&deluxe, &remaster, &elsewhere, &different, &original] {
        f.store.upsert_work(w).await.unwrap();
        let id = w.id;
        atomic(f.store.as_ref(), |tx| {
            Box::pin(async move { tx.set_music_album(id, &MusicAlbum::default()).await })
        })
        .await
        .unwrap();
    }
    let editions = |id: WorkId| {
        let f = &f;
        async move {
            run(
                f,
                "query($id: ID!) { work(id: $id) { musicAlbum { otherEditions { title } } } }",
                json!({ "id": id.to_string() }),
            )
            .await["work"]["musicAlbum"]["otherEditions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| w["title"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(
        editions(f.album).await,
        [
            "Album - 2011 Remaster",
            "Album: Live in Tokyo",
            "Album (Deluxe Edition)"
        ],
        "earliest first"
    );
    assert_eq!(
        editions(deluxe.id).await,
        ["Album - 2011 Remaster", "Album"],
        "the title alone ties the deluxe to the rest; a year-less album goes last"
    );
    assert!(editions(different.id).await.is_empty());
}

#[tokio::test]
async fn an_album_and_a_tracks_credits_are_edited_and_locked() {
    let f = fixture().await;
    let edited = run(
        &f,
        r#"mutation($id: ID!) {
            updateMusicAlbum(workId: $id, fields: {
                albumType: SINGLE, label: "  Ninja   Tune ", catalogNumber: "", albumArtist: "other band"
            }) {
                parentId lockedFields metadataStatus
                musicAlbum { albumType label catalogNumber artistCredit }
            }
        }"#,
        json!({ "id": f.album.to_string() }),
    )
    .await["updateMusicAlbum"]
        .clone();
    let other = f
        .store
        .list_works(&noflex_storage::query::ListWorksQuery {
            kinds: vec![WorkKind::Artist],
            recursive: true,
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap()
        .items
        .into_iter()
        .find(|a| a.title == "Other Band")
        .unwrap();
    assert_eq!(
        edited["parentId"],
        json!(other.id.to_string()),
        "found by name"
    );
    assert_eq!(
        edited["lockedFields"],
        json!(["ALBUM_TYPE", "LABEL", "CATALOG_NUMBER", "ALBUM_ARTIST"])
    );
    assert_eq!(edited["metadataStatus"], json!("USER_EDITED"));
    assert_eq!(
        edited["musicAlbum"],
        json!({ "albumType": "SINGLE", "label": "Ninja Tune", "catalogNumber": null, "artistCredit": "other band" })
    );

    let credited = run(
        &f,
        r#"mutation($id: ID!) {
            setTrackArtists(workId: $id, artists: [
                { name: "Guest" }, { name: "New Voice", role: FEATURED }, { name: "guest" }
            ]) {
                lockedFields
                musicTrack { artistCredit artists { role artist { title } } }
            }
        }"#,
        json!({ "id": f.hit.to_string() }),
    )
    .await["setTrackArtists"]
        .clone();
    assert_eq!(credited["lockedFields"], json!(["ARTISTS"]));
    assert_eq!(
        credited["musicTrack"],
        json!({
            "artistCredit": "Guest feat. New Voice",
            "artists": [
                { "role": "MAIN", "artist": { "title": "Guest" } },
                { "role": "FEATURED", "artist": { "title": "New Voice" } },
            ],
        })
    );
    let refused = fails(
        &f,
        f.admin,
        r#"mutation($id: ID!) { setTrackArtists(workId: $id, artists: [{ name: "  " }]) { id } }"#,
        json!({ "id": f.hit.to_string() }),
    )
    .await;
    assert!(refused.contains("needs an artist"), "{refused}");
}

#[tokio::test]
async fn a_label_radio_plays_the_labels_albums() {
    let f = fixture().await;
    let (title, tracks) =
        station_titles(&f, json!({ "kind": "LABEL", "value": "Warp Records" })).await;
    assert_eq!(title, "Warp Records radio");
    assert_eq!(tracks, ["Closer", "Hit", "Opener"]);
    let (_, none) = station_titles(&f, json!({ "kind": "LABEL", "value": "Ninja Tune" })).await;
    assert!(none.is_empty(), "{none:?}");
}

#[tokio::test]
async fn a_mix_keeps_to_the_genre_it_is_narrowed_to() {
    let f = fixture().await;
    let seeds = json!([f.album.to_string()]);
    let (_, whole) = station_titles(&f, json!({ "kind": "MIX", "seeds": seeds })).await;
    assert!(whole.contains(&"Guest Spot".to_string()), "{whole:?}");

    let (title, rock) = station_titles(
        &f,
        json!({ "kind": "MIX", "seeds": seeds, "value": "genre:rock" }),
    )
    .await;
    assert_eq!(title, "Album · rock");
    assert_eq!(rock, ["Closer", "Hit", "Opener"]);

    // Nothing near the seeds is jazz: what is fills in.
    let guest_spot = f
        .store
        .list_works(&noflex_storage::query::ListWorksQuery {
            kinds: vec![WorkKind::Track],
            recursive: true,
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap()
        .items
        .into_iter()
        .find(|w| w.title == "Guest Spot")
        .unwrap()
        .id;
    f.store
        .replace_provider_tags(
            noflex_core::TagTarget::Work(guest_spot),
            "provider:file",
            &[noflex_storage::domain::ProviderTag {
                namespace: "genre".into(),
                slug: "jazz".into(),
                display: "Jazz".into(),
                metadata: json!({}),
                assignment: json!({}),
            }],
            |_, _| None,
        )
        .await
        .unwrap();
    let (_, jazz) = station_titles(
        &f,
        json!({ "kind": "MIX", "seeds": [f.hit.to_string()], "value": "genre:jazz" }),
    )
    .await;
    assert_eq!(jazz, ["Guest Spot"]);
}

#[tokio::test]
async fn deep_cuts_dig_past_an_artist_s_most_played() {
    let f = fixture().await;
    listen(&f, f.hit).await;
    let (title, cuts) = station_titles(&f, json!({ "kind": "DEEP_CUTS" })).await;
    assert_eq!(title, "Deep cuts");
    // Band is who they play; Hit is Band's most played, and Guest Spot isn't Band's.
    assert_eq!(cuts, ["Closer", "Opener"]);
}

#[tokio::test]
async fn random_albums_play_whole_one_after_another() {
    let f = fixture().await;
    let queue = run(
        &f,
        r#"mutation { createPlayQueue(source: { radio: { kind: RANDOM_ALBUM } }) { id title } }"#,
        json!({}),
    )
    .await["createPlayQueue"]
        .clone();
    assert_eq!(queue["title"], json!("Random albums"));
    let refilled = run(
        &f,
        "mutation($id: ID!) { playQueuePosition(id: $id, itemId: 0, positionMs: 0) {
            items(offset: 0) { track { title } }
        } }",
        json!({ "id": queue["id"] }),
    )
    .await["playQueuePosition"]["items"]
        .clone();
    let titles: Vec<&str> = refilled
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["track"]["title"].as_str().unwrap())
        .collect();
    let album = ["Opener", "Hit", "Closer"];
    assert!(
        titles == [&album[..], &["Guest Spot"]].concat()
            || titles == [&["Guest Spot"], &album[..]].concat(),
        "each album whole, in order, and neither twice: {titles:?}"
    );
}

#[tokio::test]
async fn mixes_follow_what_the_listener_plays_and_a_guest_dj_chimes_in() {
    use noflex_storage::domain::PlaySession;

    let f = fixture().await;
    let hit = f.store.get_work(f.hit).await.unwrap().unwrap();
    let now = OffsetDateTime::now_utc();
    for _ in 0..3 {
        f.store
            .upsert_play_session(&PlaySession {
                id: noflex_core::PlaySessionId::new(),
                user_id: f.admin,
                work_id: f.hit,
                root_work_id: f.album,
                library_id: hit.library_id,
                started_at: now - time::Duration::days(2),
                last_seen_at: now - time::Duration::days(2),
                watched_ms: 200_000,
                position_ms: 200_000,
                playing: false,
                ended: true,
                device: None,
            })
            .await
            .expect("session");
    }
    let mixes = run(
        &f,
        "{ musicMixes { key title tracks radio { kind value } } }",
        json!({}),
    )
    .await["musicMixes"]
        .clone();
    let keys: Vec<_> = mixes
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["key"].as_str().unwrap())
        .collect();
    // One track played is no "On repeat", but it says what genre they like.
    assert_eq!(keys, ["genre-rock", "library"]);
    assert_eq!(
        mixes[0]["radio"],
        json!({ "kind": "GENRE", "value": "rock" })
    );

    let queue = run(
        &f,
        "mutation($a: ID!, $b: ID!) { createPlayQueue(source: { works: [$a, $b] }) { id } }",
        json!({ "a": f.opener.to_string(), "b": f.closer.to_string() }),
    )
    .await["createPlayQueue"]["id"]
        .clone();
    run(
        &f,
        "mutation($id: ID!) { playQueueSetDj(id: $id, dj: FRIENDLY) { dj } }",
        json!({ "id": queue }),
    )
    .await;
    let after = run(
        &f,
        "mutation($id: ID!) { playQueuePosition(id: $id, itemId: 0, positionMs: 1000) {
            items(offset: 0) { origin track { title } }
        } }",
        json!({ "id": queue }),
    )
    .await["playQueuePosition"]["items"]
        .clone();
    assert_eq!(
        after,
        json!([
            { "origin": "SOURCE", "track": { "title": "Opener" } },
            { "origin": "DJ", "track": { "title": "Hit" } },
            { "origin": "SOURCE", "track": { "title": "Closer" } },
        ]),
        "the DJ's rock pick goes in after the track playing"
    );
}

/// Records `vector` as what the sonic analysis heard of `track`.
async fn heard(store: &TursoStore, track: WorkId, vector: [f32; 3]) {
    let edition = store.editions_for_work(track).await.expect("editions")[0].id;
    let file = store
        .media_files_for_edition(edition)
        .await
        .expect("files")
        .remove(0);
    let recorded = store
        .record_music_sonic(&noflex_storage::music_sonic::SonicRecord {
            work: track,
            file: file.id,
            size_bytes: file.size_bytes,
            mtime: file.mtime,
            model: "sound".into(),
            vector: Some(vector.to_vec()),
            tags: vec![],
            tagged_with: String::new(),
            analysed_at: OffsetDateTime::now_utc(),
        })
        .await
        .expect("record");
    assert!(recorded);
}

#[tokio::test]
async fn similar_tracks_are_only_those_the_caller_may_see() {
    let store = Arc::new(TursoStore::open_temp().await.expect("store"));
    store.migrate().await.expect("migrate");
    let library = Library {
        id: LibraryId::new(),
        name: "Music".into(),
        kind: LibraryKind::Music,
        paths: vec!["/music".into()],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    let band = work(library.id, WorkKind::Artist, "Band", None);
    let album = work(library.id, WorkKind::Album, "Album", Some(band.id));
    for w in [&band, &album] {
        store.upsert_work(w).await.expect("work");
    }
    let mut tracks = Vec::new();
    for (n, title) in ["Seed", "Near", "Nearest"].into_iter().enumerate() {
        tracks.push(
            track(
                &store,
                library.id,
                album.id,
                (1, n as i32 + 1, title),
                vec![],
            )
            .await,
        );
    }
    heard(&store, tracks[0], [1.0, 0.0, 0.0]).await;
    heard(&store, tracks[1], [0.6, 0.8, 0.0]).await;
    heard(&store, tracks[2], [0.9, 0.0, 0.436]).await;
    // The nearest is rated for adults, which the viewer may not see.
    let adults = noflex_storage::domain::Tag {
        id: noflex_core::TagId::new(),
        namespace: "parental".into(),
        slug: "explicit".into(),
        display: "Explicit".into(),
        parent_id: None,
        metadata: json!({}).into(),
    };
    let clean = noflex_storage::domain::Tag {
        id: noflex_core::TagId::new(),
        slug: "clean".into(),
        display: "Clean".into(),
        ..adults.clone()
    };
    store.upsert_tag(&adults).await.expect("tag");
    store.upsert_tag(&clean).await.expect("tag");
    store
        .assign_tag(
            adults.id,
            noflex_core::TagTarget::Work(tracks[2]),
            1.0,
            "provider:file",
        )
        .await
        .expect("rating");
    let mut users = Vec::new();
    for (name, is_admin) in [("admin", true), ("viewer", false)] {
        let id = UserId::new();
        store
            .upsert_user(&User {
                id,
                username: name.into(),
                display_name: None,
                password_hash: String::new(),
                is_admin,
                role: if is_admin {
                    UserRole::Admin
                } else {
                    UserRole::User
                },
                created_at: OffsetDateTime::now_utc(),
                avatar_updated_at: None,
                has_pin: false,
                browses_people: false,
            })
            .await
            .expect("user");
        users.push(RequestUser {
            user_id: id,
            is_admin,
        });
    }
    store
        .grant_library_access(users[1].user_id, library.id)
        .await
        .expect("grant");
    store
        .set_user_restrictions(&noflex_storage::domain::UserRestrictions {
            user_id: users[1].user_id,
            allowed_parental_rating_ids: vec![clean.id],
            allow_unrated: true,
            max_stream_bitrate_bps: None,
            max_concurrent_transcodes: None,
        })
        .await
        .expect("restrictions");
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        jwt: Some(Arc::new(
            JwtConfig::dev(b"music-secret-32-bytes-for-tests!!").expect("jwt"),
        )),
        ..Default::default()
    });
    let similar = |user: RequestUser| {
        let schema = schema.clone();
        let seed = tracks[0];
        async move {
            let request = Request::new(
                "query($seed: ID!, $album: ID!) {
                    work(id: $seed) { similar { title } }
                    album: work(id: $album) { similar { title } }
                }",
            )
            .variables(async_graphql::Variables::from_json(
                json!({ "seed": seed.to_string(), "album": album.id.to_string() }),
            ))
            .data(user);
            let response = schema.execute(request).await;
            assert!(response.errors.is_empty(), "{:?}", response.errors);
            let data = response.data.into_json().expect("json");
            let titles = |value: &Value| -> Vec<String> {
                value
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|w| w["title"].as_str().unwrap().to_string())
                    .collect()
            };
            (
                titles(&data["work"]["similar"]),
                titles(&data["album"]["similar"]),
            )
        }
    };
    let (tracks_seen, albums_seen) = similar(users[0]).await;
    assert_eq!(
        tracks_seen,
        ["Nearest", "Near"],
        "nearest first, itself aside"
    );
    assert!(albums_seen.is_empty(), "no other album, and none heard yet");
    let (tracks_seen, _) = similar(users[1]).await;
    assert_eq!(tracks_seen, ["Near"]);
}

#[tokio::test]
async fn a_sonic_adventure_walks_between_two_sounds_and_radios_follow_the_sound() {
    let f = fixture().await;
    // Opener and Closer sit a quarter turn apart; Hit halfway between them,
    // the guest's track off to one side.
    heard(&f.store, f.opener, [1.0, 0.0, 0.0]).await;
    heard(&f.store, f.hit, [0.7, 0.7, 0.05]).await;
    heard(&f.store, f.closer, [0.0, 1.0, 0.0]).await;
    let guest_spot = f
        .store
        .list_works(&noflex_storage::query::ListWorksQuery {
            kinds: vec![WorkKind::Track],
            recursive: true,
            limit: 10,
            ..Default::default()
        })
        .await
        .unwrap()
        .items
        .into_iter()
        .find(|w| w.title == "Guest Spot")
        .unwrap();
    heard(&f.store, guest_spot.id, [0.0, 0.0, 1.0]).await;

    let journey = run(
        &f,
        "mutation($a: ID!, $b: ID!) {
            createPlayQueue(source: { adventure: { from: $a, to: $b, steps: 3 } }) {
                title items(offset: 0) { track { title } }
            }
        }",
        json!({ "a": f.opener.to_string(), "b": f.closer.to_string() }),
    )
    .await["createPlayQueue"]
        .clone();
    assert_eq!(journey["title"], json!("Opener to Closer"));
    assert_eq!(
        journey["items"],
        json!([
            { "track": { "title": "Opener" } },
            { "track": { "title": "Hit" } },
            { "track": { "title": "Closer" } },
        ])
    );

    // A track radio starts with its track, then what sounds like it.
    let radio = run(
        &f,
        "mutation($seed: ID!) {
            createPlayQueue(source: { radio: { kind: TRACK, seed: $seed } }) {
                items(offset: 0) { track { title } }
            }
        }",
        json!({ "seed": f.opener.to_string() }),
    )
    .await["createPlayQueue"]["items"]
        .clone();
    let titles: Vec<_> = radio
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["track"]["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles[0], "Opener");
    assert!(titles.contains(&"Hit"), "{titles:?}");
    assert_eq!(
        titles.iter().filter(|t| **t == "Opener").count(),
        1,
        "the seed plays once"
    );
}

fn progress(state: &str, position: i64) -> String {
    format!(
        r#"mutation($t: ID!) {{ reportProgress(target: {{ kind: WORK, id: $t }},
            positionMs: {position}, state: {state}) {{ playCount played }} }}"#
    )
}

/// One listen of `track` from the start to its end.
async fn listen(f: &Fixture, track: WorkId) -> Value {
    let t = json!({ "t": track.to_string() });
    run(f, &progress("PLAYING", 1_000), t.clone()).await;
    run(f, &progress("PLAYING", 195_000), t.clone()).await;
    run(f, &progress("STOPPED", 200_000), t).await
}

#[tokio::test]
async fn every_listen_to_the_end_counts_as_a_play() {
    let f = fixture().await;
    let first = listen(&f, f.opener).await;
    assert_eq!(
        first["reportProgress"],
        json!({ "playCount": 1, "played": true })
    );
    // Reports within one listen don't count it twice.
    let same = run(
        &f,
        &progress("PLAYING", 199_000),
        json!({ "t": f.opener.to_string() }),
    )
    .await;
    assert_eq!(same["reportProgress"]["playCount"], json!(1));
    // The next listen, started after the first finished, counts again.
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    let second = listen(&f, f.opener).await;
    assert_eq!(
        second["reportProgress"],
        json!({ "playCount": 2, "played": true })
    );
}

#[tokio::test]
async fn listening_stats_are_the_listener_s_own() {
    let f = fixture().await;
    listen(&f, f.opener).await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    listen(&f, f.opener).await;
    listen(&f, f.hit).await;
    const STATS: &str = "{ myListeningStats(period: LAST_7_DAYS, top: 5) {
        listens listenedMs
        topTracks { work { title } listens }
        topArtists { work { title } listens }
        topAlbums { work { title } listens }
        topGenres { tag { slug } listens }
        days { listens }
    } }";
    let stats = run(&f, STATS, json!({})).await["myListeningStats"].clone();
    assert_eq!(stats["listens"], json!(3));
    assert!(stats["listenedMs"].as_i64().unwrap() >= 3 * 195_000);
    assert_eq!(
        stats["topTracks"],
        json!([
            { "work": { "title": "Opener" }, "listens": 2 },
            { "work": { "title": "Hit" }, "listens": 1 },
        ])
    );
    assert_eq!(
        stats["topArtists"],
        json!([{ "work": { "title": "Band" }, "listens": 3 }])
    );
    assert_eq!(
        stats["topAlbums"],
        json!([{ "work": { "title": "Album" }, "listens": 3 }])
    );
    assert_eq!(
        stats["topGenres"],
        json!([{ "tag": { "slug": "rock" }, "listens": 3 }])
    );
    let days = stats["days"].as_array().unwrap();
    assert_eq!(days.len(), 7, "today and the six days before");
    assert_eq!(days[6]["listens"], json!(3));

    // Someone else's listening is theirs.
    let other = UserId::new();
    f.store
        .upsert_user(&User {
            id: other,
            username: "other".into(),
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
    let theirs = f.schema.execute(request(&f, other, STATS, json!({}))).await;
    assert!(theirs.errors.is_empty(), "{:?}", theirs.errors);
    assert_eq!(
        theirs.data.into_json().unwrap()["myListeningStats"]["listens"],
        json!(0)
    );
}

/// Remembers which files `MediaFile.waveform` asked to have read.
#[derive(Default)]
struct Asked(std::sync::Mutex<Vec<MediaFileId>>);

impl noflex_storage::waveform::WaveformRequests for Asked {
    fn want(&self, file: &MediaFile) {
        self.0.lock().unwrap().push(file.id);
    }
}

#[tokio::test]
async fn a_track_s_waveform_is_asked_for_until_it_s_read() {
    let f = fixture().await;
    let asked = Arc::new(Asked::default());
    let edition = f.store.editions_for_work(f.hit).await.unwrap()[0].id;
    let read = |user: UserId| {
        let request = request(
            &f,
            user,
            "query($edition: ID!) {
                mediaFiles(editionId: $edition) { id waveform { peaks rms durationMs } }
            }",
            json!({ "edition": edition.to_string() }),
        )
        .data(asked.clone() as Arc<dyn noflex_storage::waveform::WaveformRequests>);
        let schema = f.schema.clone();
        async move {
            let response = schema.execute(request).await;
            assert!(response.errors.is_empty(), "{:?}", response.errors);
            response.data.into_json().expect("json")["mediaFiles"][0].clone()
        }
    };
    let unread = read(f.admin).await;
    assert_eq!(unread["waveform"], Value::Null, "null until it's read");
    let file = f.store.media_files_for_edition(edition).await.unwrap()[0].id;
    assert_eq!(unread["id"], file.to_string());
    assert_eq!(
        *asked.0.lock().unwrap(),
        [file],
        "and asking starts the read"
    );

    let stored = f.store.media_file_by_id(file).await.unwrap().unwrap();
    let waveform = noflex_storage::waveform::Waveform {
        peaks: vec![255; noflex_storage::waveform::WAVEFORM_BINS],
        rms: vec![90; noflex_storage::waveform::WAVEFORM_BINS],
        duration_ms: 200_000,
    };
    assert!(
        f.store
            .keep_media_waveform(&noflex_storage::waveform::MediaWaveform {
                file,
                size_bytes: stored.size_bytes,
                mtime: stored.mtime,
                value: Some(waveform),
                measured_at: OffsetDateTime::now_utc(),
            })
            .await
            .unwrap()
    );
    let ready = read(f.admin).await;
    assert_eq!(ready["waveform"]["peaks"].as_array().unwrap().len(), 200);
    assert_eq!(ready["waveform"]["rms"][0], 90);
    assert_eq!(ready["waveform"]["durationMs"], 200_000);
    assert_eq!(
        asked.0.lock().unwrap().len(),
        1,
        "a read waveform asks nothing"
    );

    // Someone who can't see the track gets nothing, and starts nothing.
    let stranger = UserId::new();
    f.store
        .upsert_user(&User {
            id: stranger,
            username: "stranger".into(),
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
    let response = f
        .schema
        .execute(
            request(
                &f,
                stranger,
                "query($edition: ID!) { mediaFiles(editionId: $edition) { waveform { peaks } } }",
                json!({ "edition": edition.to_string() }),
            )
            .data(asked.clone() as Arc<dyn noflex_storage::waveform::WaveformRequests>),
        )
        .await;
    let shown = response.data.into_json().unwrap().to_string();
    assert!(!shown.contains("peaks\":["), "{shown}");
    let mut changed = stored.clone();
    changed.size_bytes += 1;
    f.store.upsert_media_file(&changed).await.unwrap();
    assert_eq!(asked.0.lock().unwrap().len(), 1);
    // A changed file's waveform is read again.
    assert_eq!(read(f.admin).await["waveform"], Value::Null);
    assert_eq!(*asked.0.lock().unwrap(), [file, file]);
}

#[tokio::test]
async fn a_hidden_track_is_never_picked_but_plays_when_chosen() {
    let f = fixture().await;
    let hidden = run(
        &f,
        "mutation($hit: ID!) { setTrackHidden(id: $hit, hidden: true) { hidden favorite } }",
        json!({ "hit": f.hit.to_string() }),
    )
    .await;
    assert_eq!(
        hidden["setTrackHidden"],
        json!({ "hidden": true, "favorite": false })
    );
    let listed = run(&f, "{ hiddenTracks { id userData { hidden } } }", json!({})).await;
    assert_eq!(
        listed["hiddenTracks"],
        json!([{ "id": f.hit.to_string(), "userData": { "hidden": true } }])
    );

    // A play-through of its album keeps it, marked for players to pass
    // over unless it's the one playing or the listener picks it.
    let album = run(
        &f,
        "mutation($album: ID!) {
            createPlayQueue(source: { album: $album }) { items(offset: 0) { hidden track { id } } }
        }",
        json!({ "album": f.album.to_string() }),
    )
    .await["createPlayQueue"]["items"]
        .clone();
    let marked = |items: &Value| -> Vec<(String, bool)> {
        items
            .as_array()
            .unwrap()
            .iter()
            .map(|i| {
                (
                    i["track"]["id"].as_str().unwrap().to_string(),
                    i["hidden"].as_bool().unwrap(),
                )
            })
            .collect()
    };
    assert_eq!(
        marked(&album),
        vec![
            (f.opener.to_string(), false),
            (f.hit.to_string(), true),
            (f.closer.to_string(), false),
        ]
    );

    // A station never picks it.
    let (_, titles) = station_titles(&f, json!({ "kind": "GENRE", "value": "rock" })).await;
    assert_eq!(titles, ["Closer", "Opener"]);

    // Played again, it's no longer marked, and stations have it back.
    run(
        &f,
        "mutation($hit: ID!) { setTrackHidden(id: $hit, hidden: false) { hidden } }",
        json!({ "hit": f.hit.to_string() }),
    )
    .await;
    let (_, titles) = station_titles(&f, json!({ "kind": "GENRE", "value": "rock" })).await;
    assert_eq!(titles, ["Closer", "Hit", "Opener"]);
    let listed = run(&f, "{ hiddenTracks { id } }", json!({})).await;
    assert_eq!(listed["hiddenTracks"], json!([]));

    // Only tracks can be hidden.
    let code = fails(
        &f,
        f.admin,
        "mutation($album: ID!) { setTrackHidden(id: $album, hidden: true) { hidden } }",
        json!({ "album": f.album.to_string() }),
    )
    .await;
    assert_eq!(code, "track not found");
}

#[tokio::test]
async fn lyrics_found_online_show_with_their_credit() {
    let f = fixture().await;
    let ask = |track: WorkId| {
        let f = &f;
        async move {
            run(
                f,
                "query($id: ID!) { trackLyrics(id: $id) {
                    synced source lines { startMs text } credit { name url }
                } }",
                json!({ "id": track.to_string() }),
            )
            .await["trackLyrics"]
                .clone()
        }
    };
    assert_eq!(
        ask(f.hit).await,
        Value::Null,
        "no files' lyrics, nobody to ask"
    );

    let now = OffsetDateTime::now_utc();
    f.store
        .record_online_lyrics(&noflex_storage::music::OnlineLyrics {
            work_id: f.hit,
            provider: Some("lyrics-provider".into()),
            text: Some("[00:01.00] First\n[00:02.50] Second".into()),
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
        })
        .await
        .expect("kept");
    assert_eq!(
        ask(f.hit).await,
        json!({
            "synced": true,
            "source": "ONLINE",
            "lines": [{ "startMs": 1000, "text": "First" }, { "startMs": 2500, "text": "Second" }],
            "credit": { "name": "Lyrics Provider", "url": "https://lyrics.example" },
        })
    );
    let track = run(
        &f,
        "query($id: ID!) { work(id: $id) { musicTrack { hasLyrics } } }",
        json!({ "id": f.hit.to_string() }),
    )
    .await;
    assert_eq!(track["work"]["musicTrack"]["hasLyrics"], json!(true));
}
