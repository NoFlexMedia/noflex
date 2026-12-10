// SPDX-License-Identifier: AGPL-3.0-only

//! A Photos library kept unencrypted on disk, and converting a library
//! from one to the other, end to end through GraphQL and the byte routes.

use std::{collections::BTreeMap, io::Read as _, path::Path, sync::Arc};

use async_graphql::Request as GraphqlRequest;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use noflex_auth::{JwtConfig, issue_jwt};
use noflex_core::{LibraryId, SessionId, UserId, UserRole, WorkId};
use noflex_graphql::{NoflexSchema, PhotoConversionWake, SchemaContext, build_schema};
use noflex_plugin_host::{BackgroundTaskHandle, BackgroundTaskKind};
use noflex_server::photos::{
    Converter, Deriver, Ingest, Optimizer, PhotoKeys, PhotoRouteState, PhotoVault, routes,
};
use noflex_storage::{
    CallerSession, Library, LibraryKind, PhotoFidelity, PhotoLibrary, RequestUser, Storage,
    domain::{Session, User},
};
use noflex_storage_turso::TursoStore;
use serde_json::Value;
use sha2::Digest as _;
use time::OffsetDateTime;
use tower::ServiceExt;

use super::photo_saver::{live_clip, live_still, writes_avif};

const JWT_SECRET: &[u8] = b"photo-plain-acceptance-tests-key-32";

fn jwt() -> Arc<JwtConfig> {
    Arc::new(JwtConfig::dev(JWT_SECRET).expect("JWT config"))
}

#[derive(Clone, Copy)]
struct Seat {
    user: UserId,
    admin: bool,
    session: SessionId,
}

struct Fixture {
    _dir: tempfile::TempDir,
    store: Arc<dyn Storage>,
    app: Router,
    schema: NoflexSchema,
    vault: Arc<PhotoVault>,
    ingest: Arc<Ingest>,
    wake: PhotoConversionWake,
    owner: Seat,
    library: LibraryId,
}

