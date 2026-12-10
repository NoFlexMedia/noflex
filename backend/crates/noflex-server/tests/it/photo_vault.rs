// SPDX-License-Identifier: AGPL-3.0-only

//! The Locked Folder, Takeout imports, zip downloads and account erasure,
//! end to end through GraphQL and the byte routes on one store.

use std::{io::Read as _, path::Path, sync::Arc};

use async_graphql::Request as GraphqlRequest;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use noflex_auth::{JwtConfig, issue_jwt};
use noflex_core::{LibraryId, SessionId, UserId, UserRole, WorkId};
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_plugin_host::{BackgroundTaskHandle, BackgroundTaskKind};
use noflex_server::{
    erasure::PurgeWorker,
    photos::{Ingest, PhotoKeys, PhotoRouteState, PhotoVault, routes},
};
use noflex_storage::{
    CallerSession, Library, LibraryKind, PhotoFidelity, PhotoLibrary, RequestUser, Storage,
    domain::{Session, User},
};
use noflex_storage_turso::TursoStore;
use serde_json::Value;
use time::OffsetDateTime;
use tower::ServiceExt;

const JWT_SECRET: &[u8] = b"photo-vault-acceptance-tests-key-32b";

fn jwt() -> Arc<JwtConfig> {
    Arc::new(JwtConfig::dev(JWT_SECRET).expect("JWT config"))
}

fn user(name: &str, admin: bool) -> User {
    User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: admin,
        role: if admin {
            UserRole::Admin
        } else {
            UserRole::User
        },
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    }
}

/// A signed-in session of `user`.
#[derive(Clone, Copy)]
struct Seat {
    user: UserId,
    admin: bool,
    session: SessionId,
}

struct Fixture {
    dir: tempfile::TempDir,
    store: Arc<dyn Storage>,
    app: Router,
    schema: NoflexSchema,
    vault: Arc<PhotoVault>,
    ingest: Arc<Ingest>,
    owner: Seat,
    /// The owner again, in another session.
    elsewhere: Seat,
    admin: Seat,
    library: LibraryId,
}

async fn seat(store: &Arc<dyn Storage>, user: &User) -> Seat {
    let now = OffsetDateTime::now_utc();
    let session = SessionId::new();
    store
        .create_session(&Session {
            id: session,
            user_id: user.id,
            client: None,
            device: None,
            device_id: None,
            app_version: None,
            remote_addr: None,
            created_at: now,
            last_seen_at: now,
            expires_at: now + time::Duration::days(1),
            refresh_token_hash: None,
            locked_at: None,
        })
        .await
        .expect("session");
    Seat {
        user: user.id,
        admin: user.is_admin,
        session,
    }
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let store: Arc<dyn Storage> = Arc::new(store);
    let (owner, admin) = (user("owner", false), user("admin", true));
    for user in [&owner, &admin] {
        store.upsert_user(user).await.expect("user");
    }
    let library = Library {
        id: LibraryId::new(),
        name: "Camera Roll".into(),
        kind: LibraryKind::Photos,
        paths: Vec::new(),
        ..Default::default()
    };
    store
        .create_photo_library(
            &library,
            &PhotoLibrary {
                library_id: library.id,
                owner_id: owner.id,
                default_fidelity: PhotoFidelity::Optimized,
                original_grace_days: None,
                pregenerate_previews: true,
                encrypted: true,
                created_at: OffsetDateTime::now_utc(),
                saver_format: noflex_storage::PhotoImageFormat::Avif,
                // A megapixel, so `big_jpeg` is copied however compact.
                saver_max_megapixels: Some(1),
                video_encoding: None,
                video_effort: Default::default(),
            },
        )
        .await
        .expect("library");
    let keys = Arc::new(
        PhotoKeys::open(dir.path(), store.clone())
            .await
            .expect("keys"),
    );
    let ingest = Arc::new(Ingest::new(store.clone(), keys, dir.path().join("photos")));
    let jwt = jwt();
    let vault = PhotoVault::new(
        store.clone(),
        jwt.clone(),
        ingest.clone(),
        BackgroundTaskHandle::unlisted(BackgroundTaskKind::PhotoImports),
    );
    let app = routes(PhotoRouteState::new(
        store.clone(),
        jwt.clone(),
        ingest.clone(),
    ))
    .merge(vault.routes());
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        jwt: Some(jwt),
        photo_vault: Some(vault.clone()),
        ..SchemaContext::default()
    });
    Fixture {
        owner: seat(&store, &owner).await,
        elsewhere: seat(&store, &owner).await,
        admin: seat(&store, &admin).await,
        dir,
        store,
        app,
        schema,
        vault,
        ingest,
        library: library.id,
    }
}

impl Fixture {
    async fn query(&self, who: Seat, query: &str) -> async_graphql::Response {
        let request = GraphqlRequest::new(query)
            .data(noflex_auth::Principal {
                user_id: who.user,
                is_admin: who.admin,
                session_id: Some(who.session),
            })
            .data(RequestUser {
                user_id: who.user,
                is_admin: who.admin,
            })
            .data(CallerSession(who.session));
        self.schema.execute(request).await
    }

    async fn data(&self, who: Seat, query: &str) -> Value {
        let response = self.query(who, query).await;
        assert!(response.errors.is_empty(), "{query}: {:?}", response.errors);
        response.data.into_json().expect("json")
    }

    async fn code(&self, who: Seat, query: &str) -> String {
        let response = self.query(who, query).await;
        let error = response
            .errors
            .first()
            .unwrap_or_else(|| panic!("{query} succeeded"));
        error
            .extensions
            .as_ref()
            .and_then(|e| e.get("code"))
            .map(|code| code.to_string().trim_matches('"').to_string())
            .unwrap_or_else(|| error.message.clone())
    }

