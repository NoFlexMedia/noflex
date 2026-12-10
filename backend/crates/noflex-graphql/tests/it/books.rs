// SPDX-License-Identifier: AGPL-3.0-only
//
// A book's editions, chapters, files and other formats, as clients read
// them.

use std::sync::Arc;

use async_graphql::Request;
use futures::StreamExt;
use noflex_auth::JwtConfig;
use noflex_core::{
    DomainEventBus, EditionId, ExternalId, LibraryId, MediaFileId, MetadataStatus, SessionId,
    TagTarget, UserId, UserRole, WorkId, WorkKind,
};
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_storage::{
    ImageTarget, MediaUrlSigner, RequestUser, Storage,
    domain::{
        Chapter, ChaptersSource, Edition, EditionBook, Library, LibraryKind, MediaFile,
        ProviderTag, User, Work,
    },
};
use noflex_storage_turso::TursoStore;
use serde_json::{Value, json};
use time::OffsetDateTime;

/// Signs only what these tests ask for: a file's token is its id.
struct FileSigner;

impl MediaUrlSigner for FileSigner {
    fn sign_trickplay_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        _: EditionId,
    ) -> Result<String, String> {
        Err("unused".into())
    }
    fn sign_image_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        _: ImageTarget,
    ) -> Result<String, String> {
        Err("unused".into())
    }
    fn sign_avatar_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        _: UserId,
    ) -> Result<String, String> {
        Err("unused".into())
    }
    fn sign_playlist_cover_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        _: noflex_core::PlaylistId,
    ) -> Result<String, String> {
        Err("unused".into())
    }
    fn sign_artwork_candidate_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        _: &str,
    ) -> Result<String, String> {
        Err("unused".into())
    }
    fn sign_photo_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        _: WorkId,
    ) -> Result<String, String> {
        Err("unused".into())
    }
    fn sign_file_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        media: MediaFileId,
    ) -> Result<String, String> {
        Ok(format!("for {media}"))
    }
    fn sign_photo_upload_token(
        &self,
        _: UserId,
        _: Option<SessionId>,
        _: MediaFileId,
    ) -> Result<String, String> {
        Err("unused".into())
    }
}

struct Fixture {
    schema: NoflexSchema,
    store: Arc<TursoStore>,
    admin: UserId,
    audiobook: Work,
    ebook: Work,
    edition: EditionId,
    part: MediaFileId,
    film_file: MediaFileId,
}