async fn fixture(encrypted: bool) -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let store: Arc<dyn Storage> = Arc::new(store);
    let owner = User {
        id: UserId::new(),
        username: "owner".into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: false,
        role: UserRole::User,
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&owner).await.expect("user");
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
                encrypted,
                created_at: OffsetDateTime::now_utc(),
                saver_format: noflex_storage::PhotoImageFormat::Avif,
                saver_max_megapixels: Some(noflex_storage::DEFAULT_SAVER_MEGAPIXELS),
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
    let wake = PhotoConversionWake::default();
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        jwt: Some(jwt),
        photo_vault: Some(vault.clone()),
        photo_conversion_wake: Some(wake.clone()),
        ..SchemaContext::default()
    });
    let now = OffsetDateTime::now_utc();
    let session = SessionId::new();
    store
        .create_session(&Session {
            id: session,
            user_id: owner.id,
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
    Fixture {
        _dir: dir,
        store,
        app,
        schema,
        vault,
        ingest,
        wake,
        owner: Seat {
            user: owner.id,
            admin: false,
            session,
        },
        library: library.id,
    }
}

impl Fixture {
    async fn data(&self, query: &str) -> Value {
        let who = self.owner;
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
        let response = self.schema.execute(request).await;
        assert!(response.errors.is_empty(), "{query}: {:?}", response.errors);
        response.data.into_json().expect("json")
    }

    async fn send(
        &self,
        method: &str,
        uri: &str,
        range: Option<&str>,
        body: Vec<u8>,
    ) -> axum::response::Response {
        let who = self.owner;
        let token = issue_jwt(&jwt(), who.user, who.admin, who.session).expect("jwt");
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::AUTHORIZATION, format!("Bearer {token}"));
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        self.app
            .clone()
            .oneshot(request.body(Body::from(body)).expect("request"))
            .await
            .expect("response")
    }

    async fn get(&self, uri: &str) -> (StatusCode, Vec<u8>) {
        let response = self.send("GET", uri, None, Vec::new()).await;
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, body.to_vec())
    }

    async fn upload(&self, name: &str, bytes: &[u8], locked: bool) -> WorkId {
        let data = self
            .data(&format!(
                r#"mutation {{ beginPhotoUpload(input: {{ fileName: "{name}", sizeBytes: {},
                    sha256: "{}", locked: {locked} }}) {{ status url }} }}"#,
                bytes.len(),
                hex::encode(sha2::Sha256::digest(bytes)),
            ))
            .await;
        let url = data["beginPhotoUpload"]["url"].as_str().expect("url");
        let response = self.send("PUT", url, None, bytes.to_vec()).await;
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

    async fn files_of(&self, work: WorkId) -> Vec<String> {
        self.store
            .photo_asset_files(work)
            .await
            .expect("files")
            .paths()
            .map(str::to_string)
            .collect()
    }

    /// The path of `work`'s original.
    async fn original_path(&self, work: WorkId) -> String {
        self.store
            .photo_original_file(work)
            .await
            .expect("original")
            .expect("kept")
            .path
    }

    /// Every file of `works` as it reads, by what it is rather than where.
    async fn plaintexts(&self, works: &[WorkId]) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        for &work in works {
            let asset = self
                .store
                .get_photo_asset(work)
                .await
                .expect("asset")
                .expect("there");
            let key = self
                .ingest
                .asset_key(&asset, self.owner.user, Some(self.owner.session))
                .await
                .expect("key");
            let files = self.store.photo_asset_files(work).await.expect("files");
            for media in &files.media {
                let mut reader = self.ingest.open(&key, media).await.expect("open");
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).expect("read");
                out.insert(media.id.to_string(), bytes);
            }
            for made in &files.derivatives {
                let id = format!("{work}:{:?}:{:?}", made.kind, made.format);
                let file_id = format!(
                    "{work}:{}:{}",
                    match made.kind {
                        noflex_storage::PhotoDerivativeKind::Thumb => "thumb",
                        noflex_storage::PhotoDerivativeKind::Preview => "preview",
                        noflex_storage::PhotoDerivativeKind::EditedThumb => "edited-thumb",
                        noflex_storage::PhotoDerivativeKind::EditedPreview => "edited-preview",
                    },
                    made.format.extension()
                );
                let mut reader = self
                    .ingest
                    .open_at(&key, made.path.clone().into(), file_id.into_bytes())
                    .await
                    .expect("open a picture");
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes).expect("read");
                out.insert(id, bytes);
            }
        }
        out
    }

    async fn conversion(&self) -> Value {
        self.data("{ photoLibrary { encrypted conversion { total remaining } } }")
            .await["photoLibrary"]
            .clone()
    }
}

