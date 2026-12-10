// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use noflex_auth::{JwtConfig, issue_jwt};
use noflex_core::{LibraryId, MediaFileId, SessionId, UserId, UserRole, WorkId};
use noflex_server::photos::{
    Deriver, Ingest, PhotoKeyError, PhotoKeys, PhotoRouteState, routes, shared_routes,
};
use noflex_storage::{
    Library, LibraryKind, PhotoFidelity, PhotoLibrary, PhotoMedia, PhotoUpload, Storage,
    UploadStart,
    domain::{Session, User},
};
use noflex_storage_turso::TursoStore;
use sha2::{Digest as _, Sha256};
use time::OffsetDateTime;
use tower::ServiceExt;

const JWT_SECRET: &[u8] = b"photos-acceptance-tests-key-32bytes";

pub(crate) fn jwt() -> Arc<JwtConfig> {
    Arc::new(JwtConfig::dev(JWT_SECRET).expect("JWT config"))
}

pub(crate) fn user(name: &str, admin: bool) -> User {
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

pub(crate) fn bearer(user: &User) -> String {
    let session = SessionId::from_uuid(user.id.into_uuid());
    format!(
        "Bearer {}",
        issue_jwt(&jwt(), user.id, user.is_admin, session).expect("jwt")
    )
}

pub(crate) struct Fixture {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) store: Arc<dyn Storage>,
    pub(crate) app: Router,
    pub(crate) owner: User,
    pub(crate) other: User,
    pub(crate) admin: User,
    pub(crate) library: LibraryId,
}

pub(crate) async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let store: Arc<dyn Storage> = Arc::new(store);
    let (owner, other, admin) = (
        user("owner", false),
        user("other", false),
        user("admin", true),
    );
    let now = OffsetDateTime::now_utc();
    for user in [&owner, &other, &admin] {
        store.upsert_user(user).await.expect("user");
        store
            .create_session(&Session {
                id: SessionId::from_uuid(user.id.into_uuid()),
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
                created_at: now,
                saver_format: noflex_storage::PhotoImageFormat::Avif,
                saver_max_megapixels: Some(noflex_storage::DEFAULT_SAVER_MEGAPIXELS),
                video_encoding: None,
                video_effort: Default::default(),
            },
        )
        .await
        .expect("library");
    let app = app(&dir, &store).await;
    Fixture {
        dir,
        store,
        app,
        owner,
        other,
        admin,
        library: library.id,
    }
}

async fn app(dir: &tempfile::TempDir, store: &Arc<dyn Storage>) -> Router {
    let keys = Arc::new(
        PhotoKeys::open(dir.path(), store.clone())
            .await
            .expect("keys"),
    );
    let ingest = Arc::new(Ingest::new(store.clone(), keys, dir.path().join("photos")));
    let state = PhotoRouteState::new(store.clone(), jwt(), ingest);
    routes(state.clone()).merge(shared_routes(state))
}

/// A PNG of noise, several segments long once sealed.
pub(super) fn noise_png() -> Vec<u8> {
    let mut seed = 0x2545_F491_u32;
    let image = image::RgbImage::from_fn(300, 300, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [r, g, b, _] = seed.to_le_bytes();
        image::Rgb([r, g, b])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut out, image::ImageFormat::Png)
        .expect("png");
    out.into_inner()
}

pub(crate) async fn begin(f: &Fixture, bytes: &[u8], checksum: Option<String>) -> PhotoUpload {
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: "noise.png".into(),
        size_bytes: bytes.len() as u64,
        checksum: checksum.unwrap_or_else(|| hex::encode(Sha256::digest(bytes))),
        device_asset_id: Some("phone-1".into()),
        fidelity: None,
        taken_at_hint: Some(time::macros::datetime!(2026-08-01 12:00 UTC)),
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    match f
        .store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin")
    {
        UploadStart::New(upload) => upload,
        other => panic!("expected a new upload, got {other:?}"),
    }
}

pub(super) async fn send(
    f: &Fixture,
    who: &User,
    method: &str,
    uri: &str,
    range: Option<String>,
    body: Vec<u8>,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, bearer(who));
    if let Some(range) = range {
        request = request.header(
            if method == "GET" {
                header::RANGE
            } else {
                header::CONTENT_RANGE
            },
            range,
        );
    }
    f.app
        .clone()
        .oneshot(request.body(Body::from(body)).expect("request"))
        .await
        .expect("response")
}

