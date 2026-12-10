// SPDX-License-Identifier: AGPL-3.0-only

use std::sync::Arc;

use async_graphql::Request;
use noflex_auth::Principal;
use noflex_core::UserId;
use noflex_graphql::{NoflexSchema, SchemaContext, build_schema};
use noflex_storage::{RequestUser, Storage, domain::User};
use noflex_storage_turso::TursoStore;
use serde_json::Value;
use time::OffsetDateTime;

pub(crate) fn user(name: &str, is_admin: bool) -> User {
    User {
        id: UserId::new(),
        username: name.into(),
        display_name: None,
        password_hash: "argon2id$placeholder".into(),
        is_admin,
        role: if is_admin {
            noflex_core::UserRole::Admin
        } else {
            noflex_core::UserRole::User
        },
        created_at: OffsetDateTime::now_utc(),
        avatar_updated_at: None,
        has_pin: false,
        browses_people: false,
    }
}

pub(crate) async fn run(
    schema: &NoflexSchema,
    user: &User,
    query: impl Into<String>,
) -> Result<Value, String> {
    let request = Request::new(query)
        .data(Principal {
            user_id: user.id,
            is_admin: user.is_admin,
            session_id: None,
        })
        .data(RequestUser {
            user_id: user.id,
            is_admin: user.is_admin,
        });
    let response = schema.execute(request).await;
    match response.errors.first() {
        Some(error) => Err(error.message.clone()),
        None => Ok(response.data.into_json().expect("json")),
    }
}

async fn schema() -> (NoflexSchema, User, User) {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    let member = user("member", false);
    store.upsert_user(&admin).await.expect("admin");
    store.upsert_user(&member).await.expect("member");
    (
        build_schema(SchemaContext::new(Arc::new(store))),
        admin,
        member,
    )
}

pub(crate) const CREATE: &str = r#"mutation { createPhotoLibrary(name: "Camera Roll") { libraryId defaultFidelity library { name kind } } }"#;

#[tokio::test]
async fn creating_a_photo_library_needs_an_administrators_leave() {
    let (schema, admin, member) = schema().await;
    let own = run(
        &schema,
        &member,
        "{ photoPolicy { canCreateLibrary } photoLibrary { libraryId } }",
    )
    .await
    .expect("own policy");
    assert_eq!(own["photoPolicy"]["canCreateLibrary"], false);
    assert!(own["photoLibrary"].is_null());
    let refused = run(&schema, &member, CREATE)
        .await
        .expect_err("no leave yet");
    assert!(refused.contains("administrator"), "{refused}");
    assert!(
        run(
            &schema,
            &member,
            format!(
                r#"{{ photoPolicy(userId: "{}") {{ canCreateLibrary }} }}"#,
                admin.id.into_uuid()
            )
        )
        .await
        .is_err(),
        "someone else's policy is for administrators"
    );

    let set = format!(
        r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, quotaBytes: 1000, allowOriginal: false, allowPregeneratedPreviews: true }}) {{ quotaBytes }} }}"#,
        member.id.into_uuid()
    );
    assert!(run(&schema, &member, &set).await.is_err(), "admin only");
    assert_eq!(
        run(&schema, &admin, &set).await.expect("set")["setPhotoPolicy"]["quotaBytes"],
        1000
    );

    let created = run(&schema, &member, CREATE).await.expect("create");
    assert_eq!(
        created["createPhotoLibrary"]["defaultFidelity"],
        "OPTIMIZED"
    );
    assert_eq!(created["createPhotoLibrary"]["library"]["kind"], "PHOTOS");
    let refused = run(&schema, &member, CREATE).await.expect_err("one each");
    assert!(refused.contains("already"), "{refused}");

    run(&schema, &admin, CREATE)
        .await
        .expect("administrators need no leave");
}