fn work(library: LibraryId, kind: WorkKind, title: &str, ids: &[(&str, &str)]) -> Work {
    let now = OffsetDateTime::now_utc();
    Work {
        id: WorkId::new(),
        kind,
        parent_id: None,
        library_id: library,
        title: title.into(),
        sort_title: title.to_lowercase(),
        year: None,
        release_date: None,
        overview: None,
        external_ids: ids
            .iter()
            .map(|(namespace, value)| ExternalId::new(*namespace, *value))
            .collect(),
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: MetadataStatus::Confirmed,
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

async fn library(store: &TursoStore, kind: LibraryKind) -> LibraryId {
    let library = Library {
        id: LibraryId::new(),
        name: format!("{kind:?}"),
        kind,
        paths: vec![format!("/media/{kind:?}")],
        ..Default::default()
    };
    store.upsert_library(&library).await.expect("library");
    library.id
}

async fn file(
    store: &TursoStore,
    work: &Work,
    path: &str,
    part_index: u32,
) -> (EditionId, MediaFileId) {
    let edition = Edition {
        id: EditionId::new(),
        work_id: work.id,
        name: "Default".into(),
        runtime_ms: Some(3_600_000),
        chapters: vec![Chapter {
            position_ms: 0,
            title: Some("Chapter 1".into()),
        }],
        chapters_source: ChaptersSource::File,
    };
    let edition = store.upsert_edition(&edition).await.expect("edition");
    let media = MediaFile {
        id: MediaFileId::new(),
        edition_id: edition,
        path: path.into(),
        part_index,
        size_bytes: 5,
        mtime: OffsetDateTime::now_utc(),
        container: path.rsplit('.').next().map(str::to_string),
        probe: json!({}).into(),
        subtitle_tracks: vec![],
    };
    store.upsert_media_file(&media).await.expect("media");
    (edition, media.id)
}

async fn credit_author(store: &TursoStore, work: &Work, name: &str) {
    store
        .replace_provider_tags(
            TagTarget::Work(work.id),
            "provider:test",
            &[ProviderTag {
                namespace: "person".into(),
                slug: noflex_core::slugify(name),
                display: name.into(),
                metadata: json!({}),
                assignment: json!({ "order": 0, "credits": [{ "role": "Author" }] }),
            }],
            |_, _| None,
        )
        .await
        .expect("credit");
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
    let audio = library(&store, LibraryKind::Audiobooks).await;
    let books = library(&store, LibraryKind::Books).await;
    let films = library(&store, LibraryKind::Movies).await;

    let audiobook = work(
        audio,
        WorkKind::AudioBook,
        "The Hobbit",
        &[("open-library", "works/OL27482W")],
    );
    let by_title = work(
        books,
        WorkKind::Book,
        "The Hobbit: or There and Back Again",
        &[],
    );
    let by_id = work(
        books,
        WorkKind::Book,
        "Hobbit, Der",
        &[("open-library", "works/OL27482W")],
    );
    let other_book = work(books, WorkKind::Book, "The Silmarillion", &[]);
    let film = work(
        films,
        WorkKind::Movie,
        "The Hobbit",
        &[("open-library", "works/OL27482W")],
    );
    for w in [&audiobook, &by_title, &by_id, &other_book, &film] {
        store.upsert_work(w).await.expect("work");
    }
    for w in [&audiobook, &by_title, &other_book] {
        credit_author(&store, w, "J. R. R. Tolkien").await;
    }
    store
        .replace_provider_tags(
            TagTarget::Work(audiobook.id),
            "provider:test",
            &[ProviderTag {
                namespace: "series".into(),
                slug: "middle-earth".into(),
                display: "Middle-earth".into(),
                metadata: json!({}),
                assignment: json!({ "position": "1" }),
            }],
            |_, _| None,
        )
        .await
        .expect("series");
    let (edition, part) = file(&store, &audiobook, "/media/Audiobooks/hobbit/01.mp3", 0).await;
    store
        .set_edition_book(
            edition,
            &EditionBook {
                publisher: Some("Recorded Books".into()),
                abridged: Some(false),
                format: Some("mp3".into()),
                ..Default::default()
            },
        )
        .await
        .expect("book");
    let (_, film_file) = file(&store, &film, "/media/Movies/hobbit.mkv", 0).await;
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        jwt: Some(Arc::new(
            JwtConfig::dev(b"books-secret-32-bytes-for-tests!!").expect("jwt"),
        )),
        media_url_signer: Some(Arc::new(FileSigner)),
        event_bus: Some(DomainEventBus::default()),
        ..Default::default()
    });
    Fixture {
        schema,
        store,
        admin,
        audiobook,
        ebook: by_title,
        edition,
        part,
        film_file,
    }
}

async fn run(f: &Fixture, admin: bool, query: &str, variables: Value) -> Result<Value, String> {
    let user = RequestUser {
        user_id: if admin { f.admin } else { UserId::new() },
        is_admin: admin,
    };
    let request = Request::new(query)
        .variables(async_graphql::Variables::from_json(variables))
        .data(user);
    let response = f.schema.execute(request).await;
    match response.errors.first() {
        Some(error) => Err(error.message.clone()),
        None => Ok(response.data.into_json().expect("json")),
    }
}

