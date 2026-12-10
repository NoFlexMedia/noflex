// SPDX-License-Identifier: AGPL-3.0-only

//! What leaves the server of where photos were taken and what they say
//! about themselves: shares without location, downloads that strip it, and
//! a whole library exported and imported back.

use std::{collections::BTreeMap, io::Read as _, sync::Arc};

use async_graphql::Request as GraphqlRequest;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode, header},
};
use noflex_auth::{JwtConfig, issue_jwt};
use noflex_core::{AlbumId, LibraryId, SessionId, UserId, UserRole, WorkId};
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_plugin_host::{BackgroundTaskHandle, BackgroundTaskKind};
use noflex_server::photos::{EditRenderer, Ingest, PhotoKeys, PhotoRouteState, PhotoVault, routes};
use noflex_storage::{
    AlbumMember, AlbumRole, CallerSession, Library, LibraryKind, PhotoAlbum, PhotoFidelity,
    PhotoLibrary, RequestUser, Storage,
    domain::{Session, User},
};
use noflex_storage_turso::TursoStore;
use serde_json::Value;
use time::OffsetDateTime;
use tower::ServiceExt;

const JWT_SECRET: &[u8] = b"photo-privacy-acceptance-test-key32";

fn jwt() -> Arc<JwtConfig> {
    Arc::new(JwtConfig::dev(JWT_SECRET).expect("JWT config"))
}

#[derive(Clone, Copy)]
struct Seat {
    user: UserId,
    session: SessionId,
}

struct Fixture {
    _dir: tempfile::TempDir,
    store: Arc<dyn Storage>,
    app: Router,
    schema: NoflexSchema,
    vault: Arc<PhotoVault>,
    ingest: Arc<Ingest>,
    owner: Seat,
    member: Seat,
    /// Another user with an empty library of their own.
    restorer: Seat,
}

/// A user, with a Photos library when `library` says whether it's encrypted.
async fn person(store: &Arc<dyn Storage>, name: &str, library: Option<bool>) -> Seat {
    let now = OffsetDateTime::now_utc();
    let user = User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: String::new(),
        is_admin: false,
        role: UserRole::User,
        created_at: now,
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    };
    store.upsert_user(&user).await.expect("user");
    if let Some(encrypted) = library {
        let library = Library {
            id: LibraryId::new(),
            name: format!("{name}'s Photos"),
            kind: LibraryKind::Photos,
            paths: Vec::new(),
            ..Default::default()
        };
        store
            .create_photo_library(
                &library,
                &PhotoLibrary {
                    library_id: library.id,
                    owner_id: user.id,
                    default_fidelity: PhotoFidelity::Original,
                    original_grace_days: None,
                    pregenerate_previews: true,
                    encrypted,
                    created_at: now,
                    saver_format: noflex_storage::PhotoImageFormat::Avif,
                    saver_max_megapixels: Some(noflex_storage::DEFAULT_SAVER_MEGAPIXELS),
                    video_encoding: None,
                    video_effort: Default::default(),
                },
            )
            .await
            .expect("library");
    }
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
        session,
    }
}

/// Its owner's library encrypted or not, as `encrypted` says.
async fn fixture(encrypted: bool) -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = TursoStore::open_temp().await.expect("store");
    store.migrate().await.expect("migrate");
    let store: Arc<dyn Storage> = Arc::new(store);
    let owner = person(&store, "owner", Some(encrypted)).await;
    let member = person(&store, "member", None).await;
    let restorer = person(&store, "restorer", Some(!encrypted)).await;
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
        _dir: dir,
        store,
        app,
        schema,
        vault,
        ingest,
        owner,
        member,
        restorer,
    }
}

impl Fixture {
    async fn data(&self, who: Seat, query: &str) -> Value {
        let request = GraphqlRequest::new(query)
            .data(noflex_auth::Principal {
                user_id: who.user,
                is_admin: false,
                session_id: Some(who.session),
            })
            .data(RequestUser {
                user_id: who.user,
                is_admin: false,
            })
            .data(CallerSession(who.session));
        let response = self.schema.execute(request).await;
        assert!(response.errors.is_empty(), "{query}: {:?}", response.errors);
        response.data.into_json().expect("json")
    }