/// A small JPEG of one colour.
fn jpeg(seed: u8) -> Vec<u8> {
    let image = image::RgbImage::from_fn(96, 64, |x, y| {
        image::Rgb([seed, (x * 5) as u8, (y * 7) as u8])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Jpeg)
        .expect("jpeg");
    out.into_inner()
}

fn sealed_on_disk(path: &str) -> bool {
    std::fs::read(path).expect("on disk").starts_with(b"NFXE")
}

#[tokio::test]
async fn a_plain_library_keeps_its_files_as_they_are() {
    let f = fixture(false).await;
    let bytes = jpeg(1);
    let work = f.upload("plain.jpg", &bytes, false).await;

    // The original is the file sent, named with its kind, nothing sealed,
    // and the library has no key to lose.
    let original = f.original_path(work).await;
    assert!(original.ends_with(".jpg"), "{original}");
    assert_eq!(std::fs::read(&original).expect("on disk"), bytes);
    assert_eq!(
        f.store.photo_library_key(f.library).await.expect("key"),
        None
    );
    assert!(!f.store.photos_key_in_use().await.expect("in use"));

    let (status, body) = f.get(&format!("/photos/assets/{work}/original")).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, bytes.as_slice())
    );
    let ranged = f
        .send(
            "GET",
            &format!("/photos/assets/{work}/original"),
            Some("bytes=100-199"),
            Vec::new(),
        )
        .await;
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        to_bytes(ranged.into_body(), usize::MAX)
            .await
            .expect("body"),
        &bytes[100..200]
    );

    // Pictures and the optimized copy are plain too.
    Deriver::new(f.ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let (status, thumb) = f.get(&format!("/photos/assets/{work}/thumb")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(&thumb[..2], [0xff, 0xd8], "a JPEG thumbnail");
    for path in f.files_of(work).await {
        assert!(!sealed_on_disk(&path), "{path} is plain");
        assert!(!path.ends_with(".sealed"), "{path}");
    }
    if writes_avif() {
        assert_eq!(Optimizer::new(f.ingest.clone()).optimize_once().await, 1);
        let copy = f
            .store
            .photo_files(work)
            .await
            .expect("files")
            .into_iter()
            .find(|file| file.origin == noflex_storage::PhotoFileOrigin::Optimized)
            .expect("a copy");
        assert!(copy.path.ends_with(".avif"), "{}", copy.path);
        let on_disk = std::fs::read(&copy.path).expect("copy");
        assert_eq!(&on_disk[4..12], b"ftypavif", "the copy is an AVIF as it is");
    }

    // A Live Photo pairs and plays from plain files.
    let clip = f
        .upload("IMG_0007.MOV", &live_clip("PLAIN-0007"), false)
        .await;
    let still = f
        .upload("IMG_0007.JPG", &live_still("PLAIN-0007"), false)
        .await;
    assert!(
        f.store
            .get_photo_asset(clip)
            .await
            .expect("asset")
            .is_none(),
        "the clip joined its still"
    );
    let (status, motion) = f.get(&format!("/photos/assets/{still}/motion")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(motion, live_clip("PLAIN-0007"));

    // A zip carries the files as sent.
    let prepared = f
        .data(&format!(
            r#"mutation {{ preparePhotoDownload(workIds: ["{work}"]) {{ url count }} }}"#
        ))
        .await;
    let url = prepared["preparePhotoDownload"]["url"]
        .as_str()
        .expect("url");
    let (status, zipped) = f.get(url).await;
    assert_eq!(status, StatusCode::OK);
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(zipped)).expect("a zip");
    let mut entry = Vec::new();
    zip.by_index(0)
        .expect("entry")
        .read_to_end(&mut entry)
        .expect("read");
    assert_eq!(entry, bytes);

    // In the Locked Folder it's sealed under the folder's key, whatever the
    // library does, and out again it's plain.
    f.data(r#"mutation { setUpLockedFolder(passphrase: "correct horse") { setUp } }"#)
        .await;
    let before = f.files_of(work).await;
    f.data(&format!(
        r#"mutation {{ movePhotosToLockedFolder(workIds: ["{work}"]) }}"#
    ))
    .await;
    let locked = f.files_of(work).await;
    assert!(locked.iter().all(|path| path.ends_with(".locked")));
    assert!(locked.iter().all(|path| sealed_on_disk(path)));
    f.vault.remove_orphaned_files().await;
    for path in &before {
        assert!(!Path::new(path).exists(), "{path}: the plain copy is gone");
    }
    let (status, body) = f.get(&format!("/photos/assets/{work}/original")).await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, bytes.as_slice())
    );
    f.data(&format!(
        r#"mutation {{ movePhotosOutOfLockedFolder(workIds: ["{work}"]) }}"#
    ))
    .await;
    let out = f.original_path(work).await;
    assert!(out.ends_with(".jpg"), "{out}");
    assert_eq!(std::fs::read(&out).expect("on disk"), bytes);
    assert!(
        f.store.photos_key_in_use().await.expect("in use"),
        "the Locked Folder's passphrase still needs it"
    );
}