#[tokio::test]
async fn a_book_shows_its_edition_its_files_and_its_other_formats() {
    let f = fixture().await;
    let query = "query($w: ID!, $e: ID!) {
        work(id: $w) {
            otherFormats { title kind }
            bookSeries { position series { display works { edges { node { title } } } } }
        }
        editions(workId: $w) { chaptersSource book { publisher abridged dramatized format } }
        mediaFiles(editionId: $e) { id fileUrl }
    }";
    let data = run(
        &f,
        true,
        query,
        json!({ "w": f.audiobook.id.to_string(), "e": f.edition.to_string() }),
    )
    .await
    .expect("read");
    let mut others: Vec<String> = data["work"]["otherFormats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| format!("{} {}", w["kind"], w["title"]))
        .collect();
    others.sort();
    assert_eq!(
        others,
        [
            r#""BOOK" "Hobbit, Der""#,
            r#""BOOK" "The Hobbit: or There and Back Again""#
        ],
        "by a shared work id or the author's same title; never a film or another title"
    );
    assert_eq!(
        data["work"]["bookSeries"],
        json!([{
            "position": "1",
            "series": {
                "display": "Middle-earth",
                "works": { "edges": [{ "node": { "title": "The Hobbit" } }] }
            }
        }])
    );
    assert_eq!(
        data["editions"],
        json!([{
            "chaptersSource": "FILE",
            "book": { "publisher": "Recorded Books", "abridged": false, "dramatized": false, "format": "mp3" }
        }])
    );
    assert_eq!(
        data["mediaFiles"][0]["fileUrl"],
        json!(format!("/stream/{}/file?token=for%20{}", f.part, f.part))
    );

    // A film's file goes out only through playback.
    let film = f
        .store
        .media_file_by_id(f.film_file)
        .await
        .unwrap()
        .unwrap();
    let data = run(
        &f,
        true,
        "query($e: ID!) { mediaFiles(editionId: $e) { fileUrl } }",
        json!({ "e": film.edition_id.to_string() }),
    )
    .await
    .expect("film");
    assert_eq!(data["mediaFiles"][0]["fileUrl"], Value::Null);
}

const SET: &str = "mutation($e: ID!, $c: [ChapterInput!]!) { setEditionChapters(editionId: $e, chapters: $c) \
    { chaptersSource chapters { positionMs title } } }";

#[tokio::test]
async fn chapters_set_by_hand_stay_until_handed_back() {
    let f = fixture().await;
    let e = f.edition.to_string();
    let chapters = json!([
        { "positionMs": 0, "title": " Prologue " },
        { "positionMs": 90_000, "title": "An Unexpected Party" },
    ]);
    let data = run(&f, true, SET, json!({ "e": e, "c": chapters }))
        .await
        .expect("set");
    assert_eq!(
        data["setEditionChapters"],
        json!({
            "chaptersSource": "MANUAL",
            "chapters": [
                { "positionMs": 0, "title": "Prologue" },
                { "positionMs": 90_000, "title": "An Unexpected Party" },
            ]
        })
    );
    assert!(
        !f.store
            .set_edition_chapters(
                f.edition,
                &[],
                ChaptersSource::Provider,
                &[ChaptersSource::File, ChaptersSource::Provider],
            )
            .await
            .unwrap(),
        "a provider can't replace them"
    );

    for (chapters, error) in [
        (
            json!([{ "positionMs": 5_000 }, { "positionMs": 5_000 }]),
            "in order",
        ),
        (json!([{ "positionMs": -1 }]), "in order"),
        (json!([{ "positionMs": 3_600_000 }]), "past the end"),
    ] {
        let refused = run(&f, true, SET, json!({ "e": e, "c": chapters })).await;
        assert!(
            refused.as_ref().is_err_and(|m| m.contains(error)),
            "{refused:?}"
        );
    }
    assert!(
        run(&f, false, SET, json!({ "e": e, "c": [] }))
            .await
            .is_err(),
        "viewers can't"
    );

    let data = run(&f, true, SET, json!({ "e": e, "c": [] }))
        .await
        .expect("hand back");
    assert_eq!(
        data["setEditionChapters"],
        json!({ "chaptersSource": "FILE", "chapters": [] })
    );
}