    async fn send(
        &self,
        who: Seat,
        method: &str,
        uri: &str,
        range: Option<&str>,
        body: Vec<u8>,
    ) -> axum::response::Response {
        let token = issue_jwt(&jwt(), who.user, false, who.session).expect("jwt");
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

    async fn get(&self, who: Seat, uri: &str) -> (StatusCode, Vec<u8>) {
        let response = self.send(who, "GET", uri, None, Vec::new()).await;
        let status = response.status();
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        (status, body.to_vec())
    }

    async fn upload(&self, who: Seat, name: &str, bytes: &[u8]) -> WorkId {
        use sha2::Digest as _;
        let data = self
            .data(
                who,
                &format!(
                    r#"mutation {{ beginPhotoUpload(input: {{ fileName: "{name}", sizeBytes: {},
                        sha256: "{}" }}) {{ status url }} }}"#,
                    bytes.len(),
                    hex::encode(sha2::Sha256::digest(bytes)),
                ),
            )
            .await;
        let url = data["beginPhotoUpload"]["url"].as_str().expect("url");
        let response = self.send(who, "PUT", url, None, bytes.to_vec()).await;
        assert_eq!(response.status(), StatusCode::CREATED);
        let body = to_bytes(response.into_body(), usize::MAX)
            .await
            .expect("body");
        let landed: Value = serde_json::from_slice(&body).expect("json");
        WorkId::from_uuid(
            landed["workId"]
                .as_str()
                .expect("work")
                .parse()
                .expect("id"),
        )
    }

    /// `work`'s original as `who` downloads it, asking `strip` of it.
    async fn original(&self, who: Seat, work: WorkId, strip: &str) -> (StatusCode, Vec<u8>) {
        let query = format!(r#"{{ photoAsset(workId: "{work}") {{ originalUrl }} }}"#);
        let url = self.data(who, &query).await["photoAsset"]["originalUrl"]
            .as_str()
            .expect("an original")
            .to_string();
        let joint = if url.contains('?') { '&' } else { '?' };
        self.get(who, &format!("{url}{joint}strip={strip}")).await
    }

    async fn zip(&self, who: Seat, prepare: &str) -> BTreeMap<String, Vec<u8>> {
        let prepared = self
            .data(
                who,
                &format!("mutation {{ preparePhotoDownload({prepare}) {{ url count }} }}"),
            )
            .await;
        let url = prepared["preparePhotoDownload"]["url"]
            .as_str()
            .expect("url");
        let response = self.send(who, "GET", url, None, Vec::new()).await;
        assert_eq!(response.status(), StatusCode::OK);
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
        let mut found = BTreeMap::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).expect("entry");
            let mut read = Vec::new();
            entry.read_to_end(&mut read).expect("read");
            found.insert(entry.name().expect("name").to_string(), read);
        }
        found
    }
}