#[tokio::test]
async fn a_photo_library_is_hidden_from_administrators() {
    let (schema, admin, member) = schema().await;
    let set = format!(
        r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, allowOriginal: true, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
        member.id.into_uuid()
    );
    run(&schema, &admin, &set).await.expect("policy");
    let created = run(&schema, &member, CREATE).await.expect("create");
    let id = created["createPhotoLibrary"]["libraryId"]
        .as_str()
        .unwrap()
        .to_string();

    let ids = |data: &Value| -> Vec<String> {
        data["libraries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|library| library["id"].as_str().unwrap().to_string())
            .collect()
    };
    // Its owner reaches it through Photos, not among the server's libraries.
    let mine = run(
        &schema,
        &member,
        format!(
            r#"{{ libraries {{ id }} photoLibrary {{ libraryId }} library(id: "{id}") {{ id }} }}"#
        ),
    )
    .await
    .expect("mine");
    assert!(ids(&mine).is_empty());
    assert_eq!(mine["photoLibrary"]["libraryId"], id.as_str());
    assert_eq!(mine["library"]["id"], id.as_str());
    let admins = run(&schema, &admin, "{ libraries { id } }")
        .await
        .expect("admin's");
    assert!(!ids(&admins).contains(&id));
    let by_id = run(
        &schema,
        &admin,
        format!(r#"{{ library(id: "{id}") {{ id }} }}"#),
    )
    .await
    .expect("by id");
    assert!(by_id["library"].is_null());

    for mutation in [
        format!(r#"mutation {{ updateLibrary(id: "{id}", name: "Mine now") {{ id }} }}"#),
        format!(r#"mutation {{ deleteLibrary(id: "{id}") {{ id }} }}"#),
        format!(r#"mutation {{ updateLibraryConfig(id: "{id}", watchEnabled: true) {{ id }} }}"#),
        format!(
            r#"mutation {{ updateUser(id: "{}", libraryIds: ["{id}"]) {{ id }} }}"#,
            admin.id.into_uuid()
        ),
    ] {
        let refused = run(&schema, &admin, &mutation).await.expect_err(&mutation);
        assert!(refused.contains("not found"), "{mutation}: {refused}");
    }

    let renamed = run(
        &schema,
        &member,
        r#"mutation { renamePhotoLibrary(name: "Phone") { library { name } } updatePhotoLibrary(input: { defaultFidelity: ORIGINAL, originalGraceDays: 14, pregeneratePreviews: false }) { defaultFidelity originalGraceDays } }"#,
    )
    .await
    .expect("owner manages it");
    assert_eq!(renamed["renamePhotoLibrary"]["library"]["name"], "Phone");
    assert_eq!(renamed["updatePhotoLibrary"]["originalGraceDays"], 14);
    // The storage saver's copies: AVIF of up to 50 MP unless asked, and
    // left as they are by a save that doesn't say.
    let saver = |input: &str| {
        format!(
            r#"mutation {{ updatePhotoLibrary(input: {{ defaultFidelity: OPTIMIZED, originalGraceDays: 14, pregeneratePreviews: false{input} }}) {{ saverFormat saverMaxSize }} }}"#
        )
    };
    let unsaid = run(&schema, &member, saver("")).await.expect("saved");
    assert_eq!(unsaid["updatePhotoLibrary"]["saverFormat"], "AVIF");
    assert_eq!(unsaid["updatePhotoLibrary"]["saverMaxSize"], "MP_50");
    run(
        &schema,
        &member,
        saver(", saverFormat: JPEG, saverMaxSize: FULL"),
    )
    .await
    .expect("saved");
    let kept = run(&schema, &member, saver("")).await.expect("saved");
    assert_eq!(kept["updatePhotoLibrary"]["saverFormat"], "JPEG");
    assert_eq!(kept["updatePhotoLibrary"]["saverMaxSize"], "FULL");
    assert!(
        run(
            &schema,
            &member,
            r#"mutation { updatePhotoLibrary(input: { defaultFidelity: ORIGINAL, originalGraceDays: 4000, pregeneratePreviews: false }) { libraryId } }"#,
        )
        .await
        .is_err()
    );
}

async fn errors(
    schema: &NoflexSchema,
    user: &User,
    query: impl Into<String>,
) -> Vec<async_graphql::ServerError> {
    let request = Request::new(query)
        .data(Principal {
            user_id: user.id,
            is_admin: user.is_admin,
            session_id: None,
        })
        .data(RequestUser {
            user_id: user.id,
            is_admin: user.is_admin,
        });
    schema.execute(request).await.errors
}

fn begin(sha: &str, size: u64, name: &str) -> String {
    format!(
        r#"mutation {{ beginPhotoUpload(input: {{ fileName: "{name}", sizeBytes: {size}, sha256: "{sha}", deviceAssetId: "local-1" }}) {{ status uploadId url existing {{ workId }} }} }}"#
    )
}

#[tokio::test]
async fn beginning_an_upload_dedupes_resumes_and_holds_to_the_quota() {
    let (schema, admin, member) = schema().await;
    let refused = run(&schema, &member, begin(&"a".repeat(64), 10, "a.jpg"))
        .await
        .expect_err("no library yet");
    assert!(refused.contains("Photos library"), "{refused}");
    run(
        &schema,
        &admin,
        format!(
            r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, quotaBytes: 1000, allowOriginal: true, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
            member.id.into_uuid()
        ),
    )
    .await
    .expect("policy");
    run(&schema, &member, CREATE).await.expect("library");

    let first = run(
        &schema,
        &member,
        begin(&"a".repeat(64), 600, "IMG_0001.HEIC"),
    )
    .await
    .expect("begin");
    let started = &first["beginPhotoUpload"];
    assert_eq!(started["status"], "NEW");
    let id = started["uploadId"].as_str().expect("id").to_string();
    assert_eq!(started["url"], format!("/photos/uploads/{id}"));

    let again = run(&schema, &member, begin(&"A".repeat(64), 600, "copy.HEIC"))
        .await
        .expect("again");
    assert_eq!(again["beginPhotoUpload"]["status"], "RESUME");
    assert_eq!(again["beginPhotoUpload"]["uploadId"], id.as_str());

    let over = errors(&schema, &member, begin(&"b".repeat(64), 500, "big.mp4")).await;
    let extensions = over[0].extensions.as_ref().expect("code");
    assert_eq!(
        extensions.get("code"),
        Some(&async_graphql::Value::from("PHOTO_QUOTA_EXCEEDED"))
    );
    assert_eq!(
        extensions.get("usedBytes"),
        Some(&async_graphql::Value::from(600))
    );

    for (sha, size, name) in [
        ("xyz".to_string(), 10, "a.jpg"),
        ("c".repeat(64), 0, "a.jpg"),
        ("c".repeat(64), 10, "notes.txt"),
        ("c".repeat(64), 10, "../a.jpg"),
    ] {
        assert!(
            run(&schema, &member, begin(&sha, size, name))
                .await
                .is_err(),
            "{name} {size} {sha}"
        );
    }

    let present = run(
        &schema,
        &member,
        format!(
            r#"{{ photoChecksumsPresent(checksums: ["{}"]) }}"#,
            "a".repeat(64)
        ),
    )
    .await
    .expect("present");
    assert_eq!(present["photoChecksumsPresent"], serde_json::json!([]));
    let usage = run(
        &schema,
        &member,
        "{ photoLibrary { quotaBytes usage { storedBytes reservedBytes } } }",
    )
    .await
    .expect("usage");
    assert_eq!(usage["photoLibrary"]["quotaBytes"], 1000);
    assert_eq!(usage["photoLibrary"]["usage"]["reservedBytes"], 600);
}

/// Lands a still in `library` as an upload would, taken at `taken`.
pub(crate) async fn land(
    store: &dyn Storage,
    library: noflex_core::LibraryId,
    seed: u8,
    taken: OffsetDateTime,
) -> noflex_core::WorkId {
    land_in_burst(store, library, seed, taken, None).await
}

/// [`land`], as a frame of `burst` if it's given.
pub(crate) async fn land_in_burst(
    store: &dyn Storage,
    library: noflex_core::LibraryId,
    seed: u8,
    taken: OffsetDateTime,
    burst: Option<&str>,
) -> noflex_core::WorkId {
    use noflex_storage::{
        Edition, MediaFile, NewPhotoAsset, PhotoAsset, PhotoFidelity, PhotoMedia, PhotoUpload, Work,
    };
    let checksum = format!("{seed:02x}").repeat(32);
    let upload = PhotoUpload {
        id: noflex_core::MediaFileId::new(),
        library_id: library,
        file_name: format!("{seed}.jpg"),
        size_bytes: 10,
        checksum: checksum.clone(),
        device_asset_id: Some(format!("device-{seed}")),
        fidelity: None,
        taken_at_hint: None,
        created_at: taken,
        locked: false,
        sealed: true,
        restores: None,
    };
    store
        .begin_photo_upload(&upload, None)
        .await
        .expect("begin");
    let work = Work {
        id: noflex_core::WorkId::new(),
        kind: noflex_core::WorkKind::Photo,
        parent_id: None,
        library_id: library,
        title: upload.file_name.clone(),
        sort_title: upload.file_name.clone(),
        year: None,
        release_date: None,
        overview: None,
        tagline: None,
        original_title: None,
        community_rating: None,
        external_ids: Vec::new(),
        index_number: None,
        index_end: None,
        parent_index: None,
        metadata_status: noflex_core::MetadataStatus::Confirmed,
        locked_fields: Vec::new(),
        metadata_provider: None,
        scan_key: None,
        added_at: taken,
        updated_at: taken,
    };
    let edition = Edition {
        chapters_source: Default::default(),
        id: noflex_core::EditionId::new(),
        work_id: work.id,
        name: "Original".into(),
        runtime_ms: None,
        chapters: Vec::new(),
    };
    let media_file = MediaFile {
        id: upload.id,
        edition_id: edition.id,
        path: format!("/photos/{}", upload.id),
        part_index: 0,
        size_bytes: 10,
        mtime: taken,
        container: Some("jpg".into()),
        probe: serde_json::json!({}).into(),
        subtitle_tracks: Vec::new(),
    };
    let owner_id = store
        .get_photo_library(library)
        .await
        .expect("library")
        .expect("a Photos library")
        .owner_id;
    let asset = PhotoAsset {
        work_id: work.id,
        library_id: library,
        owner_id,
        media: PhotoMedia::Still,
        taken_at: taken,
        taken_offset_minutes: None,
        location: None,
        width: Some(4000),
        height: Some(3000),
        orientation: 6,
        camera_make: None,
        camera_model: None,
        lens: None,
        has_motion: false,
        has_gain_map: false,
        is_panorama: false,
        fidelity: PhotoFidelity::Original,
        fidelity_override: None,
        fidelity_hint: None,
        original_discard_at: None,
        has_original: true,
        checksum,
        device_asset_id: Some(format!("device-{seed}")),
        favorite: false,
        archived: false,
        trashed_at: None,
        taken_month: format!("{}-{:02}", taken.year(), u8::from(taken.month())),
        thumbhash: None,
        locked: false,
        content_id: None,
        burst_id: burst.map(str::to_string),
        burst_pick: false,
        file_stem: None,
        burst_count: 0,
        is_animated: false,
        parts_unread: false,
        edit: None,
    };
    let id = work.id;
    store
        .commit_photo_upload(
            upload.id,
            &NewPhotoAsset {
                work,
                edition,
                media_file,
                asset,
                mime: "image/jpeg".into(),
            },
        )
        .await
        .expect("commit");
    id
}

#[tokio::test]
async fn the_timeline_lays_out_months_then_fills_them() {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    store.upsert_user(&admin).await.expect("admin");
    let store: Arc<dyn Storage> = Arc::new(store);
    let schema = build_schema(SchemaContext::new(store.clone()));
    let empty = run(&schema, &admin, "{ photoTimeline { month } }")
        .await
        .expect("none");
    assert_eq!(empty["photoTimeline"], serde_json::json!([]));
    let created = run(&schema, &admin, CREATE).await.expect("library");
    let library = noflex_core::LibraryId::from_uuid(
        uuid::Uuid::parse_str(created["createPhotoLibrary"]["libraryId"].as_str().unwrap())
            .unwrap(),
    );
    let older = land(
        store.as_ref(),
        library,
        1,
        time::macros::datetime!(2026-06-30 23:00 UTC),
    )
    .await;
    let newer = land(
        store.as_ref(),
        library,
        2,
        time::macros::datetime!(2026-07-01 08:00 UTC),
    )
    .await;
    let timeline = run(&schema, &admin, "{ photoTimeline { month count } }")
        .await
        .expect("timeline");
    assert_eq!(
        timeline["photoTimeline"],
        serde_json::json!([{ "month": "2026-07", "count": 1 }, { "month": "2026-06", "count": 1 }])
    );
    let june = run(
        &schema,
        &admin,
        r#"{ photoMonth(month: "2026-06") { workId aspectRatio thumbhash thumbUrl originalUrl } }"#,
    )
    .await
    .expect("june");
    let photo = &june["photoMonth"][0];
    assert_eq!(photo["workId"], older.to_string());
    assert_eq!(
        photo["aspectRatio"], 0.75,
        "turned a quarter, as it's shown"
    );
    assert!(photo["thumbUrl"].is_null(), "no thumbnail until it's made");
    assert!(
        photo["originalUrl"]
            .as_str()
            .is_some_and(|url| url.starts_with(&format!("/photos/assets/{older}/original?v="))),
        "its owner's URL names the version it's at: {}",
        photo["originalUrl"]
    );

    store
        .record_photo_derivation(
            newer,
            noflex_storage::SealedUnder::Plain,
            &noflex_storage::Derivation::Made {
                thumbhash: vec![9, 9],
                derivatives: Vec::new(),
                extracted: Vec::new(),
                size: None,
            },
        )
        .await
        .expect("made");
    let made = run(
        &schema,
        &admin,
        format!(r#"{{ photoAsset(workId: "{newer}") {{ thumbhash thumbUrl fileName }} }}"#),
    )
    .await
    .expect("asset");
    assert_eq!(made["photoAsset"]["thumbhash"], "CQk=");
    assert!(
        made["photoAsset"]["fileName"]
            .as_str()
            .is_some_and(|name| !name.is_empty())
    );
    assert!(
        made["photoAsset"]["thumbUrl"]
            .as_str()
            .is_some_and(|url| url.starts_with(&format!("/photos/assets/{newer}/thumb?v="))),
        "{}",
        made["photoAsset"]["thumbUrl"]
    );
    assert!(
        run(
            &schema,
            &admin,
            r#"{ photoMonth(month: "2026-13") { workId } }"#
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn administrators_see_what_each_library_takes_up_and_nothing_more() {
    const USAGE: &str = "{ photoUsageByUser { user { username } hasLibrary usage { storedBytes reservedBytes } quotaBytes canCreateLibrary } }";
    let (schema, admin, member) = schema().await;
    let refused = run(&schema, &member, USAGE)
        .await
        .expect_err("members can't");
    assert!(refused.contains("admin"), "{refused}");

    run(
        &schema,
        &admin,
        format!(
            r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true, quotaBytes: 5000, allowOriginal: false, allowPregeneratedPreviews: true }}) {{ userId }} }}"#,
            member.id.into_uuid()
        ),
    )
    .await
    .expect("policy");
    run(&schema, &member, CREATE).await.expect("library");
    run(&schema, &member, begin(&"d".repeat(64), 700, "IMG_1.jpg"))
        .await
        .expect("begin");

    let rows = run(&schema, &admin, USAGE).await.expect("usage");
    let rows = rows["photoUsageByUser"].as_array().expect("rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["user"]["username"], "member");
    assert_eq!(rows[0]["hasLibrary"], true);
    assert_eq!(rows[0]["usage"]["reservedBytes"], 700);
    assert_eq!(rows[0]["quotaBytes"], 5000);
    assert_eq!(rows[1]["user"]["username"], "admin");
    assert_eq!(rows[1]["hasLibrary"], false);
    assert_eq!(rows[1]["canCreateLibrary"], true);
}

#[tokio::test]
async fn a_device_learns_which_of_its_photos_its_own_library_has() {
    let store = TursoStore::open_temp().await.expect("temp store");
    store.migrate().await.expect("migrate");
    let admin = user("admin", true);
    let member = user("member", false);
    store.upsert_user(&admin).await.expect("admin");
    store.upsert_user(&member).await.expect("member");
    let store: Arc<dyn Storage> = Arc::new(store);
    let schema = build_schema(SchemaContext::new(store.clone()));
    let created = run(&schema, &admin, CREATE).await.expect("library");
    let library = noflex_core::LibraryId::from_uuid(
        uuid::Uuid::parse_str(created["createPhotoLibrary"]["libraryId"].as_str().unwrap())
            .unwrap(),
    );
    land(store.as_ref(), library, 1, OffsetDateTime::now_utc()).await;

    let ask = r#"{ photoDeviceAssetsPresent(deviceAssetIds: ["device-1", "device-2"]) }"#;
    let own = run(&schema, &admin, ask).await.expect("own");
    assert_eq!(
        own["photoDeviceAssetsPresent"],
        serde_json::json!(["device-1"])
    );
    let without = run(&schema, &member, ask).await.expect("no library");
    assert_eq!(
        without["photoDeviceAssetsPresent"],
        serde_json::json!([]),
        "another user's photos are never theirs"
    );

    let too_many = serde_json::to_string(&vec!["x"; 1001]).expect("ids");
    assert!(
        run(
            &schema,
            &admin,
            format!("{{ photoDeviceAssetsPresent(deviceAssetIds: {too_many}) }}"),
        )
        .await
        .is_err()
    );
    assert!(
        run(
            &schema,
            &admin,
            format!(
                r#"{{ photoDeviceAssetsPresent(deviceAssetIds: ["{}"]) }}"#,
                "x".repeat(513)
            ),
        )
        .await
        .is_err()
    );
}

#[tokio::test]
async fn an_owner_chooses_encryption_unless_an_administrator_requires_it() {
    let (schema, admin, member) = schema().await;
    let policy = |require: bool| {
        format!(
            r#"mutation {{ setPhotoPolicy(userId: "{}", input: {{ canCreateLibrary: true,
                allowOriginal: true, allowPregeneratedPreviews: true,
                requireEncryption: {require} }}) {{ requireEncryption }} }}"#,
            member.id.into_uuid()
        )
    };
    run(&schema, &admin, policy(true)).await.expect("require");
    let plain = r#"mutation { createPhotoLibrary(name: "Roll", encrypted: false) { encrypted } }"#;
    let refused = run(&schema, &member, plain).await.expect_err("required");
    assert!(refused.contains("encrypted"), "{refused}");

    run(&schema, &admin, policy(false)).await.expect("relax");
    let created = run(&schema, &member, plain).await.expect("create");
    assert_eq!(created["createPhotoLibrary"]["encrypted"], false);
    let read = run(
        &schema,
        &member,
        "{ photoLibrary { encrypted conversion { total remaining } } }",
    )
    .await
    .expect("read");
    assert_eq!(read["photoLibrary"]["encrypted"], false);
    assert!(
        read["photoLibrary"]["conversion"].is_null(),
        "nothing to convert"
    );

    // Requiring it encrypts the library, and it can't be turned off.
    let set = run(&schema, &admin, policy(true)).await.expect("require");
    assert_eq!(set["setPhotoPolicy"]["requireEncryption"], true);
    let read = run(&schema, &member, "{ photoLibrary { encrypted } }")
        .await
        .expect("read");
    assert_eq!(read["photoLibrary"]["encrypted"], true);
    let off = r#"mutation { updatePhotoLibrary(input: { defaultFidelity: OPTIMIZED,
        pregeneratePreviews: true, encrypted: false }) { encrypted } }"#;
    let refused = run(&schema, &member, off).await.expect_err("required");
    assert!(refused.contains("encrypted"), "{refused}");

    // Created without saying, a library is encrypted.
    let created = run(
        &schema,
        &admin,
        r#"mutation { createPhotoLibrary(name: "Admin's") { encrypted } }"#,
    )
    .await
    .expect("create");
    assert_eq!(created["createPhotoLibrary"]["encrypted"], true);
}