/// The chapters in the next frame `stream` pushes.
async fn chapters_frame<S>(stream: &mut S) -> Value
where
    S: futures::Stream<Item = async_graphql::Response> + Unpin,
{
    let response = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
        .await
        .expect("in time")
        .expect("a frame");
    assert!(response.errors.is_empty(), "{:?}", response.errors);
    response.data.into_json().expect("json")["editionChapters"].clone()
}

#[tokio::test]
async fn a_player_follows_an_editions_chapters_as_they_change() {
    let f = fixture().await;
    let as_user = |admin: bool| RequestUser {
        user_id: if admin { f.admin } else { UserId::new() },
        is_admin: admin,
    };
    let query = format!(
        r#"subscription {{ editionChapters(editionId: "{}") {{ positionMs title }} }}"#,
        f.edition
    );
    let mut stream = f
        .schema
        .execute_stream(Request::new(&query).data(as_user(true)));
    let before = chapters_frame(&mut stream).await;

    let chapters = json!([{ "positionMs": 0, "title": "Prologue" }, { "positionMs": 60_000 }]);
    run(
        &f,
        true,
        SET,
        json!({ "e": f.edition.to_string(), "c": chapters }),
    )
    .await
    .expect("set");
    let after = chapters_frame(&mut stream).await;
    assert_ne!(after, before);
    assert_eq!(
        after,
        json!([{ "positionMs": 0, "title": "Prologue" }, { "positionMs": 60_000, "title": null }])
    );

    let refused = f
        .schema
        .execute_stream(Request::new(&query).data(as_user(false)))
        .next()
        .await
        .expect("a frame");
    assert!(
        !refused.errors.is_empty(),
        "someone without the library can't follow it"
    );
}

const READ: &str = "mutation($w: ID!, $l: String!, $p: Float!) { reportReadingProgress(\
    target: { kind: WORK, id: $w }, locator: $l, progress: $p) { played bookLocator bookProgress } }";

#[tokio::test]
async fn a_readers_place_is_kept_until_the_book_is_finished_or_started_over() {
    let f = fixture().await;
    let w = f.ebook.id.to_string();
    let cfi = "epubcfi(/6/8!/4/2/16)";
    let data = run(&f, true, READ, json!({ "w": w, "l": cfi, "p": 0.25 }))
        .await
        .expect("read");
    assert_eq!(
        data["reportReadingProgress"],
        json!({ "played": false, "bookLocator": cfi, "bookProgress": 0.25 })
    );
    let data = run(&f, true, "{ continueWatching { nodes { id } } }", json!({}))
        .await
        .expect("continue");
    assert_eq!(
        data["continueWatching"]["nodes"],
        json!([{ "id": w }]),
        "a book being read is carried on with"
    );

    for (locator, progress, error) in [
        ("p:3", 1.5, "from 0 to 1"),
        ("p:3", -0.1, "from 0 to 1"),
        ("", 0.5, "1 to 1024 bytes"),
    ] {
        let refused = run(
            &f,
            true,
            READ,
            json!({ "w": w, "l": locator, "p": progress }),
        )
        .await;
        assert!(
            refused.as_ref().is_err_and(|m| m.contains(error)),
            "{refused:?}"
        );
    }
    let long = "x".repeat(1025);
    assert!(
        run(&f, true, READ, json!({ "w": w, "l": long, "p": 0.5 }))
            .await
            .is_err_and(|m| m.contains("1 to 1024 bytes"))
    );

    let data = run(
        &f,
        true,
        READ,
        json!({ "w": w, "l": "epubcfi(/6/40!/4/2)", "p": 1.0 }),
    )
    .await
    .expect("finish");
    assert_eq!(
        data["reportReadingProgress"]["played"], true,
        "the last page finishes it"
    );

    let data = run(
        &f,
        true,
        "mutation($w: ID!) { markUnplayed(target: { kind: WORK, id: $w }) { played bookLocator bookProgress } }",
        json!({ "w": w }),
    )
    .await
    .expect("start over");
    assert_eq!(
        data["markUnplayed"],
        json!({ "played": false, "bookLocator": null, "bookProgress": null })
    );
}