#[tokio::test]
async fn a_library_converts_both_ways_and_carries_on_after_a_stop() {
    let f = fixture(false).await;
    let mut works = Vec::new();
    let mut sent = Vec::new();
    for seed in 0..4 {
        let bytes = jpeg(10 + seed);
        let work = f.upload(&format!("{seed}.jpg"), &bytes, false).await;
        sent.push((work, bytes));
        works.push(work);
    }
    Deriver::new(f.ingest.clone(), "ffmpeg".into())
        .run_once()
        .await;
    let before = f.plaintexts(&works).await;
    assert!(before.len() > works.len(), "pictures were made");
    assert!(f.conversion().await["conversion"].is_null());

    // Encrypt it, and stop after two photos.
    f.data(
        r#"mutation { updatePhotoLibrary(input: { defaultFidelity: OPTIMIZED,
            pregeneratePreviews: true, encrypted: true }) { encrypted } }"#,
    )
    .await;
    let total = before.len() as u64;
    assert_eq!(
        f.conversion().await["conversion"],
        serde_json::json!({ "total": total, "remaining": total })
    );
    let converter = Converter::new(f.ingest.clone(), f.wake.clone());
    assert_eq!(converter.run_once(Some(2)).await.assets, 2);
    let partway = f.conversion().await["conversion"]["remaining"]
        .as_u64()
        .expect("some left");
    assert!(partway > 0 && partway < total, "{partway} of {total}");
    // Mid-way, every photo still reads, sealed or not.
    assert_eq!(f.plaintexts(&works).await, before);
    for (work, bytes) in &sent {
        assert_eq!(
            f.get(&format!("/photos/assets/{work}/original")).await.1,
            *bytes
        );
    }
    // A photo sent meanwhile arrives sealed.
    let late = jpeg(99);
    let late_work = f.upload("late.jpg", &late, false).await;
    assert!(sealed_on_disk(&f.original_path(late_work).await));

    // A new converter, as after a restart, finishes the job.
    let converted = Converter::new(f.ingest.clone(), f.wake.clone())
        .run_once(None)
        .await;
    assert_eq!((converted.failed, converted.waiting), (0, false));
    assert!(f.conversion().await["conversion"].is_null());
    let old: Vec<String> = f.store.photo_file_removals(1000).await.expect("queued");
    assert!(!old.is_empty(), "what was replaced is queued to go");
    f.vault.remove_orphaned_files().await;
    for path in &old {
        assert!(!Path::new(path).exists(), "{path}");
    }
    for &work in &works {
        for path in f.files_of(work).await {
            assert!(path.ends_with(".sealed"), "{path}");
            assert!(sealed_on_disk(&path), "{path}");
        }
    }
    assert_eq!(f.plaintexts(&works).await, before);
    assert!(f.store.photos_key_in_use().await.expect("in use"));

    // And back, stopping after one this time.
    f.data(
        r#"mutation { updatePhotoLibrary(input: { defaultFidelity: OPTIMIZED,
            pregeneratePreviews: true, encrypted: false }) { encrypted } }"#,
    )
    .await;
    assert_eq!(converter.run_once(Some(1)).await.assets, 1);
    assert!(
        f.store
            .photo_library_key(f.library)
            .await
            .expect("key")
            .is_some(),
        "the key stays while anything is sealed under it"
    );
    assert_eq!(f.plaintexts(&works).await, before);
    converter.run_once(None).await;
    assert!(f.conversion().await["conversion"].is_null());
    assert_eq!(f.plaintexts(&works).await, before);
    for (work, bytes) in &sent {
        let path = f.original_path(*work).await;
        assert!(path.ends_with(".jpg"), "{path}");
        assert_eq!(std::fs::read(&path).expect("on disk"), *bytes);
    }
    assert_eq!(
        std::fs::read(f.original_path(late_work).await).expect("on disk"),
        late
    );
    assert_eq!(
        f.store.photo_library_key(f.library).await.expect("key"),
        None,
        "nothing needs the key once nothing is sealed under it"
    );
    assert!(!f.store.photos_key_in_use().await.expect("in use"));
}