    async fn send(
        &self,
        who: Seat,
        method: &str,
        uri: &str,
        body: Vec<u8>,
    ) -> axum::response::Response {
        let token = issue_jwt(&jwt(), who.user, who.admin, who.session).expect("jwt");
        self.app
            .clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(uri)
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::from(body))
                    .expect("request"),
            )
            .await
            .expect("response")
    }

    async fn get(&self, who: Seat, uri: &str) -> (StatusCode, Vec<u8>) {
        let response = self.send(who, "GET", uri, Vec::new()).await;
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, body.to_vec())
    }

    /// Upload `bytes` as `name` the way a client does, returning the work.
    async fn upload(&self, name: &str, bytes: &[u8], locked: bool) -> WorkId {
        use sha2::Digest as _;
        let data = self
            .data(
                self.owner,
                &format!(
                    r#"mutation {{ beginPhotoUpload(input: {{ fileName: "{name}", sizeBytes: {},
                        sha256: "{}", locked: {locked} }}) {{ status url }} }}"#,
                    bytes.len(),
                    hex::encode(sha2::Sha256::digest(bytes)),
                ),
            )
            .await;
        let url = data["beginPhotoUpload"]["url"].as_str().expect("url");
        let response = self.send(self.owner, "PUT", url, bytes.to_vec()).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let landed: Value = serde_json::from_slice(&body).expect("json");
        landed["workId"]
            .as_str()
            .expect("work")
            .parse::<uuid::Uuid>()
            .map(WorkId::from_uuid)
            .expect("id")
    }

    async fn timeline_count(&self) -> u64 {
        self.data(self.owner, "{ photoTimeline { count } }").await["photoTimeline"]
            .as_array()
            .expect("months")
            .iter()
            .map(|m| m["count"].as_u64().expect("count"))
            .sum()
    }

    async fn files_of(&self, work: WorkId) -> Vec<String> {
        self.store
            .photo_asset_files(work)
            .await
            .expect("files")
            .paths()
            .map(str::to_string)
            .collect()
    }
}

/// A small JPEG of one colour.
fn jpeg(seed: u8) -> Vec<u8> {
    let image = image::RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([seed, (x * 5) as u8, (y * 7) as u8])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .expect("jpeg");
    out.into_inner()
}

#[tokio::test]
async fn a_locked_photo_shows_only_in_the_unlocked_folder() {
    let f = fixture().await;
    let kept = f.upload("kept.jpg", &jpeg(1), false).await;
    let secret = f.upload("secret.jpg", &jpeg(2), false).await;
    let secret_bytes = jpeg(2);
    assert_eq!(f.timeline_count().await, 2);

    // Nothing moves until the folder is set up and unlocked.
    let move_in = format!(r#"mutation {{ movePhotosToLockedFolder(workIds: ["{secret}"]) }}"#);
    assert_eq!(f.code(f.owner, &move_in).await, "LOCKED_FOLDER_LOCKED");
    let folder = f
        .data(
            f.owner,
            r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp unlockedUntil } }"#,
        )
        .await;
    assert_eq!(folder["setUpLockedFolder"]["setUp"], true);
    assert!(folder["setUpLockedFolder"]["unlockedUntil"].is_string());
    let before = f.files_of(secret).await;
    assert_eq!(
        f.data(f.owner, &move_in).await["movePhotosToLockedFolder"],
        serde_json::json!([secret.to_string()])
    );
    let after = f.files_of(secret).await;
    assert!(after.iter().all(|path| path.ends_with(".locked")));
    for path in &before {
        assert!(
            !Path::new(path).exists(),
            "the copy under the library's key is gone"
        );
    }

    // Gone from everywhere else, for its owner and an administrator alike.
    assert_eq!(f.timeline_count().await, 1);
    let asset = format!(r#"{{ photoAsset(workId: "{secret}") {{ workId }} }}"#);
    for who in [f.elsewhere, f.admin] {
        assert!(f.data(who, &asset).await["photoAsset"].is_null());
    }
    let month = f.data(f.owner, "{ photoTimeline { month } }").await["photoTimeline"][0]["month"]
        .as_str()
        .expect("month")
        .to_string();
    let listed = f
        .data(
            f.owner,
            &format!(r#"{{ photoMonth(month: "{month}") {{ workId }} }}"#),
        )
        .await;
    assert_eq!(
        listed["photoMonth"],
        serde_json::json!([{ "workId": kept.to_string() }])
    );
    use sha2::Digest as _;
    let checksum = hex::encode(sha2::Sha256::digest(&secret_bytes));
    assert_eq!(
        f.data(
            f.owner,
            &format!(r#"{{ photoChecksumsPresent(checksums: ["{checksum}"]) }}"#)
        )
        .await["photoChecksumsPresent"],
        serde_json::json!([])
    );
    let in_folder =
        format!(r#"{{ photoChecksumsPresent(checksums: ["{checksum}"], locked: true) }}"#);
    assert_eq!(
        f.data(f.owner, &in_folder).await["photoChecksumsPresent"],
        serde_json::json!([checksum]),
        "asked about the folder, what's in it counts"
    );
    assert_eq!(
        f.code(f.elsewhere, &in_folder).await,
        "LOCKED_FOLDER_LOCKED",
        "only a session that has it unlocked may ask"
    );

    // Its bytes come only to the session that unlocked it, and nothing
    // keeps them.
    let original = format!("/photos/assets/{secret}/original");
    let (status, body) = f.get(f.owner, &original).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, secret_bytes);
    let served = f.send(f.owner, "GET", &original, Vec::new()).await;
    assert_eq!(served.headers()[header::CACHE_CONTROL], "no-store");
    assert!(served.headers().get(header::ETAG).is_none());
    assert_eq!(f.get(f.elsewhere, &original).await.0, StatusCode::FORBIDDEN);
    assert_eq!(f.get(f.admin, &original).await.0, StatusCode::NOT_FOUND);
    assert_eq!(
        f.code(f.elsewhere, "{ lockedPhotos { workId } }").await,
        "LOCKED_FOLDER_LOCKED"
    );
    assert_eq!(
        f.data(f.owner, "{ lockedPhotos { workId locked } }").await["lockedPhotos"],
        serde_json::json!([{ "workId": secret.to_string(), "locked": true }])
    );

    f.data(f.owner, "mutation { lockLockedFolder { setUp } }")
        .await;
    assert_eq!(f.get(f.owner, &original).await.0, StatusCode::FORBIDDEN);
    assert_eq!(
        f.code(
            f.owner,
            r#"mutation { unlockLockedFolder(passphrase: "wrong horse") { setUp } }"#
        )
        .await,
        "WRONG_PASSPHRASE"
    );
    f.data(
        f.elsewhere,
        r#"mutation { unlockLockedFolder(passphrase: "correct horse") { unlockedUntil } }"#,
    )
    .await;
    assert_eq!(f.get(f.elsewhere, &original).await.1, secret_bytes);
    assert_eq!(f.get(f.owner, &original).await.0, StatusCode::FORBIDDEN);

    // A new passphrase opens the same folder.
    f.data(
        f.elsewhere,
        r#"mutation { changeLockedFolderPassphrase(current: "correct horse", new: "battery staple") { setUp } }"#,
    )
    .await;
    f.data(
        f.owner,
        r#"mutation { unlockLockedFolder(passphrase: "battery staple") { setUp } }"#,
    )
    .await;
    assert_eq!(f.get(f.owner, &original).await.1, secret_bytes);

    // Sent straight to the folder, a photo never touches the timeline.
    let straight = f.upload("straight.jpg", &jpeg(3), true).await;
    assert_eq!(f.timeline_count().await, 1);
    assert_eq!(
        f.data(f.owner, "{ lockedPhotos { workId } }").await["lockedPhotos"]
            .as_array()
            .expect("locked")
            .len(),
        2
    );
    assert!(
        f.files_of(straight)
            .await
            .iter()
            .all(|p| p.ends_with(".locked"))
    );

    // Out again, back on the timeline under the library's key.
    f.data(
        f.owner,
        &format!(r#"mutation {{ movePhotosOutOfLockedFolder(workIds: ["{secret}"]) }}"#),
    )
    .await;
    assert_eq!(f.timeline_count().await, 2);
    f.data(f.owner, "mutation { lockLockedFolder { setUp } }")
        .await;
    assert_eq!(f.get(f.elsewhere, &original).await.1, secret_bytes);
    let served = f.send(f.elsewhere, "GET", &original, Vec::new()).await;
    assert_eq!(served.headers()[header::CACHE_CONTROL], "private, no-cache");
    for path in &after {
        assert!(!Path::new(path).exists());
    }

    // A forgotten passphrase: resetting deletes what's locked, and only
    // that, once the account's password says it's the owner asking.
    let mut owner = f
        .store
        .get_user(f.owner.user)
        .await
        .expect("user")
        .expect("there");
    owner.password_hash = noflex_auth::hash_password("account password")
        .await
        .expect("hash");
    f.store.upsert_user(&owner).await.expect("user");
    for refused in [
        r#"mutation { resetLockedFolder(confirmation: "yes", password: "account password") { setUp } }"#,
        r#"mutation { resetLockedFolder(confirmation: "delete my locked photos", password: "guess") { setUp } }"#,
    ] {
        assert!(f.query(f.owner, refused).await.is_err(), "{refused}");
    }
    assert!(
        f.store
            .get_photo_asset(straight)
            .await
            .expect("asset")
            .is_some()
    );
    let reset = f
        .data(
            f.owner,
            r#"mutation { resetLockedFolder(confirmation: "delete my locked photos", password: "account password") { setUp } }"#,
        )
        .await;
    assert_eq!(reset["resetLockedFolder"]["setUp"], false);
    assert!(
        f.store
            .get_photo_asset(straight)
            .await
            .expect("asset")
            .is_none()
    );
    assert_eq!(f.timeline_count().await, 2);
}

#[tokio::test]
async fn a_folder_upload_moves_its_photo_in_and_others_cant_tell() {
    use sha2::Digest as _;
    let f = fixture().await;
    let shown = f.upload("shown.jpg", &jpeg(5), false).await;
    let secret = f.upload("secret.jpg", &jpeg(6), false).await;
    f.data(
        f.owner,
        r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    let begin = |bytes: &[u8], locked: bool| {
        format!(
            r#"mutation {{ beginPhotoUpload(input: {{ fileName: "again.jpg", sizeBytes: {},
                sha256: "{}", locked: {locked} }}) {{ status existing {{ workId locked }} }} }}"#,
            bytes.len(),
            hex::encode(sha2::Sha256::digest(bytes)),
        )
    };
    // Sent to the folder, a photo out in the library goes in.
    let moved = f.data(f.owner, &begin(&jpeg(6), true)).await;
    assert_eq!(moved["beginPhotoUpload"]["status"], "EXISTING");
    assert_eq!(
        moved["beginPhotoUpload"]["existing"],
        serde_json::json!({ "workId": secret.to_string(), "locked": true })
    );
    assert!(
        f.files_of(secret)
            .await
            .iter()
            .all(|p| p.ends_with(".locked"))
    );
    assert_eq!(f.timeline_count().await, 1);

    // Outside the folder, its bytes find nothing: a session that hasn't
    // unlocked it learns nothing of what's in it.
    let fresh = f.data(f.elsewhere, &begin(&jpeg(6), false)).await;
    assert_eq!(fresh["beginPhotoUpload"]["status"], "NEW");
    let known = f.data(f.elsewhere, &begin(&jpeg(5), false)).await;
    assert_eq!(known["beginPhotoUpload"]["status"], "EXISTING");
    assert_eq!(
        known["beginPhotoUpload"]["existing"]["workId"],
        shown.to_string()
    );
}