/// A small JPEG with EXIF saying it was taken at 48.85° N, 2.35° E with a
/// camera called `Cam`.
fn jpeg_at_paris(seed: u8) -> Vec<u8> {
    let image = image::RgbImage::from_fn(48, 32, |x, y| {
        image::Rgb([seed, (x * 5) as u8, (y * 7) as u8])
    });
    let mut plain = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut plain, image::ImageFormat::Jpeg)
        .expect("jpeg");
    let plain = plain.into_inner();
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        let mut out = tag.to_be_bytes().to_vec();
        out.extend_from_slice(&kind.to_be_bytes());
        out.extend_from_slice(&count.to_be_bytes());
        out.extend_from_slice(&value);
        out
    };
    let rationals = |values: [u32; 3]| {
        values
            .iter()
            .flat_map(|v| [v.to_be_bytes(), 1u32.to_be_bytes()].concat())
            .collect::<Vec<u8>>()
    };
    let mut tiff = b"MM\0*\0\0\0\x08".to_vec();
    tiff.extend_from_slice(&2u16.to_be_bytes());
    tiff.extend(entry(0x010F, 2, 4, *b"Cam\0"));
    tiff.extend(entry(0x8825, 4, 1, 38u32.to_be_bytes()));
    tiff.extend_from_slice(&0u32.to_be_bytes());
    tiff.extend_from_slice(&4u16.to_be_bytes());
    tiff.extend(entry(1, 2, 2, *b"N\0\0\0"));
    tiff.extend(entry(2, 5, 3, 92u32.to_be_bytes()));
    tiff.extend(entry(3, 2, 2, *b"E\0\0\0"));
    tiff.extend(entry(4, 5, 3, 116u32.to_be_bytes()));
    tiff.extend_from_slice(&0u32.to_be_bytes());
    assert_eq!(tiff.len(), 92);
    tiff.extend(rationals([48, 51, 0]));
    tiff.extend(rationals([2, 21, 0]));
    let mut out = plain[..2].to_vec();
    out.extend_from_slice(&[0xFF, 0xE1]);
    out.extend_from_slice(&(2 + 6 + tiff.len() as u16).to_be_bytes());
    out.extend_from_slice(b"Exif\0\0");
    out.extend_from_slice(&tiff);
    out.extend_from_slice(&plain[2..]);
    out
}

fn place(bytes: &[u8]) -> Option<(f64, f64)> {
    noflex_photos::read_still(bytes).location.map(|p| {
        (
            (p.latitude * 100.0).round() / 100.0,
            (p.longitude * 100.0).round() / 100.0,
        )
    })
}

#[tokio::test]
async fn a_member_gets_no_location_until_the_album_shares_it() {
    for encrypted in [true, false] {
        member_sees_location_only_when_shared(encrypted).await;
    }
}