#[tokio::test]
async fn photo_subscriptions_push_only_to_permitted_users() {
    use futures::StreamExt as _;
    use noflex_core::LibraryId;
    use noflex_graphql::{PhotoEventsBus, PhotoLibraryUpdate, PhotoLibraryUpdateKind};

    let store = Arc::new(TursoStore::open_temp().await.expect("temp store"));
    store.migrate().await.expect("migrate");
    let events = Arc::new(PhotoEventsBus::default());
    let alice = user("alice", false);
    let bob = user("bob", false);
    for u in [&alice, &bob] {
        store.upsert_user(u).await.expect("upsert user");
    }
    let schema = build_schema(SchemaContext {
        storage: Some(store.clone()),
        photo_events: Some(events.clone()),
        ..Default::default()
    });
    for u in [&alice, &bob] {
        store
            .set_photo_policy(&noflex_storage::PhotoPolicy {
                user_id: u.id,
                can_create_library: true,
                quota_bytes: None,
                allow_original: true,
                allow_pregenerated_previews: true,
                require_encryption: false,
            })
            .await
            .expect("policy");
    }
    let alice_lib = run(
        &schema,
        &alice,
        r#"mutation { createPhotoLibrary(name: "Alice", encrypted: false) { libraryId } }"#,
    )
    .await
    .expect("alice library");
    let alice_lib = LibraryId::from_uuid(
        uuid::Uuid::parse_str(
            alice_lib["createPhotoLibrary"]["libraryId"]
                .as_str()
                .unwrap(),
        )
        .unwrap(),
    );
    let _bob_lib = run(
        &schema,
        &bob,
        r#"mutation { createPhotoLibrary(name: "Bob", encrypted: false) { libraryId } }"#,
    )
    .await
    .expect("bob library");
    let alice_work = land(store.as_ref(), alice_lib, 1, OffsetDateTime::now_utc()).await;

    let mut alice_events = schema.execute_stream(
        Request::new("subscription { photoLibraryEvents { kind workId month } }").data(
            RequestUser {
                user_id: alice.id,
                is_admin: false,
            },
        ),
    );
    let mut bob_events = schema.execute_stream(
        Request::new("subscription { photoLibraryEvents { kind workId month } }").data(
            RequestUser {
                user_id: bob.id,
                is_admin: false,
            },
        ),
    );
    let mut alice_conv = schema.execute_stream(
        Request::new(
            "subscription { photoConversion { encrypted conversion { total remaining } } }",
        )
        .data(RequestUser {
            user_id: alice.id,
            is_admin: false,
        }),
    );

    // Initial snapshot arrives on photoConversion immediately.
    let initial = tokio::time::timeout(std::time::Duration::from_secs(1), alice_conv.next())
        .await
        .expect("initial conversion timed out")
        .expect("stream item");
    assert_eq!(
        initial.data.into_json().unwrap()["photoConversion"]["encrypted"],
        false
    );

    // Poll library-event streams once so async-graphql runs the subscription
    // setup and attaches their broadcast receivers before we emit.
    assert!(futures::poll!(alice_events.next()).is_pending());
    assert!(futures::poll!(bob_events.next()).is_pending());

    // Emitting for Alice's photo delivers to Alice and never to Bob.
    events.emit_library(PhotoLibraryUpdate {
        library_id: alice_lib,
        kind: PhotoLibraryUpdateKind::AssetDerived,
        work_id: alice_work,
        month: "2026-06".to_string(),
    });
    let got = tokio::time::timeout(std::time::Duration::from_secs(1), alice_events.next())
        .await
        .expect("alice event timed out")
        .expect("stream item");
    let json = got.data.into_json().unwrap();
    assert_eq!(json["photoLibraryEvents"]["kind"], "ASSET_DERIVED");
    assert_eq!(json["photoLibraryEvents"]["workId"], alice_work.to_string());
    assert!(
        tokio::time::timeout(std::time::Duration::from_millis(80), bob_events.next())
            .await
            .is_err(),
        "bob should not receive alice's private photo event"
    );

    // Turning encryption on pushes updated conversion state on photoConversion.
    run(
        &schema,
        &alice,
        r#"mutation { updatePhotoLibrary(input: { defaultFidelity: OPTIMIZED, pregeneratePreviews: true, encrypted: true }) { encrypted } }"#,
    )
    .await
    .expect("enable encryption");
    let updated = tokio::time::timeout(std::time::Duration::from_secs(1), alice_conv.next())
        .await
        .expect("conversion update timed out")
        .expect("stream item");
    assert_eq!(
        updated.data.into_json().unwrap()["photoConversion"]["encrypted"],
        true
    );
}