/// A burst's cover stands for the burst, so moving it moves every frame:
/// none is left outside behind a cover that's gone into the folder.
#[tokio::test]
async fn a_burst_moves_into_the_folder_whole() {
    let f = fixture().await;
    let frame = f
        .upload(
            "00001IMG_00001_BURST20260801120000000.jpg",
            &jpeg(21),
            false,
        )
        .await;
    let cover = f
        .upload(
            "00000IMG_00000_BURST20260801120000000_COVER.jpg",
            &jpeg(22),
            false,
        )
        .await;
    assert_eq!(f.timeline_count().await, 1, "the burst shows as its cover");
    f.data(
        f.owner,
        r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    let moved = f
        .data(
            f.owner,
            &format!(r#"mutation {{ movePhotosToLockedFolder(workIds: ["{cover}"]) }}"#),
        )
        .await;
    let mut moved: Vec<String> =
        serde_json::from_value(moved["movePhotosToLockedFolder"].clone()).expect("ids");
    moved.sort();
    let mut whole = vec![cover.to_string(), frame.to_string()];
    whole.sort();
    assert_eq!(moved, whole);
    assert_eq!(f.timeline_count().await, 0);
    let burst = f.store.photo_burst(cover).await.expect("burst");
    assert_eq!(burst.len(), 2, "the burst stands whole inside");
    assert!(burst.iter().all(|asset| asset.locked));

    f.data(
        f.owner,
        &format!(r#"mutation {{ movePhotosOutOfLockedFolder(workIds: ["{cover}"]) }}"#),
    )
    .await;
    assert_eq!(f.timeline_count().await, 1);
    assert_eq!(f.store.photo_burst(cover).await.expect("burst").len(), 2);
}

/// A zip of many photos opens each as its entry is written, not all of
/// them before the first byte goes.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_zip_opens_its_photos_one_at_a_time() {
    let f = fixture().await;
    let mut works = Vec::new();
    for seed in 0..40 {
        works.push(
            f.upload(&format!("{seed}.jpg"), &jpeg(100 + seed), false)
                .await,
        );
    }
    let ids = works
        .iter()
        .map(|w| format!(r#""{w}""#))
        .collect::<Vec<_>>()
        .join(",");
    let prepared = f
        .data(
            f.owner,
            &format!(r#"mutation {{ preparePhotoDownload(workIds: [{ids}]) {{ url count }} }}"#),
        )
        .await;
    assert_eq!(prepared["preparePhotoDownload"]["count"], 40);
    let url = prepared["preparePhotoDownload"]["url"]
        .as_str()
        .expect("url");
    let open = || std::fs::read_dir("/proc/self/fd").expect("fds").count();
    let before = open();
    let response = f.send(f.owner, "GET", url, Vec::new()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let during = open();
    assert!(
        during < before + 10,
        "{} files open before the body's read",
        during.saturating_sub(before)
    );
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("zip");
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("a zip");
    assert_eq!(zip.len(), 40);
}

#[tokio::test]
async fn passphrase_guesses_at_once_run_into_the_limit() {
    let f = fixture().await;
    f.data(
        f.owner,
        r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    let guess = r#"mutation { unlockLockedFolder(passphrase: "wrong horse") { setUp } }"#;
    let codes = futures::future::join_all((0..12).map(|_| f.code(f.elsewhere, guess))).await;
    let checked = codes.iter().filter(|c| *c == "WRONG_PASSPHRASE").count();
    assert!(
        checked <= 5,
        "only five guesses are checked, however many come at once: {codes:?}"
    );
    assert!(
        codes
            .iter()
            .all(|c| c == "WRONG_PASSPHRASE" || c == "TOO_MANY_ATTEMPTS")
    );
}

#[tokio::test]
async fn a_lost_key_stops_the_server_when_only_the_locked_folder_needs_it() {
    let f = fixture().await;
    f.data(
        f.owner,
        r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    f.upload("secret.jpg", &jpeg(9), true).await;
    // Nothing outside the folder ever needed the library's own key.
    assert_eq!(
        f.store.photo_library_key(f.library).await.expect("key"),
        None
    );
    std::fs::remove_file(f.dir.path().join("photos.key")).expect("lose the key");
    assert!(matches!(
        PhotoKeys::open(f.dir.path(), f.store.clone()).await,
        Err(noflex_server::photos::PhotoKeyError::Missing { .. })
    ));
    assert!(
        !f.dir.path().join("photos.key").exists(),
        "no replacement key is made"
    );
}

#[tokio::test]
async fn an_attached_folder_is_copied_in_and_left_as_it_was() {
    let f = fixture().await;
    let source = f.dir.path().join("Old Photos");
    std::fs::create_dir_all(source.join("2015")).expect("folder");
    std::fs::write(source.join("2015/beach.jpg"), jpeg(40)).expect("photo");
    std::fs::write(
        source.join("2015/beach.jpg.json"),
        br#"{"title":"beach.jpg","photoTakenTime":{"timestamp":"1436000000"},"favorited":true}"#,
    )
    .expect("sidecar");
    std::fs::write(source.join("notes.txt"), b"not a photo").expect("notes");
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", source.join("escape")).expect("link");
    let attach = format!(
        r#"mutation {{ attachPhotoFolder(userId: "{}", path: "{}") {{ id path }} }}"#,
        f.owner.user,
        source.display()
    );
    assert!(
        f.query(f.owner, &attach).await.is_err(),
        "an administrator's to attach"
    );
    let attached = f.data(f.admin, &attach).await;
    assert_eq!(
        attached["attachPhotoFolder"]["path"],
        source.display().to_string()
    );
    let queued = f
        .store
        .next_queued_photo_import()
        .await
        .expect("next")
        .expect("attaching imports");
    f.vault.run_import(queued).await;
    let folders = f
        .data(
            f.admin,
            &format!(
                r#"{{ attachedPhotoFolders(userId: "{}") {{ lastImport {{ state imported total }} }} }}"#,
                f.owner.user
            ),
        )
        .await;
    assert_eq!(
        folders["attachedPhotoFolders"][0]["lastImport"],
        serde_json::json!({ "state": "DONE", "imported": 1, "total": 1 })
    );
    let july = f
        .data(f.owner, r#"{ photoMonth(month: "2015-07") { favorite } }"#)
        .await;
    assert_eq!(
        july["photoMonth"],
        serde_json::json!([{ "favorite": true }])
    );
    assert_eq!(
        std::fs::read(source.join("2015/beach.jpg")).expect("still there"),
        jpeg(40)
    );

    // Again, nothing new: the library has it already.
    let again = f
        .data(
            f.admin,
            &format!(
                r#"mutation {{ importPhotoFolder(folderId: "{}") {{ id }} }}"#,
                attached["attachPhotoFolder"]["id"].as_str().expect("id")
            ),
        )
        .await;
    assert!(again["importPhotoFolder"]["id"].is_string());
    let queued = f
        .store
        .next_queued_photo_import()
        .await
        .expect("next")
        .expect("queued");
    f.vault.run_import(queued.clone()).await;
    let done = f
        .store
        .get_photo_import(queued.id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!((done.imported, done.skipped), (0, 1));
}

#[tokio::test]
async fn a_month_downloads_as_a_zip_of_originals() {
    let f = fixture().await;
    let (a, b) = (jpeg(10), jpeg(11));
    let edited = f.upload("IMG_1.jpg", &a, false).await;
    f.upload("img_1.JPG", &b, false).await;
    f.data(
        f.owner,
        &format!(
            r#"mutation {{ savePhotoEdit(workId: "{edited}", recipe: {{ rotate: 1 }}) {{ edit {{ state }} }} }}"#
        ),
    )
    .await;
    let (_wake, woken) = noflex_graphql::PhotoEditWake::channel();
    assert_eq!(
        noflex_server::photos::EditRenderer::new(f.ingest.clone(), woken)
            .run_once()
            .await,
        1
    );
    let month = f.data(f.owner, "{ photoTimeline { month } }").await["photoTimeline"][0]["month"]
        .as_str()
        .expect("month")
        .to_string();
    let prepared = f
        .data(
            f.owner,
            &format!(
                r#"mutation {{ preparePhotoDownload(month: "{month}") {{ url fileName count }} }}"#
            ),
        )
        .await;
    let download = &prepared["preparePhotoDownload"];
    assert_eq!(download["count"], 2);
    assert_eq!(download["fileName"], format!("Photos {month}.zip"));
    let url = download["url"].as_str().expect("url");
    assert_eq!(f.get(f.admin, url).await.0, StatusCode::NOT_FOUND);
    let response = f.send(f.owner, "GET", url, Vec::new()).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/zip");
    let length: usize = response.headers()[header::CONTENT_LENGTH]
        .to_str()
        .expect("length")
        .parse()
        .expect("a number");
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("zip");
    assert_eq!(length, bytes.len(), "its length is said up front");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("a zip");
    let mut found = std::collections::BTreeMap::new();
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index).expect("entry");
        let mut read = Vec::new();
        entry.read_to_end(&mut read).expect("read");
        found.insert(entry.name().expect("name").to_string(), read);
    }
    let names: Vec<&String> = found.keys().collect();
    assert_eq!(names.len(), 3, "{names:?}");
    assert!(found.values().any(|v| *v == a) && found.values().any(|v| *v == b));
    let picture = found.get("IMG_1 (edited).jpg").expect("the edit beside it");
    let picture = image::load_from_memory(picture).expect("a JPEG");
    let original = image::load_from_memory(&a).expect("a JPEG");
    assert_eq!(
        (picture.width(), picture.height()),
        (original.height(), original.width()),
        "as edited: turned"
    );
    assert!(
        names
            .iter()
            .any(|n| n.ends_with(" (1).JPG") || n.ends_with(" (1).jpg")),
        "the same name twice is told apart: {names:?}"
    );
}

/// Someone a photo is shared with saves it as a zip too, with no library of
/// their own, and gets only what's shared with them.
#[tokio::test]
async fn a_shared_photo_downloads_for_a_member_without_a_library() {
    let f = fixture().await;
    let (a, b) = (jpeg(20), jpeg(21));
    let shared = f.upload("shared.jpg", &a, false).await;
    let private = f.upload("private.jpg", &b, false).await;
    let now = OffsetDateTime::now_utc();
    let album = noflex_storage::PhotoAlbum {
        id: noflex_core::AlbumId::new(),
        owner_id: f.owner.user,
        title: "Shared".into(),
        description: None,
        cover_work_id: None,
        fidelity: None,
        created_at: now,
        updated_at: now,
        item_count: 0,
        member_count: 0,
    };
    f.store.create_photo_album(&album).await.expect("album");
    f.store
        .add_photo_album_items(album.id, f.owner.user, &[shared], now)
        .await
        .expect("add");
    f.store
        .set_photo_album_member(&noflex_storage::AlbumMember {
            album_id: album.id,
            user_id: f.admin.user,
            role: noflex_storage::AlbumRole::Viewer,
            added_at: now,
        })
        .await
        .expect("member");
    let prepared = f
        .data(
            f.admin,
            &format!(
                r#"mutation {{ preparePhotoDownload(workIds: ["{shared}", "{private}"]) {{ url count }} }}"#
            ),
        )
        .await;
    let download = &prepared["preparePhotoDownload"];
    assert_eq!(download["count"], 1, "only what's shared with them");
    let response = f
        .send(
            f.admin,
            "GET",
            download["url"].as_str().expect("url"),
            Vec::new(),
        )
        .await;
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("zip");
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.to_vec())).expect("a zip");
    assert_eq!(zip.len(), 1);
    let mut read = Vec::new();
    zip.by_index(0)
        .expect("entry")
        .read_to_end(&mut read)
        .expect("read");
    assert_eq!(read, a);
}

/// A Takeout of two archives, built the way Google builds them: a year
/// folder, an album folder repeating a photo, a sidecar in the other
/// archive from its photo, and the bin.
fn takeout() -> (Vec<u8>, Vec<u8>) {
    use std::io::Write as _;
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let root = "Takeout/Google Photos";
    let sidecar = |title: &str, taken: i64, extra: &str| {
        format!(
            r#"{{"title":"{title}","description":"","photoTakenTime":{{"timestamp":"{taken}","formatted":""}},
                "geoData":{{"latitude":48.8584,"longitude":2.2945,"altitude":35.0}}{extra}}}"#
        )
    };
    let mut first = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let put = |zip: &mut zip::ZipWriter<std::io::Cursor<Vec<u8>>>, path: &str, bytes: &[u8]| {
        zip.start_file(path, options).expect("start");
        zip.write_all(bytes).expect("write");
    };
    put(
        &mut first,
        &format!("{root}/Photos from 2019/IMG_0001.jpg"),
        &jpeg(20),
    );
    put(
        &mut first,
        &format!("{root}/Photos from 2019/IMG_0001.jpg.supplemental-metadata.json"),
        sidecar("IMG_0001.jpg", 1_559_390_400, r#","favorited":true"#).as_bytes(),
    );
    put(
        &mut first,
        &format!("{root}/Photos from 2019/IMG_0001(1).jpg"),
        &jpeg(21),
    );
    put(
        &mut first,
        &format!("{root}/Road Trip/IMG_0001.jpg"),
        &jpeg(20),
    );
    put(
        &mut first,
        &format!("{root}/Road Trip/IMG_0001.jpg.supplemental-metadata.json"),
        sidecar("IMG_0001.jpg", 1_559_390_400, "").as_bytes(),
    );
    put(
        &mut first,
        &format!("{root}/Road Trip/metadata.json"),
        br#"{"title":"Road Trip","description":"","access":"protected","date":{"timestamp":"1559390400"}}"#,
    );
    let first = first.finish().expect("finish").into_inner();
    let mut second = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    put(
        &mut second,
        &format!("{root}/Photos from 2019/IMG_0001.jpg.supplemental-metadata(1).json"),
        sidecar("IMG_0001.jpg", 1_561_982_400, r#","description":"Second""#)
            .replace(r#""description":"","#, "")
            .as_bytes(),
    );
    put(&mut second, &format!("{root}/Bin/binned.jpg"), &jpeg(22));
    put(
        &mut second,
        &format!("{root}/Bin/binned.jpg.json"),
        sidecar("binned.jpg", 1_561_982_400, r#","trashed":true"#).as_bytes(),
    );
    put(
        &mut second,
        "Takeout/archive_browser.html",
        b"<html></html>",
    );
    let second = second.finish().expect("finish").into_inner();
    (first, second)
}

#[tokio::test]
async fn a_takeout_lands_with_what_its_sidecars_say() {
    let f = fixture().await;
    let (first, second) = takeout();
    let started = f
        .data(
            f.owner,
            &format!(
                r#"mutation {{ beginTakeoutImport(archives: [
                    {{ fileName: "takeout-001.zip", sizeBytes: {} }},
                    {{ fileName: "takeout-002.zip", sizeBytes: {} }}
                ]) {{ import {{ id state }} uploadUrls }} }}"#,
                first.len(),
                second.len()
            ),
        )
        .await;
    let start = &started["beginTakeoutImport"];
    assert_eq!(start["import"]["state"], "RECEIVING");
    let urls: Vec<&str> = start["uploadUrls"]
        .as_array()
        .expect("urls")
        .iter()
        .map(|u| u.as_str().expect("url"))
        .collect();
    // The second arrives first, and the first in two goes.
    assert_eq!(
        f.send(f.owner, "PUT", urls[1], second).await.status(),
        StatusCode::CREATED
    );
    assert_eq!(
        f.send(f.admin, "PUT", urls[0], first.clone())
            .await
            .status(),
        StatusCode::NOT_FOUND,
        "an import is its owner's to send"
    );
    assert_eq!(
        f.send(f.owner, "PUT", urls[0], first).await.status(),
        StatusCode::CREATED
    );
    let queued = f
        .store
        .next_queued_photo_import()
        .await
        .expect("next")
        .expect("queued once every archive is whole");
    let archives = f
        .store
        .photo_import_archives(queued.id)
        .await
        .expect("archives");
    f.vault.run_import(queued).await;

    let imports = f
        .data(
            f.owner,
            "{ photoImports { state total imported skipped failed error } }",
        )
        .await;
    assert_eq!(
        imports["photoImports"][0],
        serde_json::json!({
            "state": "DONE", "total": 3, "imported": 2, "skipped": 1, "failed": 0, "error": null
        }),
        "the bin stays out, and the album's copy is the same photo"
    );
    for archive in archives {
        assert!(!Path::new(&archive.path).exists(), "archives go once read");
    }

    let month = f
        .data(
            f.owner,
            r#"{ photoMonth(month: "2019-06") { workId favorite location { latitude } } }"#,
        )
        .await;
    let june = month["photoMonth"].as_array().expect("june");
    assert_eq!(june.len(), 1, "taken when the sidecar says");
    assert_eq!(june[0]["favorite"], true);
    assert_eq!(june[0]["location"]["latitude"], 48.8584);
    let first_work: WorkId = WorkId::from_uuid(
        june[0]["workId"]
            .as_str()
            .expect("id")
            .parse()
            .expect("uuid"),
    );
    let albums = f
        .store
        .photo_albums_for(f.owner.user)
        .await
        .expect("albums");
    assert_eq!(
        albums.iter().map(|a| a.title.as_str()).collect::<Vec<_>>(),
        vec!["Road Trip"],
        "Takeout's album became one of the owner's"
    );
    assert_eq!(
        f.store
            .photo_month_assets(
                f.owner.user,
                noflex_storage::PhotoScope::Album(albums[0].id),
                "2019-06"
            )
            .await
            .expect("album")
            .iter()
            .map(|asset| asset.work_id)
            .collect::<Vec<_>>(),
        vec![first_work]
    );
    let july = f
        .data(
            f.owner,
            r#"{ photoMonth(month: "2019-07") { workId fileName } }"#,
        )
        .await;
    assert_eq!(
        july["photoMonth"][0]["fileName"], "IMG_0001(1).jpg",
        "its sidecar was in the other archive"
    );
}

#[tokio::test]
async fn a_waiting_takeout_holds_its_size_and_is_given_up_on() {
    use std::io::Write as _;
    let f = fixture().await;
    let mut policy = noflex_storage::PhotoPolicy::default_for(f.owner.user);
    policy.quota_bytes = Some(150_000);
    f.store.set_photo_policy(&policy).await.expect("policy");
    let begin = |size: usize| {
        format!(
            r#"mutation {{ beginTakeoutImport(archives: [{{ fileName: "t.zip", sizeBytes: {size} }}]) {{ import {{ id }} uploadUrls }} }}"#
        )
    };
    assert!(
        f.query(f.owner, &begin(200_000)).await.is_err(),
        "an archive past the quota isn't taken"
    );
    let started = f.data(f.owner, &begin(100_000)).await;
    let url = started["beginTakeoutImport"]["uploadUrls"][0]
        .as_str()
        .expect("url")
        .to_string();
    assert_eq!(
        f.store
            .photo_usage(f.library)
            .await
            .expect("usage")
            .reserved_bytes,
        100_000,
        "it's held against the quota while it arrives"
    );
    assert!(
        f.query(f.owner, &begin(10)).await.is_err(),
        "one import waits at a time"
    );
    assert_eq!(
        f.send(f.owner, "PUT", &url, vec![7; 50_000]).await.status(),
        StatusCode::ACCEPTED
    );
    let import = f
        .store
        .photo_imports(f.library, 1)
        .await
        .expect("imports")
        .remove(0);
    let archive = f
        .store
        .photo_import_archives(import.id)
        .await
        .expect("archives")
        .remove(0);
    assert!(Path::new(&archive.path).exists());

    // A week on, what never all arrived is given up on and removed.
    f.vault
        .give_up_on_stale_imports(OffsetDateTime::now_utc() + time::Duration::days(6))
        .await;
    assert!(Path::new(&archive.path).exists(), "not yet");
    f.vault
        .give_up_on_stale_imports(OffsetDateTime::now_utc() + time::Duration::days(8))
        .await;
    let given_up = f
        .store
        .get_photo_import(import.id)
        .await
        .expect("import")
        .expect("kept");
    assert_eq!(given_up.state, noflex_storage::PhotoImportState::Failed);
    assert!(!Path::new(&archive.path).exists());
    assert_eq!(
        f.store
            .photo_usage(f.library)
            .await
            .expect("usage")
            .reserved_bytes,
        0
    );

    // An entry that inflates past what the library has left stops the
    // import, rather than be written out in full.
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zip.start_file(
        "Takeout/Google Photos/Photos from 2019/big.jpg",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .expect("start");
    zip.write_all(&vec![0; 1 << 20]).expect("write");
    let bomb = zip.finish().expect("finish").into_inner();
    let started = f.data(f.owner, &begin(bomb.len())).await;
    let url = started["beginTakeoutImport"]["uploadUrls"][0]
        .as_str()
        .expect("url")
        .to_string();
    assert_eq!(
        f.send(f.owner, "PUT", &url, bomb).await.status(),
        StatusCode::CREATED
    );
    let queued = f
        .store
        .next_queued_photo_import()
        .await
        .expect("next")
        .expect("queued");
    f.vault.run_import(queued.clone()).await;
    let ran = f
        .store
        .get_photo_import(queued.id)
        .await
        .expect("import")
        .expect("kept");
    assert_eq!(ran.state, noflex_storage::PhotoImportState::Failed);
    assert!(
        ran.error.as_deref().is_some_and(|e| e.contains("quota")),
        "{:?}",
        ran.error
    );
    assert_eq!(f.timeline_count().await, 0);
}

#[tokio::test]
async fn deleting_an_account_purges_its_photos_locked_and_all() {
    let f = fixture().await;
    let kept = f.upload("kept.jpg", &jpeg(30), false).await;
    f.data(
        f.owner,
        r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    let locked = f.upload("locked.jpg", &jpeg(31), true).await;
    let started = f
        .data(
            f.owner,
            r#"mutation { beginTakeoutImport(archives: [{ fileName: "t.zip", sizeBytes: 100000 }]) { uploadUrls } }"#,
        )
        .await;
    let url = started["beginTakeoutImport"]["uploadUrls"][0]
        .as_str()
        .expect("url");
    // Half an archive, waiting for the rest.
    assert_eq!(
        f.send(f.owner, "PUT", url, vec![7; 50_000]).await.status(),
        StatusCode::ACCEPTED
    );
    let mut files = f.files_of(kept).await;
    files.extend(f.files_of(locked).await);
    let import = f
        .store
        .photo_imports(f.library, 1)
        .await
        .expect("imports")
        .remove(0);
    files.extend(
        f.store
            .photo_import_archives(import.id)
            .await
            .expect("archives")
            .into_iter()
            .map(|a| a.path),
    );
    for file in &files {
        assert!(Path::new(file).exists(), "{file}");
    }

    f.store
        .delete_account(f.owner.user, OffsetDateTime::now_utc())
        .await
        .expect("delete")
        .expect("purge");
    assert!(
        f.store
            .photo_locked_key(f.library)
            .await
            .expect("key")
            .is_none()
    );
    assert!(
        f.store
            .get_photo_library(f.library)
            .await
            .expect("library")
            .is_none()
    );
    let worker = PurgeWorker {
        storage: f.store.clone(),
        erasure: Arc::default(),
        task: noflex_plugin_host::BackgroundTaskHandle::unlisted(
            noflex_plugin_host::BackgroundTaskKind::AccountPurge,
        ),
    };
    assert_eq!(worker.run_pending().await.expect("purge"), 1);
    for file in &files {
        assert!(!Path::new(file).exists(), "{file} outlived its account");
    }
}

/// A smooth picture past the fixture's cap, so it's copied.
fn big_jpeg() -> Vec<u8> {
    let image = image::RgbImage::from_fn(1280, 960, |x, y| {
        image::Rgb([(x / 6) as u8, (y / 4) as u8, ((x + y) / 10) as u8])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 98)
        .encode_image(&image)
        .expect("jpeg");
    out.into_inner()
}

/// An optimized copy moves into the Locked Folder and out with its photo,
/// waits for the folder to be open before its original goes, stands in for
/// the original in a zip, and goes with the photo from the trash.
#[tokio::test]
async fn an_optimized_copy_follows_its_photo_through_the_vault() {
    let writes_avif = cfg!(target_os = "linux")
        && std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-h", "muxer=avif"])
            .output()
            .is_ok_and(|o| o.status.success() && !o.stdout.is_empty());
    if !writes_avif {
        eprintln!("skipped: no ffmpeg that writes AVIF");
        return;
    }
    let f = fixture().await;
    let bytes = big_jpeg();
    let work = f.upload("big.jpg", &bytes, false).await;
    // An original goes only once its parts would have been cut out.
    noflex_server::photos::Deriver::new(f.ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = noflex_server::photos::Optimizer::new(f.ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let copy = || async {
        f.store
            .photo_files(work)
            .await
            .expect("files")
            .into_iter()
            .find(|file| file.origin == noflex_storage::PhotoFileOrigin::Optimized)
            .expect("an optimized copy")
    };
    let made = copy().await;

    // Moving it re-seals the copy beside the original.
    f.data(
        f.owner,
        r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    f.data(
        f.owner,
        &format!(r#"mutation {{ movePhotosToLockedFolder(workIds: ["{work}"]) }}"#),
    )
    .await;
    let moved = copy().await;
    assert!(moved.path.ends_with(".locked"));
    assert!(!Path::new(&made.path).exists());
    assert!(
        f.files_of(work)
            .await
            .iter()
            .all(|p| p.ends_with(".locked"))
    );

    // Its original waits for the folder to be open.
    let later = OffsetDateTime::now_utc() + time::Duration::days(31);
    f.data(f.owner, "mutation { lockLockedFolder { setUp } }")
        .await;
    assert_eq!(optimizer.discard_due(later).await, 0);
    f.data(
        f.owner,
        r#"mutation { unlockLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    assert_eq!(optimizer.discard_due(later).await, 1);
    let (status, avif) = f
        .get(
            f.owner,
            &format!("/photos/assets/{work}/files/{}", moved.media_file_id),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&avif[4..12], b"ftypavif");

    // Out again, a zip of it holds the copy, named for what it is.
    f.data(
        f.owner,
        &format!(r#"mutation {{ movePhotosOutOfLockedFolder(workIds: ["{work}"]) }}"#),
    )
    .await;
    let prepared = f
        .data(
            f.owner,
            &format!(r#"mutation {{ preparePhotoDownload(workIds: ["{work}"]) {{ url count }} }}"#),
        )
        .await;
    let url = prepared["preparePhotoDownload"]["url"]
        .as_str()
        .expect("url")
        .to_string();
    let (status, zipped) = f.get(f.owner, &url).await;
    assert_eq!(status, StatusCode::OK);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zipped)).expect("a zip");
    let mut entry = zip.by_index(0).expect("entry");
    assert_eq!(entry.name().expect("name"), "big.avif");
    let mut read = Vec::new();
    entry.read_to_end(&mut read).expect("read");
    assert_eq!(read, avif);
    drop(entry);

    // Purged from the trash, the copy goes with it.
    let kept = copy().await;
    f.store
        .change_photo_assets(
            f.owner.user,
            &[work],
            &noflex_storage::PhotoChange::Trash(
                OffsetDateTime::now_utc() - time::Duration::days(31),
            ),
        )
        .await
        .expect("trash");
    assert_eq!(
        f.store
            .photo_usage(f.library)
            .await
            .expect("usage")
            .trash_bytes,
        kept.size_bytes,
        "the trash counts the copy kept in its original's place"
    );
    noflex_server::photos::TrashSweeper::new(f.store.clone())
        .purge_expired(OffsetDateTime::now_utc())
        .await
        .expect("purge");
    f.vault.remove_orphaned_files().await;
    assert!(!Path::new(&kept.path).exists());
}

/// An edit's files go into the Locked Folder and out with its photo, and
/// a locked photo's edit is rendered only while its folder is open.
#[tokio::test]
async fn an_edit_follows_its_photo_through_the_vault() {
    let f = fixture().await;
    let work = f.upload("edited.jpg", &jpeg(90), false).await;
    let (_wake, woken) = noflex_graphql::PhotoEditWake::channel();
    let renderer = noflex_server::photos::EditRenderer::new(f.ingest.clone(), woken);
    let save = |rotate: u8| {
        format!(
            r#"mutation {{ savePhotoEdit(workId: "{work}", recipe: {{ rotate: {rotate} }}) {{ edit {{ state }} }} }}"#
        )
    };
    f.data(f.owner, &save(1)).await;
    assert_eq!(renderer.run_once().await, 1);
    let edited = |files: &[String]| files.iter().filter(|p| p.contains("edited")).count();
    assert!(
        edited(&f.files_of(work).await) >= 3,
        "the picture, a thumbnail and a preview"
    );

    f.data(
        f.owner,
        r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    // A save waiting to be rendered goes in with its photo.
    f.data(f.owner, &save(2)).await;
    f.data(
        f.owner,
        &format!(r#"mutation {{ movePhotosToLockedFolder(workIds: ["{work}"]) }}"#),
    )
    .await;
    let files = f.files_of(work).await;
    assert!(edited(&files) >= 3);
    assert!(files.iter().all(|p| p.ends_with(".locked")));
    assert!(
        f.code(f.owner, &save(3)).await.contains("Locked Folder"),
        "a locked photo isn't edited"
    );

    f.data(f.owner, "mutation { lockLockedFolder { setUp } }")
        .await;
    assert_eq!(renderer.run_once().await, 0, "its key is out of reach");
    f.data(
        f.owner,
        r#"mutation { unlockLockedFolder(passphrase: "correct horse") { setUp } }"#,
    )
    .await;
    assert_eq!(renderer.run_once().await, 1);
    let edit = f
        .store
        .get_photo_edit(work)
        .await
        .expect("edit")
        .expect("kept");
    assert_eq!(edit.state, noflex_storage::PhotoEditState::Ready);
    let files = f.files_of(work).await;
    assert!(files.iter().all(|p| p.ends_with(".locked")));
    let rendition = edit.rendition.expect("made").media_file_id;
    let thumb = format!(
        "/photos/assets/{work}/{}",
        noflex_storage::rendition_file(rendition, "thumb")
    );
    assert_eq!(f.get(f.owner, &thumb).await.0, StatusCode::OK);
    assert_ne!(
        f.get(f.elsewhere, &thumb).await.0,
        StatusCode::OK,
        "only where it's open"
    );

    f.data(
        f.owner,
        &format!(r#"mutation {{ movePhotosOutOfLockedFolder(workIds: ["{work}"]) }}"#),
    )
    .await;
    let files = f.files_of(work).await;
    assert!(edited(&files) >= 3);
    assert!(files.iter().all(|p| !p.ends_with(".locked")));
    assert_eq!(f.get(f.elsewhere, &thumb).await.0, StatusCode::OK);
}

/// Sending a photo whose original the storage saver discarded brings the
/// original back, and the answer says so.
#[tokio::test]
async fn sending_a_discarded_original_again_is_a_restore() {
    let writes_avif = cfg!(target_os = "linux")
        && std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-h", "muxer=avif"])
            .output()
            .is_ok_and(|o| o.status.success() && !o.stdout.is_empty());
    if !writes_avif {
        eprintln!("skipped: no ffmpeg that writes AVIF");
        return;
    }
    let f = fixture().await;
    let bytes = big_jpeg();
    let work = f.upload("big.jpg", &bytes, false).await;
    // An original goes only once its parts would have been cut out.
    noflex_server::photos::Deriver::new(f.ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let optimizer = noflex_server::photos::Optimizer::new(f.ingest.clone());
    assert_eq!(optimizer.optimize_once().await, 1);
    let later = OffsetDateTime::now_utc() + time::Duration::days(31);
    assert_eq!(optimizer.discard_due(later).await, 1);

    use sha2::Digest as _;
    let begin = format!(
        r#"mutation {{ beginPhotoUpload(input: {{ fileName: "big.jpg", sizeBytes: {},
            sha256: "{}" }}) {{ status url existing {{ workId hasOriginal }} }} }}"#,
        bytes.len(),
        hex::encode(sha2::Sha256::digest(&bytes)),
    );
    let started = &f.data(f.owner, &begin).await["beginPhotoUpload"];
    assert_eq!(started["status"], "RESTORE");
    assert_eq!(started["existing"]["workId"], work.to_string());
    assert_eq!(started["existing"]["hasOriginal"], false);
    let url = started["url"].as_str().expect("url");
    let response = f.send(f.owner, "PUT", url, bytes.clone()).await;
    assert_eq!(response.status(), StatusCode::CREATED);
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_original, "the original is back");

    let again = &f.data(f.owner, &begin).await["beginPhotoUpload"];
    assert_eq!(again["status"], "EXISTING", "and once back, it's had");
}

/// An import of a photo the library keeps only as its optimized copy
/// brings the original back, as sending it does.
#[tokio::test]
async fn importing_a_discarded_original_brings_it_back() {
    use noflex_storage::{Derivation, Optimization, PhotoFile, PhotoFileOrigin};

    let f = fixture().await;
    let bytes = jpeg(42);
    let work = f.upload("kept.jpg", &bytes, false).await;
    // In the optimizer's place: a verified copy, and the original gone.
    let original = f.store.photo_files(work).await.expect("files")[0].clone();
    let id = noflex_core::MediaFileId::new();
    let copy = PhotoFile {
        media_file_id: id,
        origin: PhotoFileOrigin::Optimized,
        source_id: Some(original.media_file_id),
        mime: "image/avif".into(),
        size_bytes: 10,
        path: f
            .dir
            .path()
            .join(format!("copy-{id}"))
            .display()
            .to_string(),
        checksum: None,
        verified: true,
        ..original
    };
    f.store
        .record_photo_optimization(
            work,
            noflex_storage::SealedUnder::Plain,
            &Optimization::Made(vec![copy]),
        )
        .await
        .expect("record");
    f.store
        .record_photo_derivation(
            work,
            noflex_storage::SealedUnder::Plain,
            &Derivation::Made {
                thumbhash: vec![1],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("derive");
    let later = OffsetDateTime::now_utc() + time::Duration::days(60);
    assert_eq!(
        f.store
            .discard_photo_originals(work, later)
            .await
            .expect("discard")
            .len(),
        1
    );

    let source = f.dir.path().join("Backup");
    std::fs::create_dir_all(&source).expect("folder");
    std::fs::write(source.join("kept.jpg"), &bytes).expect("photo");
    f.data(
        f.admin,
        &format!(
            r#"mutation {{ attachPhotoFolder(userId: "{}", path: "{}") {{ id }} }}"#,
            f.owner.user,
            source.display()
        ),
    )
    .await;
    let queued = f
        .store
        .next_queued_photo_import()
        .await
        .expect("next")
        .expect("queued");
    f.vault.run_import(queued.clone()).await;
    let done = f
        .store
        .get_photo_import(queued.id)
        .await
        .expect("get")
        .expect("there");
    assert_eq!((done.imported, done.skipped), (1, 0));
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.has_original, "the original is back");
    assert_eq!(asset.fidelity, PhotoFidelity::Original);
}