async fn member_sees_location_only_when_shared(encrypted: bool) {
    let f = fixture(encrypted).await;
    let bytes = jpeg_at_paris(30);
    assert_eq!(place(&bytes), Some((48.85, 2.35)), "the fixture says where");
    let work = f.upload(f.owner, "paris.jpg", &bytes).await;
    let now = OffsetDateTime::now_utc();
    let album = AlbumId::new();
    f.store
        .create_photo_album(&PhotoAlbum {
            id: album,
            owner_id: f.owner.user,
            title: "Paris".into(),
            description: None,
            cover_work_id: None,
            fidelity: None,
            created_at: now,
            updated_at: now,
            item_count: 0,
            member_count: 0,
        })
        .await
        .expect("album");
    f.store
        .add_photo_album_items(album, f.owner.user, &[work], now)
        .await
        .expect("add");
    f.store
        .set_photo_album_member(&AlbumMember {
            album_id: album,
            user_id: f.member.user,
            role: AlbumRole::Viewer,
            added_at: now,
        })
        .await
        .expect("member");
    let location = format!(r#"{{ photoAsset(workId: "{work}") {{ location {{ latitude }} }} }}"#);

    // The owner sees theirs as it is.
    assert_eq!(
        f.data(f.owner, &location).await["photoAsset"]["location"]["latitude"]
            .as_f64()
            .map(|l| (l * 100.0).round() / 100.0),
        Some(48.85)
    );
    assert_eq!(f.original(f.owner, work, "none").await.1, bytes);

    // A member doesn't, in the API or in the bytes, which keep their length
    // and so their ranges.
    assert!(f.data(f.member, &location).await["photoAsset"]["location"].is_null());
    let (status, cleaned) = f.original(f.member, work, "none").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cleaned.len(), bytes.len());
    assert_eq!(place(&cleaned), None);
    assert!(image::load_from_memory(&cleaned).is_ok(), "still a picture");
    let url = f
        .data(
            f.member,
            &format!(r#"{{ photoAsset(workId: "{work}") {{ originalUrl }} }}"#),
        )
        .await["photoAsset"]["originalUrl"]
        .as_str()
        .expect("url")
        .to_string();
    let ranged = f
        .send(f.member, "GET", &url, Some("bytes=0-99"), Vec::new())
        .await;
    assert_eq!(ranged.status(), StatusCode::PARTIAL_CONTENT);
    // Kept apart from the copy with location, so a share that stops
    // showing it never revalidates one kept from before.
    let as_owner = f.send(f.owner, "GET", &url, None, Vec::new()).await;
    assert_ne!(
        ranged.headers().get(header::ETAG),
        as_owner.headers().get(header::ETAG)
    );
    let part = to_bytes(ranged.into_body(), usize::MAX)
        .await
        .expect("part");
    assert_eq!(&part[..], &cleaned[..100]);
    let zipped = f.zip(f.member, &format!(r#"workIds: ["{work}"]"#)).await;
    assert_eq!(zipped.len(), 1);
    assert!(zipped.values().all(|file| place(file).is_none()));

    // Shared with location, they get it; asking to leave it out still does.
    f.data(
        f.owner,
        &format!(
            r#"mutation {{ setPhotoAlbumShareLocation(id: "{album}", shareLocation: true) {{ shareLocation }} }}"#
        ),
    )
    .await;
    assert!(!f.data(f.member, &location).await["photoAsset"]["location"].is_null());
    assert_eq!(f.original(f.member, work, "none").await.1, bytes);
    assert_eq!(place(&f.original(f.member, work, "location").await.1), None);

    // Everything else goes when asked, but what showing it needs.
    let (_, bare) = f.original(f.owner, work, "all").await;
    let said = noflex_photos::read_still(&bare);
    assert_eq!((said.location, said.camera_make), (None, None));
    assert_eq!(said.width, Some(48), "its size still reads");
}

#[tokio::test]
async fn a_library_exports_and_imports_back_whole() {
    // From an encrypted library to a plain one, and back.
    for encrypted in [true, false] {
        export_and_import_back(encrypted).await;
    }
}

async fn export_and_import_back(encrypted: bool) {
    let f = fixture(encrypted).await;
    let paris = f.upload(f.owner, "IMG_1.jpg", &jpeg_at_paris(40)).await;
    let archived = f.upload(f.owner, "IMG_2.jpg", &jpeg_at_paris(41)).await;
    let plain = f.upload(f.owner, "IMG_3.jpg", &jpeg_at_paris(42)).await;
    f.data(
        f.owner,
        &format!(
            r#"mutation {{
                setPhotosFavorite(workIds: ["{paris}"], favorite: true) {{ workId }}
                setPhotosArchived(workIds: ["{archived}"], archived: true) {{ workId }}
                savePhotoEdit(workId: "{paris}", recipe: {{ rotate: 1 }}) {{ workId }}
                createPhotoAlbum(input: {{ title: "Trip", description: "Spring", workIds: ["{paris}", "{plain}"] }}) {{ id }}
            }}"#
        ),
    )
    .await;
    let (_wake, woken) = noflex_graphql::PhotoEditWake::channel();
    assert_eq!(
        EditRenderer::new(f.ingest.clone(), woken).run_once().await,
        1
    );

    let export = f.zip(f.owner, "library: true").await;
    let names: Vec<&str> = export.keys().map(String::as_str).collect();
    let year = OffsetDateTime::now_utc().year();
    let folder = format!("Photos from {year}");
    for name in [
        format!("{folder}/IMG_1.jpg"),
        format!("{folder}/IMG_1.jpg.json"),
        format!("{folder}/IMG_1 (edited).jpg"),
        format!("{folder}/IMG_2.jpg"),
        format!("{folder}/IMG_3.jpg"),
        "Trip/metadata.json".to_string(),
    ] {
        assert!(export.contains_key(&name), "{name} in {names:?}");
    }
    assert_eq!(names.len(), 8, "{names:?}");
    let sidecar: Value =
        serde_json::from_slice(&export[&format!("{folder}/IMG_1.jpg.json")]).expect("json");
    assert_eq!(sidecar["favorited"], true);
    assert_eq!(sidecar["noflex"]["albums"], serde_json::json!(["Trip"]));
    assert_eq!(sidecar["noflex"]["edit"]["rotate"], 1);
    assert_eq!(
        sidecar["noflex"]["companions"],
        serde_json::json!([{ "name": "IMG_1 (edited).jpg", "kind": "edited" }])
    );
    assert!(
        sidecar["geoData"]["latitude"].as_f64().is_some(),
        "kept by default"
    );
    assert_eq!(
        place(&export[&format!("{folder}/IMG_1.jpg")]),
        Some((48.85, 2.35)),
        "an export keeps everything unless asked"
    );

    // Leaving location out leaves it out of the files and the sidecars.
    let stripped = f.zip(f.owner, "library: true, strip: LOCATION").await;
    assert!(
        stripped
            .iter()
            .filter(|(name, _)| name.ends_with(".jpg"))
            .all(|(_, file)| place(file).is_none())
    );
    assert!(
        stripped
            .iter()
            .filter(|(name, _)| name.ends_with(".jpg.json"))
            .all(|(_, json)| !String::from_utf8_lossy(json).contains("geoData"))
    );

    // Imported into another library as a Takeout, it all comes back.
    let archive = {
        let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in &export {
            out.start_file(
                format!("Takeout/Google Photos/{name}"),
                zip::write::SimpleFileOptions::default(),
            )
            .expect("start");
            std::io::Write::write_all(&mut out, bytes).expect("write");
        }
        out.finish().expect("finish").into_inner()
    };
    let started = f
        .data(
            f.restorer,
            &format!(
                r#"mutation {{ beginTakeoutImport(archives: [{{ fileName: "export.zip", sizeBytes: {} }}]) {{ uploadUrls }} }}"#,
                archive.len()
            ),
        )
        .await;
    let url = started["beginTakeoutImport"]["uploadUrls"][0]
        .as_str()
        .expect("url")
        .to_string();
    assert_eq!(
        f.send(f.restorer, "PUT", &url, None, archive)
            .await
            .status(),
        StatusCode::CREATED
    );
    let queued = f
        .store
        .next_queued_photo_import()
        .await
        .expect("next")
        .expect("queued");
    f.vault.run_import(queued).await;
    let imports = f
        .data(f.restorer, "{ photoImports { state imported failed } }")
        .await;
    assert_eq!(
        imports["photoImports"][0],
        serde_json::json!({ "state": "DONE", "imported": 3, "failed": 0 }),
        "the edit's picture is made again, not imported"
    );

    let summary = |seat: Seat| {
        let f = &f;
        async move {
            let library = f
                .store
                .photo_library_of(seat.user)
                .await
                .expect("library")
                .expect("one");
            let albums = f.store.photo_albums_for(seat.user).await.expect("albums");
            let mut out = Vec::new();
            for asset in f
                .store
                .photo_library_assets(library.library_id)
                .await
                .expect("assets")
            {
                let title = f
                    .store
                    .get_work(asset.work_id)
                    .await
                    .expect("work")
                    .expect("one")
                    .title;
                let mut in_albums = Vec::new();
                for album in &albums {
                    let items = f
                        .store
                        .photo_month_assets(
                            seat.user,
                            noflex_storage::PhotoScope::Album(album.id),
                            &asset.taken_month,
                        )
                        .await
                        .expect("album");
                    if items.iter().any(|item| item.work_id == asset.work_id) {
                        in_albums.push((album.title.clone(), album.description.clone()));
                    }
                }
                out.push((
                    title,
                    asset.favorite,
                    asset.archived,
                    asset
                        .location
                        .map(|p| ((p.latitude * 100.0).round(), (p.longitude * 100.0).round())),
                    asset.edit.map(|edit| edit.recipe),
                    in_albums,
                    asset.taken_at.unix_timestamp(),
                ));
            }
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        }
    };
    assert_eq!(summary(f.restorer).await, summary(f.owner).await);
}