const SPEED: &str = "mutation($w: ID!, $s: Float) { setPlaybackSpeed(\
    target: { kind: WORK, id: $w }, speed: $s) { playbackSpeed positionMs } }";

#[tokio::test]
async fn a_books_speed_follows_the_listener_until_handed_back_to_their_default() {
    let f = fixture().await;
    let w = f.audiobook.id.to_string();
    let data = run(&f, true, SPEED, json!({ "w": w, "s": 1.33 }))
        .await
        .expect("speed");
    assert_eq!(
        data["setPlaybackSpeed"],
        json!({ "playbackSpeed": 1.35, "positionMs": null }),
        "kept on the players' 0.05 grid, and not taken as progress"
    );
    for refused in [0.25, 4.5] {
        assert!(
            run(&f, true, SPEED, json!({ "w": w, "s": refused }))
                .await
                .is_err_and(|m| m.contains("from 0.5 to 4")),
        );
    }
    let data = run(
        &f,
        true,
        "query($w: ID!) { work(id: $w) { userData { playbackSpeed } } }",
        json!({ "w": w }),
    )
    .await
    .expect("read");
    assert_eq!(data["work"]["userData"]["playbackSpeed"], 1.35);

    let data = run(&f, true, SPEED, json!({ "w": w, "s": null }))
        .await
        .expect("clear");
    assert_eq!(data["setPlaybackSpeed"]["playbackSpeed"], json!(null));
}

#[tokio::test]
async fn a_shelf_lists_its_authors_and_series_and_orders_its_books_by_them() {
    let f = fixture().await;
    let shelf = "query($by: BookGrouping!) {
        bookGroups(by: $by, category: BOOKS, samples: 1, first: 10) {
            edges { node { id sortName workCount tag { display } works { title } } }
            pageInfo { hasNextPage }
        }
        works(category: BOOKS, sort: AUTHOR_ASC, first: 10) { edges { node { title } } }
    }";
    let data = run(&f, true, shelf, json!({ "by": "AUTHOR" }))
        .await
        .expect("authors");
    let edges = data["bookGroups"]["edges"].as_array().expect("edges");
    assert_eq!(
        edges.len(),
        1,
        "only books in the category count; the audiobook is in another"
    );
    let tolkien = &edges[0]["node"];
    assert_eq!(tolkien["sortName"], "Tolkien, J. R. R.");
    assert_eq!(tolkien["workCount"], 2);
    assert_eq!(tolkien["tag"]["display"], "J. R. R. Tolkien");
    assert_eq!(
        tolkien["works"],
        json!([{ "title": "The Hobbit: or There and Back Again" }])
    );
    assert_eq!(data["bookGroups"]["pageInfo"]["hasNextPage"], false);
    assert_eq!(
        data["works"]["edges"],
        json!([
            { "node": { "title": "The Hobbit: or There and Back Again" } },
            { "node": { "title": "The Silmarillion" } },
            { "node": { "title": "Hobbit, Der" } },
        ]),
        "by author, then the unattributed"
    );

    let data = run(
        &f,
        true,
        "{ bookGroups(by: SERIES, category: AUDIOBOOKS) { edges { node { sortName workCount works { title } } } } }",
        json!({}),
    )
    .await
    .expect("series");
    assert_eq!(
        data["bookGroups"]["edges"],
        json!([{ "node": { "sortName": "Middle-earth", "workCount": 1, "works": [{ "title": "The Hobbit" }] } }])
    );

    let stranger = run(&f, false, shelf, json!({ "by": "AUTHOR" }))
        .await
        .expect("stranger");
    assert_eq!(stranger["bookGroups"]["edges"], json!([]));
}