fn offset(response: &axum::response::Response) -> u64 {
    response.headers()["upload-offset"]
        .to_str()
        .expect("offset")
        .parse()
        .expect("number")
}

#[tokio::test]
async fn an_interrupted_upload_resumes_lands_sealed_and_serves_ranges() {
    let f = fixture().await;
    let png = noise_png();
    assert!(png.len() > 3 * noflex_crypto::SEGMENT_LEN);
    let upload = begin(&f, &png, None).await;
    let uri = format!("/photos/uploads/{}", upload.id);

    // Someone else can't send it, or ask how far it's got.
    let refused = send(&f, &f.other, "PUT", &uri, None, png.clone()).await;
    assert_eq!(refused.status(), StatusCode::NOT_FOUND);

    // The first PUT stops two and a half segments in.
    let cut = 2 * noflex_crypto::SEGMENT_LEN + noflex_crypto::SEGMENT_LEN / 2;
    let partial = send(&f, &f.owner, "PUT", &uri, None, png[..cut].to_vec()).await;
    assert_eq!(partial.status(), StatusCode::ACCEPTED);
    let sealed = offset(&partial);
    assert_eq!(sealed, 2 * noflex_crypto::SEGMENT_LEN as u64);
    let head = send(&f, &f.owner, "HEAD", &uri, None, Vec::new()).await;
    assert_eq!(offset(&head), sealed);

    // Carrying on from past what's sealed is refused with where to start.
    let ahead = send(
        &f,
        &f.owner,
        "PUT",
        &uri,
        Some(format!("bytes {cut}-*/{}", png.len())),
        png[cut..].to_vec(),
    )
    .await;
    assert_eq!(ahead.status(), StatusCode::CONFLICT);
    assert_eq!(offset(&ahead), sealed);

    // Resending from before the offset is fine: the overlap is skipped.
    let from = sealed as usize - 1000;
    let done = send(
        &f,
        &f.owner,
        "PUT",
        &uri,
        Some(format!("bytes {from}-*/{}", png.len())),
        png[from..].to_vec(),
    )
    .await;
    assert_eq!(done.status(), StatusCode::CREATED);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(done.into_body(), usize::MAX).await.expect("body"))
            .expect("json");
    let work = WorkId::from_uuid(
        uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"),
    );

    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("landed");
    assert_eq!(asset.media, PhotoMedia::Still);
    assert_eq!((asset.width, asset.height), (Some(300), Some(300)));
    assert_eq!(
        asset.taken_at,
        time::macros::datetime!(2026-08-01 12:00 UTC)
    );
    assert_eq!(asset.fidelity, PhotoFidelity::Optimized);
    assert_eq!(asset.device_asset_id.as_deref(), Some("phone-1"));
    assert_eq!(
        f.store.get_photo_upload(upload.id).await.expect("get"),
        None
    );
    let usage = f.store.photo_usage(f.library).await.expect("usage");
    assert_eq!(
        (usage.stored_bytes, usage.reserved_bytes),
        (png.len() as u64, 0)
    );

    // Nothing landed in the clear.
    let media = f
        .store
        .media_file_by_id(upload.id)
        .await
        .expect("media")
        .expect("file");
    let on_disk = std::fs::read(&media.path).expect("sealed file");
    assert!(
        !on_disk.windows(64).any(|w| w == &png[1000..1064]),
        "the stored file is sealed"
    );
    assert!(
        media
            .path
            .starts_with(&f.dir.path().join("photos").to_string_lossy().into_owned())
    );

    let original = format!("/photos/assets/{work}/original");
    let whole = send(&f, &f.owner, "GET", &original, None, Vec::new()).await;
    assert_eq!(whole.status(), StatusCode::OK);
    assert_eq!(whole.headers()[header::CONTENT_TYPE], "image/png");
    assert_eq!(
        to_bytes(whole.into_body(), usize::MAX).await.expect("body"),
        png.as_slice()
    );
    let start = noflex_crypto::SEGMENT_LEN - 5;
    let ranged = send(
        &f,
        &f.owner,
        "GET",
        &original,
        Some(format!("bytes={start}-{}", start + 9)),
        Vec::new(),
    )
    .await;
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        to_bytes(ranged.into_body(), usize::MAX)
            .await
            .expect("body"),
        &png[start..start + 10]
    );
    for stranger in [&f.other, &f.admin] {
        let refused = send(&f, stranger, "GET", &original, None, Vec::new()).await;
        assert_eq!(
            refused.status(),
            StatusCode::NOT_FOUND,
            "{}",
            stranger.username
        );
    }

    // A landed upload is gone; sending it again finds nothing.
    let again = send(&f, &f.owner, "PUT", &uri, None, png.clone()).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_upload_torn_past_its_segments_carries_on_from_the_last_that_opens() {
    let f = fixture().await;
    let png = noise_png();
    let upload = begin(&f, &png, None).await;
    let uri = format!("/photos/uploads/{}", upload.id);
    let two = 2 * noflex_crypto::SEGMENT_LEN;
    let sent = send(
        &f,
        &f.owner,
        "PUT",
        &uri,
        Some(format!("bytes 0-{}/{}", two + 99, png.len())),
        png[..two + 100].to_vec(),
    )
    .await;
    assert_eq!(sent.status(), StatusCode::ACCEPTED);
    assert_eq!(offset(&sent), two as u64);
    // A write torn by a crash leaves what looks, by its length, like a
    // whole third segment.
    let path = f
        .dir
        .path()
        .join("photos")
        .join(".uploads")
        .join(format!("{}.sealed", upload.id));
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("sealed upload");
    std::io::Write::write_all(&mut file, &vec![0xEE; noflex_crypto::SEGMENT_LEN + 300])
        .expect("tear");
    let asked = send(&f, &f.owner, "HEAD", &uri, None, Vec::new()).await;
    let three = 3 * noflex_crypto::SEGMENT_LEN;
    assert_eq!(offset(&asked), three as u64, "the length alone says three");
    // Opening it finds the third doesn't authenticate.
    let ahead = send(
        &f,
        &f.owner,
        "PUT",
        &uri,
        Some(format!("bytes {three}-*/{}", png.len())),
        png[three..].to_vec(),
    )
    .await;
    assert_eq!(ahead.status(), StatusCode::CONFLICT);
    assert_eq!(offset(&ahead), two as u64);
    let landed = send(
        &f,
        &f.owner,
        "PUT",
        &uri,
        Some(format!("bytes {two}-*/{}", png.len())),
        png[two..].to_vec(),
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn an_upload_that_isnt_what_it_declared_is_dropped() {
    let f = fixture().await;
    let png = noise_png();
    let upload = begin(&f, &png, Some("ab".repeat(32))).await;
    let uri = format!("/photos/uploads/{}", upload.id);
    let response = send(&f, &f.owner, "PUT", &uri, None, png.clone()).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        f.store.get_photo_upload(upload.id).await.expect("get"),
        None
    );
    assert_eq!(
        f.store.photo_usage(f.library).await.expect("usage").total(),
        0
    );

    let upload = begin(&f, &png, None).await;
    let uri = format!("/photos/uploads/{}", upload.id);
    let mut longer = png.clone();
    longer.extend_from_slice(b"and then some");
    let response = send(&f, &f.owner, "PUT", &uri, None, longer).await;
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(
        f.store.get_photo_upload(upload.id).await.expect("get"),
        None
    );
}

#[tokio::test]
async fn a_server_wont_start_without_the_key_its_photos_need() {
    let f = fixture().await;
    let png = noise_png();
    let upload = begin(&f, &png, None).await;
    let uri = format!("/photos/uploads/{}", upload.id);
    assert_eq!(
        send(&f, &f.owner, "PUT", &uri, None, png).await.status(),
        StatusCode::CREATED
    );
    let key = f.dir.path().join(noflex_server::photos::KEY_FILE);
    assert!(key.exists(), "the key is made when first needed");
    std::fs::remove_file(&key).expect("lose the key");
    assert!(matches!(
        PhotoKeys::open(f.dir.path(), f.store.clone()).await,
        Err(PhotoKeyError::Missing { .. })
    ));
}

#[tokio::test]
async fn landed_photos_get_a_thumbnail_a_preview_and_a_hash() {
    let f = fixture().await;
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    let ingest = Arc::new(Ingest::new(
        f.store.clone(),
        keys,
        f.dir.path().join("photos"),
    ));
    let png = noise_png();
    let upload = begin(&f, &png, None).await;
    let landed = send(
        &f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", upload.id),
        None,
        png,
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
    let body: serde_json::Value = serde_json::from_slice(
        &to_bytes(landed.into_body(), usize::MAX)
            .await
            .expect("body"),
    )
    .expect("json");
    let work = WorkId::from_uuid(
        uuid::Uuid::parse_str(body["workId"].as_str().expect("id")).expect("uuid"),
    );

    let thumb = format!("/photos/assets/{work}/thumb");
    assert_eq!(
        send(&f, &f.owner, "GET", &thumb, None, Vec::new())
            .await
            .status(),
        StatusCode::NOT_FOUND,
        "nothing to show before it's made"
    );
    let deriver = Deriver::new(ingest, "/bin/false".into());
    assert_eq!(deriver.run_once().await, 1);
    let asset = f
        .store
        .get_photo_asset(work)
        .await
        .expect("asset")
        .expect("there");
    assert!(asset.thumbhash.is_some());

    let served = send(&f, &f.owner, "GET", &thumb, None, Vec::new()).await;
    assert_eq!(served.status(), StatusCode::OK);
    assert_eq!(served.headers()[header::CONTENT_TYPE], "image/jpeg");
    let jpeg = to_bytes(served.into_body(), usize::MAX)
        .await
        .expect("body");
    let decoded =
        image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).expect("jpeg");
    assert_eq!((decoded.width(), decoded.height()), (300, 300));
    let preview = send(
        &f,
        &f.owner,
        "GET",
        &format!("/photos/assets/{work}/preview"),
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(preview.status(), StatusCode::OK);
    for stranger in [&f.other, &f.admin] {
        assert_eq!(
            send(&f, stranger, "GET", &thumb, None, Vec::new())
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        send(
            &f,
            &f.owner,
            "GET",
            &format!("/photos/assets/{work}/secrets"),
            None,
            Vec::new()
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );

    // A still nothing can read is set aside, not tried forever.
    let mut junk = b"\0\0\0\x18ftypheic\0\0\0\0mif1heic".to_vec();
    junk.extend((0..5000u32).map(|i| (i * 7 % 251) as u8));
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: "broken.heic".into(),
        size_bytes: junk.len() as u64,
        checksum: hex::encode(Sha256::digest(&junk)),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: None,
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    f.store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let landed = send(
        &f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", upload.id),
        None,
        junk,
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
    assert_eq!(deriver.run_once().await, 1);
    assert_eq!(deriver.run_once().await, 0, "it isn't tried again");
}

/// HEIC and AVIF go through ffmpeg, handed the bytes in memory. Skipped where
/// there's no ffmpeg that writes AVIF to make the fixture with.
#[tokio::test]
async fn pictures_only_ffmpeg_reads_are_decoded_from_memory() {
    let dir = tempfile::tempdir().expect("tempdir");
    let png = dir.path().join("in.png");
    std::fs::write(&png, noise_png()).expect("png");
    let avif = dir.path().join("out.avif");
    let made = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(&png)
        .args(["-c:v", "libsvtav1", "-pix_fmt", "yuv420p", "-frames:v", "1"])
        .arg(&avif)
        .status();
    if !made.is_ok_and(|status| status.success()) {
        eprintln!("skipped: no ffmpeg that writes AVIF");
        return;
    }
    let f = fixture().await;
    let bytes = std::fs::read(&avif).expect("avif");
    let upload = PhotoUpload {
        id: MediaFileId::new(),
        library_id: f.library,
        file_name: "noise.avif".into(),
        size_bytes: bytes.len() as u64,
        checksum: hex::encode(Sha256::digest(&bytes)),
        device_asset_id: None,
        fidelity: None,
        taken_at_hint: None,
        created_at: OffsetDateTime::now_utc(),
        locked: false,
        sealed: true,
        restores: None,
    };
    f.store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let landed = send(
        &f,
        &f.owner,
        "PUT",
        &format!("/photos/uploads/{}", upload.id),
        None,
        bytes,
    )
    .await;
    assert_eq!(landed.status(), StatusCode::CREATED);
    let keys = Arc::new(
        PhotoKeys::open(f.dir.path(), f.store.clone())
            .await
            .expect("keys"),
    );
    let ingest = Arc::new(Ingest::new(
        f.store.clone(),
        keys,
        f.dir.path().join("photos"),
    ));
    let deriver = Deriver::new(ingest, "ffmpeg".into());
    assert_eq!(deriver.run_once().await, 1);
    let work = f
        .store
        .work_for_media_file(upload.id)
        .await
        .expect("work")
        .expect("there");
    let thumb = f
        .store
        .photo_derivative(
            work.id,
            noflex_storage::PhotoDerivativeKind::Thumb,
            noflex_storage::PhotoImageFormat::Jpeg,
        )
        .await
        .expect("thumb")
        .expect("made from ffmpeg's frame");
    assert_eq!((thumb.width, thumb.height), (300, 300));
}
